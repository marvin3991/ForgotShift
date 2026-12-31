//! 介面執行緒上的程式狀態，以及使用者在系統匣和各個視窗上操作時要做的事。
//!
//! 視窗程序只把事件放進佇列（見 [`events`]），這裡的 [`App::handle`] 才真正改動狀態，
//! 所以整個檔案都不需要擔心被系統重入。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use forgotshift_hook::{HookThread, Shared};
use forgotshift_overlay::Overlay;
use forgotshift_platform::{FocusWatch, decode_big5};
use forgotshift_state::key::{Hotkey, Modifiers, vk};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SCROLLCARET, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
    UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
use windows::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GetAncestor, IsDialogMessageW, KillTimer, MSG,
    PBT_APMRESUMEAUTOMATIC, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SC_CLOSE, SendMessageW,
    SetTimer, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_HOTKEY, WM_KEYDOWN, WM_KEYFIRST, WM_KEYLAST, WM_LBUTTONUP,
    WM_POWERBROADCAST, WM_RBUTTONUP, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::autostart;
use super::capture;
use super::events::{self, UiEvent};
use super::form::{self, Form, FormKind, ID_ENTER, ID_ESCAPE, Look};
use super::icons::Icons;
use super::link::{UiLink, UiMsg, WM_UI_LINK};
use super::shell;
use super::tray::{Choice, Tray, WM_TRAY};
use super::util::{low_word, lparam, wparam};
use super::views::{self, id};
use super::worker::{self, WorkerMsg};
use crate::cli::{Mode, Options};
use crate::core::{Msg, SharedNoHint};
use crate::logfile::{Code, Logger, Module};
use crate::paths::Dirs;
use crate::phrases::{self, PREVIEW_COUNT, Source, SourceState};
use crate::settings::{self, MAX_APPS_PER_LIST, Settings};
use crate::{hotkey, nohint};

/// 主視窗的類別名稱。第二次執行本程式時靠它找到已經在執行的那一個。
pub const MAIN_CLASS: PCWSTR = w!("ForgotShiftMain");
/// 第二次執行本程式時，請已經在執行的那一個開啟設定視窗。
pub const WM_OPEN_SETTINGS: u32 = WM_APP + 3;
/// 還原快捷鍵的登記編號。本程式只登記這一組。
const HOTKEY_ID: i32 = 1;
/// 主視窗的計時器。
const TIMER_PAUSE: usize = 1;
const TIMER_DISARM: usize = 2;
const TIMER_SELF_TEST: usize = 3;
/// 「暫停 10 分鐘」的長度。
const PAUSE_MINUTES: u32 = 10;
const MS_PER_MINUTE: u32 = 60_000;
/// 「一般」頁上幾種失敗訊息的開頭。之後成功時用它把過期的訊息拿掉。
const PROBLEM_SETTINGS_SAVE: &str = "設定存不進去";
const PROBLEM_NO_HINT_SAVE: &str = "不提示清單存不進去";
const PROBLEM_KEPT_COPIES: &str = "不提示清單的保留檔刪不掉";
/// 啟動時不提示清單沒有照常讀進來的兩種訊息。「全部清空」成功之後它們說的檔案已經不在了。
const PROBLEM_NO_HINT_UNREADABLE: &str = "不提示清單讀不到";
const PROBLEM_NO_HINT_CORRUPT: &str = "不提示清單內容損壞";
const PROBLEM_AUTOSTART: &str = "開機自動啟動沒有設定成功";

/// `WM_SYSCOMMAND` 的 `wParam` 低 4 位元是系統內部使用的，比對前要遮掉。取自 Microsoft 的 WM_SYSCOMMAND 文件
/// （<https://learn.microsoft.com/en-us/windows/win32/menurc/wm-syscommand>）。
const SYSCOMMAND_MASK: usize = 0xFFF0;

/// 判斷暫停到期時留的餘裕：計時器的精確度大約是 15 毫秒，可能比設定的時間早一點觸發。
const PAUSE_TIMER_SLACK: Duration = Duration::from_secs(1);
/// 「全部清空」按過一次之後，多久沒有再按就恢復原狀。
const DISARM_MS: u32 = 4_000;
/// `--self-test` 啟動後多久自動結束。
const SELF_TEST_MS: u32 = 1_500;
/// 系統匣圖示的提示文字。
const TIP: &str = "ForgotShift";
const TIP_PAUSED: &str = "ForgotShift（已暫停）";
/// 測試模式的提示文字，讓使用者看得出現在不是平常的模式。
const TIP_TEST: &str = "ForgotShift（測試模式：接受模擬按鍵）";
const TIP_TEST_PAUSED: &str = "ForgotShift（測試模式，已暫停）";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pause {
    Running,
    /// 暫停 10 分鐘，到這個時間自動恢復。
    Until {
        hour: u32,
        minute: u32,
    },
    /// 暫停到使用者開啟為止。重新啟動程式也會恢復偵測。
    Indefinite,
}

/// 程式清單頁的兩個清單。
#[derive(Clone, Copy, PartialEq, Eq)]
enum AppList {
    BlockEnter,
    Disabled,
}

pub struct App {
    main: HWND,
    icons: Icons,
    dirs: Dirs,
    /// 用了 `--data-dir`：不碰登錄檔的開機啟動。
    portable: bool,
    /// 用了 `--accept-simulated-keys`：其他程式送出的模擬按鍵也列入偵測。
    test_mode: bool,
    /// 正常執行。`--render` 時是 `false`：不裝鍵盤攔截、不加系統匣圖示、不登記快捷鍵。
    live: bool,
    self_test: bool,
    settings: Settings,
    settings_path: PathBuf,
    no_hint: SharedNoHint,
    no_hint_path: PathBuf,
    logger: Arc<Logger>,
    shared: Arc<Shared>,
    sender: Sender<WorkerMsg>,
    worker: Option<JoinHandle<()>>,
    link: UiLink,
    overlay: Option<Overlay>,
    tray: Tray,
    hook: Option<HookThread>,
    focus_watch: Option<FocusWatch>,
    phrases: phrases::Loaded,
    pause: Pause,
    /// 「暫停 10 分鐘」什麼時候到期。其他狀態是 `None`。
    pause_expires: Option<Instant>,
    /// 還原快捷鍵目前有沒有登記成功。
    hotkey_active: bool,
    /// 正在等使用者按下新的快捷鍵。
    capturing: bool,
    /// 快捷鍵那一區要顯示的提醒（例如剛才按的組合不能用）。
    hotkey_warning: Option<String>,
    /// 啟動時遇到、要在設定頁告訴使用者的問題。
    problems: Vec<String>,
    /// 不提示清單最近一次存檔失敗了：畫面上的內容和磁碟上的不同。
    no_hint_unsaved: bool,
    /// 啟動時原本的不提示清單沒有讀進來，檔案還在原處。存檔成功（它被改名保留或換掉）之後就不是了。
    no_hint_left_on_disk: bool,
    settings_form: Option<Form>,
    licenses_form: Option<Form>,
    first_run_form: Option<Form>,
    license_open: bool,
    /// 「全部清空」已經按過一次，再按一次才會清。
    clear_armed: bool,
    /// 第三方授權的內文（小寫的 UTF-16），搜尋用。
    notices: Vec<u16>,
    /// 啟動過程有沒有任何一部分失敗。`--self-test` 的結果。
    startup_failed: bool,
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

fn os_code(error: &std::io::Error) -> Option<i64> {
    error.raw_os_error().map(i64::from)
}

/// 「（錯誤代碼 5）」這樣的附註。沒有代碼時是空字串。
fn code_note(code: Option<i64>) -> String {
    code.map_or_else(String::new, |code| format!("（錯誤代碼 {code}）"))
}

fn create_main_window() -> Option<HWND> {
    // SAFETY：傳入空指標取得本程式自己的模組代碼。
    let instance = HINSTANCE(unsafe { GetModuleHandleW(None) }.ok()?.0);
    let class = WNDCLASSEXW {
        // 結構的大小遠小於 u32 的上限。
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(main_proc),
        hInstance: instance,
        lpszClassName: MAIN_CLASS,
        ..Default::default()
    };
    // SAFETY：`class` 的欄位都有效，類別名稱是以 0 結尾的字串常數。
    unsafe { RegisterClassExW(&class) };
    // 這個視窗從不顯示，只用來收訊息。不能用「只收訊息」的那種視窗：它收不到電源和工作列重建的廣播。
    // SAFETY：類別已經註冊；沒有父視窗、選單和額外參數。
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            MAIN_CLASS,
            w!("ForgotShift"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .ok()
}

/// 工作列重新建立時系統廣播的訊息編號。
fn taskbar_created() -> u32 {
    thread_local! {
        // SAFETY：登記一個以 0 結尾的字串常數，取得系統配給的訊息編號。
        static MESSAGE: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    }
    MESSAGE.with(|message| *message)
}

unsafe extern "system" fn main_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_UI_LINK => events::push(UiEvent::Link),
        WM_TRAY => match u32::from(low_word(lparam.0 as usize)) {
            WM_RBUTTONUP | WM_CONTEXTMENU => events::push(UiEvent::TrayMenu),
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => events::push(UiEvent::TrayOpen),
            _ => {}
        },
        WM_HOTKEY => events::push(UiEvent::UndoHotkey),
        WM_TIMER => events::push(UiEvent::Timer(wparam.0)),
        WM_OPEN_SETTINGS => events::push(UiEvent::OpenSettings),
        WM_POWERBROADCAST => {
            if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize {
                events::push(UiEvent::Resumed);
            }
            // 回傳 1 表示同意這個電源事件。
            return LRESULT(1);
        }
        // 有人要求關閉主視窗（例如 `taskkill` 不加 `/f`）。交給預設處理的話視窗會被銷毀，
        // 程序卻還在：沒有系統匣圖示、收不到背景的訊息，鍵盤攔截卻還裝著，也開不了第二次。
        // 所以當成使用者選了「結束」，照正常的流程收尾。
        // SAFETY：沒有前提。主迴圈收到後結束。
        WM_CLOSE => unsafe { PostQuitMessage(0) },
        // 鍵盤的關閉指令（Alt+F4）不算：開過系統匣選單之後，看不見的主視窗可能還留在前景，
        // 使用者按 Alt+F4 是想關他以為在前景的那個程式，不是要結束這一個。
        WM_SYSCOMMAND if wparam.0 & SYSCOMMAND_MASK == SC_CLOSE as usize => {}
        other if other == taskbar_created() => events::push(UiEvent::TaskbarCreated),
        // SAFETY：把訊息原樣交給系統的預設處理。
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

impl App {
    /// 建立程式的所有部分。主視窗建不起來時回傳 `None`，其他部分失敗都照常啟動並記錄下來。
    pub fn start(options: &Options, dirs: Dirs, logger: Arc<Logger>) -> Option<App> {
        let live = !matches!(options.mode, Mode::Render { .. });
        let Some(main) = create_main_window() else {
            logger.record(Module::App, Code::WindowFailed, None);
            return None;
        };
        let icons = Icons::create();
        let settings_path = dirs.data.join(settings::FILE_NAME);
        let no_hint_path = dirs.data.join(nohint::FILE_NAME);
        let mut problems = Vec::new();

        let loaded = settings::load(&settings_path);
        match &loaded.problem {
            Some(settings::Problem::Corrupt { kept }) => {
                logger.record(Module::Settings, Code::SettingsCorrupt, None);
                problems.push(match kept {
                    Some(path) => format!("設定檔內容損壞，已改名保留為 {}，這次使用預設值。", file_name(path)),
                    None => "設定檔內容損壞，而且無法改名保留，這次使用預設值。".to_owned(),
                });
            }
            Some(settings::Problem::Unreadable(error)) => {
                logger.record(Module::Settings, Code::SettingsUnreadable, os_code(error));
                problems.push(format!(
                    "設定檔讀不到{}，這次使用預設值。原本的檔案不會被蓋掉：存檔時會先把它改名保留，檔名後面多了 .corrupt- 和一串數字。",
                    code_note(os_code(error))
                ));
            }
            None => {}
        }
        let (list, problem) = nohint::load(&no_hint_path);
        match &problem {
            Some(nohint::Problem::Corrupt { kept }) => {
                logger.record(Module::Settings, Code::NoHintCorrupt, None);
                problems.push(match kept {
                    Some(path) => {
                        format!("{PROBLEM_NO_HINT_CORRUPT}，已改名保留為 {}，清單從空白開始。", file_name(path))
                    }
                    None => format!("{PROBLEM_NO_HINT_CORRUPT}，而且無法改名保留，清單從空白開始。"),
                });
            }
            Some(nohint::Problem::Unreadable(error)) => {
                logger.record(Module::Settings, Code::NoHintUnreadable, os_code(error));
                problems.push(format!(
                    "{PROBLEM_NO_HINT_UNREADABLE}{}，清單從空白開始。原本的檔案不會被蓋掉：存檔時會先把它改名保留，檔名後面多了 .corrupt- 和一串數字。",
                    code_note(os_code(error))
                ));
            }
            None => {}
        }
        // 原本的清單還在磁碟上、沒有讀進來也沒有改名：畫面上是空的，但「全部清空」仍然要能按。
        let no_hint_left_on_disk =
            matches!(&problem, Some(nohint::Problem::Unreadable(_) | nohint::Problem::Corrupt { kept: None }));
        let no_hint: SharedNoHint = Arc::new(Mutex::new(list));

        let link = UiLink::new(main);
        let shared = Shared::new();
        if live && options.accept_simulated_keys {
            shared.set_accept_simulated_keys(true);
            logger.record(Module::App, Code::SimulatedKeysAccepted, None);
        }
        let (sender, receiver) = mpsc::channel();
        let mut app = App {
            main,
            icons,
            portable: options.data_dir.is_some(),
            test_mode: options.accept_simulated_keys,
            live,
            self_test: options.mode == Mode::SelfTest,
            settings: loaded.settings,
            settings_path,
            no_hint: Arc::clone(&no_hint),
            no_hint_path: no_hint_path.clone(),
            logger: Arc::clone(&logger),
            shared: Arc::clone(&shared),
            sender: sender.clone(),
            worker: None,
            link: link.clone(),
            overlay: None,
            tray: Tray::new(main, icons),
            hook: None,
            focus_watch: None,
            phrases: phrases::load(&phrases::Config::default(), &decode_big5),
            pause: Pause::Running,
            pause_expires: None,
            hotkey_active: false,
            capturing: false,
            hotkey_warning: None,
            problems,
            no_hint_unsaved: false,
            no_hint_left_on_disk,
            settings_form: None,
            licenses_form: None,
            first_run_form: None,
            license_open: false,
            clear_armed: false,
            notices: Vec::new(),
            startup_failed: false,
            dirs,
        };
        app.load_phrases();
        if !live {
            return Some(app);
        }

        let setup = worker::Setup { shared, link, logger, no_hint, no_hint_path, sender: sender.clone(), receiver };
        match worker::spawn(setup) {
            Ok(handle) => app.worker = Some(handle),
            Err(error) => app.startup_problem(
                Module::App,
                Code::WorkerFailed,
                os_code(&error),
                "背景執行緒無法啟動，偵測沒有作用。請重新啟動 ForgotShift。",
            ),
        }
        let hook_sender = sender.clone();
        let hook = HookThread::spawn(Arc::clone(&app.shared), move |event| {
            // 主程式結束後送不出去，沒有需要處理的事。
            let _ = hook_sender.send(WorkerMsg::Core(Msg::Hook(event)));
        });
        match hook {
            Ok(hook) => app.hook = Some(hook),
            Err(code) => app.startup_problem(
                Module::Hook,
                Code::HookInstallFailed,
                Some(i64::from(code)),
                "鍵盤偵測無法啟動，請重新啟動 ForgotShift。",
            ),
        }
        let click_sender = sender.clone();
        let move_shared = Arc::clone(&app.shared);
        let overlay = Overlay::create(
            move |target| {
                let _ = click_sender.send(WorkerMsg::Core(Msg::OverlayClick(target)));
            },
            move |rect| move_shared.set_overlay_rect(rect),
        );
        match overlay {
            Ok(overlay) => app.overlay = Some(overlay),
            Err(code) => app.startup_problem(
                Module::Overlay,
                Code::OverlayCreateFailed,
                Some(i64::from(code)),
                "提示框無法建立，所以不會顯示提示。",
            ),
        }
        let focus_sender = sender;
        let watch = FocusWatch::start(move || {
            let _ = focus_sender.send(WorkerMsg::Core(Msg::FocusMaybeChanged));
        });
        if !watch.is_active() {
            // 沒有這個通知，切換視窗後要等下一次按鍵才會重新判斷，功能還在，所以不列為問題。
            app.logger.record(Module::Platform, Code::FocusWatchFailed, None);
            app.startup_failed = true;
        }
        app.focus_watch = Some(watch);

        if !app.tray.add(false, app.tip(false)) {
            // 工作列還沒準備好時會失敗，系統稍後通知工作列建立時會再加一次。
            app.logger.record(Module::App, Code::TrayFailed, None);
            app.startup_failed = true;
        }
        app.send_apps();
        app.send_phrases();
        app.register_hotkey();
        if !app.hotkey_active {
            app.startup_failed = true;
            let text = format!("{} 已經被其他程式使用。請到「設定」換一組。", app.settings.undo_hotkey);
            app.tray.warn(false, app.tip(false), "還原快捷鍵沒有作用", &text);
        }
        if app.self_test {
            // SAFETY：`main` 是本程式的視窗；不指定回呼，時間到會收到 WM_TIMER。
            unsafe { SetTimer(Some(main), TIMER_SELF_TEST, SELF_TEST_MS, None) };
        } else if !app.settings.first_run_done {
            app.open_first_run(true);
        }
        Some(app)
    }

    fn startup_problem(&mut self, module: Module, code: Code, detail: Option<i64>, text: &str) {
        self.logger.record(module, code, detail);
        self.problems.push(format!("{text}{}", code_note(detail)));
        self.startup_failed = true;
    }

    /// `--self-test` 的結果：啟動時每個部分都成功才是 `true`。
    pub fn started_cleanly(&self) -> bool {
        !self.startup_failed
    }

    fn send(&self, message: Msg) {
        // 背景執行緒不在時（例如只是畫圖檢查版面）送不出去，沒有需要處理的事。
        let _ = self.sender.send(WorkerMsg::Core(message));
    }

    fn send_apps(&self) {
        self.send(Msg::SetApps {
            block_enter: self.settings.block_enter_apps.clone(),
            disabled: self.settings.disabled_apps.clone(),
        });
    }

    fn send_phrases(&self) {
        self.send(Msg::SetUserPhrases(self.phrases.user.clone()));
    }

    fn save_settings(&mut self) {
        // 先拿掉上一次失敗留下的訊息：這一次成功的話它已經不成立，失敗的話下面會再加回來。
        self.problems.retain(|text| !text.starts_with(PROBLEM_SETTINGS_SAVE));
        if let Err(error) = settings::save(&self.settings_path, &self.settings) {
            self.logger.record(Module::Settings, Code::SettingsSaveFailed, os_code(&error));
            self.problems
                .push(format!("{PROBLEM_SETTINGS_SAVE}{}，這次的更改在程式結束後會消失。", code_note(os_code(&error))));
        }
    }

    // ── 造詞 ──

    fn phrase_config(&self, use_manual: bool, use_learned: bool) -> phrases::Config {
        phrases::Config {
            msime_dir: self.dirs.msime.clone(),
            use_manual,
            use_learned,
            exported: self.settings.exported_phrases_path.clone(),
        }
    }

    /// 依目前的設定重新讀造詞檔。讀不到的來源記錄下來，其餘照常使用。
    fn load_phrases(&mut self) {
        let config = self.phrase_config(self.settings.use_manual_phrases, self.settings.use_learned_phrases);
        self.phrases = phrases::load(&config, &decode_big5);
        for (source, code) in [
            (Source::Manual, Code::ManualPhrasesFailed),
            (Source::Learned, Code::LearnedPhrasesFailed),
            (Source::Exported, Code::ExportedPhrasesFailed),
        ] {
            if let SourceState::Failed(error) = &self.phrases.report(source).state {
                self.logger.record(Module::Userdict, code, Some(error.code()));
            }
        }
    }

    fn reload_phrases(&mut self) {
        self.load_phrases();
        self.send_phrases();
        self.refresh_phrases_page();
    }

    // ── 暫停 ──

    /// 系統匣圖示的提示文字。
    fn tip(&self, paused: bool) -> &'static str {
        match (self.test_mode, paused) {
            (false, false) => TIP,
            (false, true) => TIP_PAUSED,
            (true, false) => TIP_TEST,
            (true, true) => TIP_TEST_PAUSED,
        }
    }

    fn set_pause(&mut self, pause: Pause) {
        // SAFETY：`self.main` 是本程式的視窗；計時器不存在時 KillTimer 只會回報失敗。
        unsafe {
            let _ = KillTimer(Some(self.main), TIMER_PAUSE);
            if matches!(pause, Pause::Until { .. }) {
                SetTimer(Some(self.main), TIMER_PAUSE, PAUSE_MINUTES * MS_PER_MINUTE, None);
            }
        }
        self.pause_expires = matches!(pause, Pause::Until { .. }).then(|| {
            // 計時器可能比設定的時間早一點點觸發，留一點餘裕，免得到期的那一次被當成還沒到。
            Instant::now() + Duration::from_millis(u64::from(PAUSE_MINUTES * MS_PER_MINUTE)) - PAUSE_TIMER_SLACK
        });
        self.pause = pause;
        let paused = pause != Pause::Running;
        self.send(Msg::SetPaused(paused));
        self.tray.update(paused, self.tip(paused));
        self.refresh_general_page();
    }

    fn pause_text(&self) -> Option<String> {
        match self.pause {
            Pause::Running => None,
            Pause::Until { hour, minute } => Some(format!("已暫停，{hour:02}:{minute:02} 自動恢復")),
            Pause::Indefinite => Some("已暫停，到你開啟為止".to_owned()),
        }
    }

    fn tray_menu(&mut self) {
        let status = self.pause_text();
        match self.tray.menu(status.as_deref()) {
            Some(Choice::Resume) => self.set_pause(Pause::Running),
            Some(Choice::PauseTenMinutes) => {
                let (hour, minute) = shell::clock_after(PAUSE_MINUTES);
                self.set_pause(Pause::Until { hour, minute });
            }
            Some(Choice::PauseUntilResumed) => self.set_pause(Pause::Indefinite),
            Some(Choice::Settings) => self.open_settings(views::PAGE_GENERAL, true),
            Some(Choice::About) => self.open_settings(views::PAGE_ABOUT, true),
            Some(Choice::OpenLogs) => {
                shell::open_folder(&self.dirs.logs);
            }
            Some(Choice::Quit) => self.quit(),
            None => {}
        }
    }

    fn quit(&mut self) {
        // SAFETY：沒有前提。主迴圈收到後結束。
        unsafe { PostQuitMessage(0) };
    }

    // ── 還原快捷鍵 ──

    /// 依設定登記還原快捷鍵。登記不了（多半是別的程式先佔用了）時記錄下來，設定頁會提示。
    fn register_hotkey(&mut self) {
        self.unregister_hotkey();
        if !self.live {
            return;
        }
        let Some(wanted) = hotkey::parse(&self.settings.undo_hotkey) else { return };
        let mut modifiers = MOD_NOREPEAT;
        for (held, flag) in
            [(wanted.mods.ctrl, MOD_CONTROL), (wanted.mods.alt, MOD_ALT), (wanted.mods.shift, MOD_SHIFT)]
        {
            if held {
                modifiers = HOT_KEY_MODIFIERS(modifiers.0 | flag.0);
            }
        }
        // SAFETY：`self.main` 是本程式的視窗。
        match unsafe { RegisterHotKey(Some(self.main), HOTKEY_ID, modifiers, wanted.vk_code) } {
            Ok(()) => {
                self.hotkey_active = true;
                // 先前「快捷鍵沒有作用」的通知如果還沒發出去，現在已經不成立了。
                self.tray.forget_pending_warning();
                self.shared.set_undo_hotkey(Some(wanted));
                self.send(Msg::SetHotkeyText(self.settings.undo_hotkey.clone()));
            }
            Err(error) => {
                self.logger.record(
                    Module::App,
                    Code::HotkeyRegisterFailed,
                    Some(i64::from(forgotshift_hook::win32_code(error.code().0))),
                );
            }
        }
    }

    fn unregister_hotkey(&mut self) {
        if self.hotkey_active {
            // SAFETY：`self.main` 是本程式的視窗；沒有登記時函式只回報失敗。
            unsafe {
                let _ = UnregisterHotKey(Some(self.main), HOTKEY_ID);
            }
        }
        self.hotkey_active = false;
        self.shared.set_undo_hotkey(None);
        self.send(Msg::SetHotkeyText(String::new()));
    }

    fn begin_capture(&mut self) {
        // 先取消登記：否則使用者按下目前這一組時，系統會當成快捷鍵吃掉，視窗收不到。
        self.unregister_hotkey();
        self.capturing = true;
        self.hotkey_warning = None;
        if let Some(form) = self.settings_form {
            form.focus(id::HOTKEY_CHANGE);
        }
        self.refresh_general_page();
    }

    fn end_capture(&mut self) {
        if !self.capturing {
            return;
        }
        self.capturing = false;
        self.hotkey_warning = None;
        self.register_hotkey();
        self.refresh_general_page();
    }

    /// 等待新快捷鍵時，使用者按下了一個鍵。
    fn capture_key(&mut self, vk_code: u32) {
        let is_modifier = [vk::SHIFT, vk::CONTROL, vk::MENU, vk::LWIN, vk::RWIN].contains(&vk_code)
            || (vk::LSHIFT..=vk::RMENU).contains(&vk_code);
        if is_modifier {
            return;
        }
        // 最高位元是 1（數值為負）表示這個鍵現在按著。
        // SAFETY：GetKeyState 接受任何虛擬鍵碼。
        let held = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
        let mods = Modifiers {
            shift: held(VK_SHIFT.0),
            ctrl: held(VK_CONTROL.0),
            alt: held(VK_MENU.0),
            win: held(VK_LWIN.0) || held(VK_RWIN.0),
        };
        if vk_code == vk::ESCAPE && !mods.any() {
            self.end_capture();
            return;
        }
        let candidate = Hotkey { vk_code, mods };
        let Some(text) = hotkey::format(&candidate) else {
            self.hotkey_warning = Some(
                "這組按鍵不能用。要包含 Ctrl 或 Alt、不能有 Windows 鍵，主鍵要是英文字母、數字或 F1 到 F12。"
                    .to_owned(),
            );
            self.refresh_general_page();
            return;
        };
        let previous = std::mem::replace(&mut self.settings.undo_hotkey, text.clone());
        self.register_hotkey();
        if self.hotkey_active {
            self.capturing = false;
            self.hotkey_warning = None;
            self.save_settings();
        } else {
            self.settings.undo_hotkey = previous;
            self.hotkey_warning = Some(format!("{text} 已經被其他程式使用，請換一組。"));
        }
        self.refresh_general_page();
    }

    fn reset_hotkey(&mut self) {
        self.capturing = false;
        self.hotkey_warning = None;
        self.settings.undo_hotkey = hotkey::default_text();
        self.register_hotkey();
        self.save_settings();
        self.refresh_general_page();
    }

    // ── 設定視窗 ──

    /// 開啟設定視窗並切到指定的分頁。`show` 是 `false` 時只建立不顯示（畫成圖檔用）。
    fn open_settings(&mut self, page: u8, show: bool) {
        if self.settings_form.is_none() {
            self.settings_form = views::build_settings(&self.icons);
            if self.settings_form.is_none() {
                self.logger.record(Module::App, Code::WindowFailed, None);
                return;
            }
            self.license_open = false;
        }
        self.show_page(page);
        if let (Some(form), true) = (self.settings_form, show) {
            form.present();
        }
    }

    fn show_page(&mut self, page: u8) {
        let Some(form) = self.settings_form else { return };
        if form.page() != page {
            self.end_capture();
            self.disarm_clear();
        }
        form.show_page(page);
        for index in 0..views::NAV_LABELS.len() as u16 {
            form.set_checked(id::NAV_FIRST + index, u16::from(page) == index);
        }
        match page {
            views::PAGE_GENERAL => self.refresh_general_page(),
            views::PAGE_APPS => {
                self.refresh_apps_page();
                self.apps_note(&views::apps_hint(), false);
            }
            views::PAGE_PHRASES => self.refresh_phrases_page(),
            views::PAGE_NOHINT => self.refresh_no_hint_page(),
            _ => form.set_text(id::ABOUT_COPY, views::COPY_LABEL),
        }
    }

    fn status_lines(&self) -> String {
        let mut lines = Vec::new();
        lines.push(match (&self.hook, self.pause_text()) {
            (_, _) if !self.live => "偵測：這是檢查版面用的畫面，沒有啟動偵測".to_owned(),
            (None, _) => "偵測：沒有作用".to_owned(),
            (Some(_), Some(paused)) => format!("偵測：{paused}"),
            (Some(_), None) => "偵測：運作中".to_owned(),
        });
        lines.extend(self.problems.iter().cloned());
        lines.push(format!("設定與不提示清單存放在：{}", self.dirs.data.display()));
        lines.join("\r\n")
    }

    fn refresh_general_page(&self) {
        let Some(form) = self.settings_form else { return };
        let (checked, enabled, note, look) = if self.portable {
            (false, false, "用 --data-dir 啟動時不提供開機自動啟動。".to_owned(), Look::Dim)
        } else {
            match autostart::state() {
                Ok(autostart::State::On) => (true, true, "登入 Windows 後自動在系統匣執行。".to_owned(), Look::Dim),
                Ok(autostart::State::Off) => (false, true, "登入 Windows 後自動在系統匣執行。".to_owned(), Look::Dim),
                Ok(autostart::State::Elsewhere) => {
                    (false, true, "目前登記的是另一個位置的 ForgotShift，勾選後會改成這一個。".to_owned(), Look::Warn)
                }
                Err(code) => (false, true, format!("讀不到開機啟動的設定（錯誤代碼 {code}）。"), Look::Warn),
            }
        };
        form.set_checked(id::AUTOSTART, checked);
        form.enable(id::AUTOSTART, enabled);
        form.set_text(id::AUTOSTART_NOTE, &note);
        form.set_look(id::AUTOSTART_NOTE, look);

        form.set_text(id::HOTKEY_VALUE, &self.settings.undo_hotkey);
        form.set_text(id::HOTKEY_CHANGE, if self.capturing { "取消" } else { "更改" });
        let (note, look) = match (&self.hotkey_warning, self.capturing) {
            (Some(warning), _) => (warning.clone(), Look::Warn),
            (None, true) => ("請按下新的快捷鍵。按 Esc 取消。".to_owned(), Look::Accent),
            (None, false) if !self.hotkey_active && self.live => (
                "這組快捷鍵已經被其他程式使用，目前沒有作用。請按「更改」換一組。提示框上的「還原」按鈕仍然可以用。"
                    .to_owned(),
                Look::Warn,
            ),
            (None, false) => (
                "轉換成中文之後，按這組快捷鍵可以還原成原本打的內容。暫停中和停用的程式裡，它仍然被 ForgotShift 佔用。"
                    .to_owned(),
                Look::Dim,
            ),
        };
        form.set_text(id::HOTKEY_NOTE, &note);
        form.set_look(id::HOTKEY_NOTE, look);
        form.set_text(id::STATUS, &self.status_lines());
    }

    fn toggle_autostart(&mut self) {
        let Some(form) = self.settings_form else { return };
        if self.portable {
            return;
        }
        let wanted = form.checked(id::AUTOSTART);
        let result = autostart::set(wanted);
        if result.is_ok() {
            // 首次執行時沒設成功的那一句，現在已經不成立了。
            self.problems.retain(|text| !text.starts_with(PROBLEM_AUTOSTART));
        }
        self.refresh_general_page();
        if let Err(code) = result {
            self.logger.record(Module::App, Code::AutostartFailed, Some(i64::from(code)));
            form.set_text(id::AUTOSTART_NOTE, &format!("無法更改開機啟動的設定（錯誤代碼 {code}）。"));
            form.set_look(id::AUTOSTART_NOTE, Look::Warn);
        }
    }

    fn apps_note(&self, text: &str, warn: bool) {
        if let Some(form) = self.settings_form {
            form.set_text(id::APPS_NOTE, text);
            form.set_look(id::APPS_NOTE, if warn { Look::Warn } else { Look::Dim });
        }
    }

    fn refresh_apps_page(&self) {
        let Some(form) = self.settings_form else { return };
        form.set_list(id::BLOCK_LIST, &self.settings.block_enter_apps);
        form.set_list(id::DISABLED_LIST, &self.settings.disabled_apps);
    }

    fn apps_changed(&mut self) {
        self.save_settings();
        self.send_apps();
        self.refresh_apps_page();
    }

    fn add_app(&mut self, which: AppList) {
        let Some(form) = self.settings_form else { return };
        let (input, list) = match which {
            AppList::BlockEnter => (id::BLOCK_INPUT, &mut self.settings.block_enter_apps),
            AppList::Disabled => (id::DISABLED_INPUT, &mut self.settings.disabled_apps),
        };
        let typed = form.text(input);
        if typed.trim().is_empty() {
            form.focus(input);
            return;
        }
        let problem = match settings::normalize_app_name(&typed) {
            None => Some(format!("「{}」不是可以用的執行檔名稱。請只輸入檔名，例如 notepad.exe。", typed.trim())),
            Some(name) if settings::contains_app(list, &name) => Some(format!("{name} 已經在清單裡了。")),
            Some(_) if list.len() >= MAX_APPS_PER_LIST => {
                Some(format!("清單已經有 {MAX_APPS_PER_LIST} 個，不能再加。請先移除不需要的。"))
            }
            Some(_) => None,
        };
        if let Some(problem) = problem {
            self.apps_note(&problem, true);
            form.focus(input);
            return;
        }
        if Settings::add_app(list, &typed) {
            form.set_text(input, "");
            self.apps_changed();
            self.apps_note(&views::apps_hint(), false);
        }
        form.focus(input);
    }

    fn remove_app(&mut self, which: AppList) {
        let Some(form) = self.settings_form else { return };
        let (control, list) = match which {
            AppList::BlockEnter => (id::BLOCK_LIST, &mut self.settings.block_enter_apps),
            AppList::Disabled => (id::DISABLED_LIST, &mut self.settings.disabled_apps),
        };
        let Some(&index) = form.list_selection(control).first() else {
            self.apps_note("請先在清單裡點選要移除的程式。", true);
            return;
        };
        if index < list.len() {
            list.remove(index);
            self.apps_changed();
            self.apps_note(&views::apps_hint(), false);
        }
    }

    fn source_line(&self, source: Source) -> String {
        let report = self.phrases.report(source);
        match (&report.state, &report.path) {
            (SourceState::Off, Some(path)) if source != Source::Exported => {
                format!("未啟用。檔案位置：{}", path.display())
            }
            (state, _) => phrases::describe(state),
        }
    }

    fn refresh_phrases_page(&self) {
        let Some(form) = self.settings_form else { return };
        form.set_checked(id::MANUAL_CHECK, self.settings.use_manual_phrases);
        form.set_checked(id::LEARNED_CHECK, self.settings.use_learned_phrases);
        for (source, status) in [
            (Source::Manual, id::MANUAL_STATUS),
            (Source::Learned, id::LEARNED_STATUS),
            (Source::Exported, id::EXPORT_STATUS),
        ] {
            let failed = matches!(self.phrases.report(source).state, SourceState::Failed(_) | SourceState::NoFolder);
            form.set_text(status, &self.source_line(source));
            form.set_look(status, if failed { Look::Warn } else { Look::Dim });
        }
        let path = self.settings.exported_phrases_path.as_ref();
        form.set_text(
            id::EXPORT_PATH,
            &path.map_or_else(|| "（沒有選擇）".to_owned(), |path| path.display().to_string()),
        );
        form.enable(id::EXPORT_CLEAR, path.is_some());
    }

    fn lock_no_hint(&self) -> std::sync::MutexGuard<'_, nohint::NoHintList> {
        self.no_hint.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn refresh_no_hint_page(&self) {
        let Some(form) = self.settings_form else { return };
        let entries = self.lock_no_hint().entries().to_vec();
        form.set_list(id::NOHINT_LIST, &entries);
        // 清單損毀或讀不到時改名保留的檔案裡也是打過的內容。清單是空的時候它們可能還在，一樣要能清掉。
        let kept = nohint::kept_copy_count(&self.no_hint_path);
        let mut count = format!("共 {} 筆", phrases::group_digits(entries.len()));
        // 這一行放不下兩段說明，失敗的比較要緊；原因寫在「一般」頁。
        let kept_failed = self.problems.iter().any(|text| text.starts_with(PROBLEM_KEPT_COPIES));
        if self.no_hint_unsaved {
            count.push_str("（存檔失敗）");
        } else if kept > 0 && kept_failed {
            count.push_str(&format!("，另有 {kept} 個保留檔刪不掉"));
        } else if kept > 0 {
            count.push_str(&format!("，另有 {kept} 個保留檔"));
        } else if self.no_hint_left_on_disk {
            count.push_str("，原本的清單沒有讀進來");
        }
        form.set_text(id::NOHINT_COUNT, &count);
        let warn = self.no_hint_unsaved || kept_failed || self.no_hint_left_on_disk;
        form.set_look(id::NOHINT_COUNT, if warn { Look::Warn } else { Look::Dim });
        form.enable(id::NOHINT_REMOVE, !entries.is_empty());
        // 清單是空的時候，磁碟上可能還有東西：保留檔、沒有讀進來的原檔，或上一次沒存成功。都要能按。
        let anything_on_disk = kept > 0 || self.no_hint_unsaved || self.no_hint_left_on_disk;
        form.enable(id::NOHINT_CLEAR, !entries.is_empty() || anything_on_disk);
        form.set_text(id::NOHINT_CLEAR, if self.clear_armed { views::CLEAR_CONFIRM_LABEL } else { views::CLEAR_LABEL });
    }

    fn save_no_hint(&mut self) {
        // 先拿掉上一次失敗留下的訊息：這一次成功的話它已經不成立，失敗的話下面會再加回來。
        self.problems.retain(|text| !text.starts_with(PROBLEM_NO_HINT_SAVE));
        let result = nohint::save(&self.no_hint_path, &self.lock_no_hint());
        match result {
            Ok(()) => {
                self.no_hint_unsaved = false;
                self.no_hint_left_on_disk = false;
            }
            Err(error) => self.no_hint_not_saved(&error),
        }
    }

    /// 不提示清單的更改沒有寫進磁碟。除了記錄，也要讓使用者看到：
    /// 他刪除或清空的內容其實還在磁碟上（不提示清單要能刪除）。
    fn no_hint_not_saved(&mut self, error: &std::io::Error) {
        self.no_hint_unsaved = true;
        self.logger.record(Module::Settings, Code::NoHintSaveFailed, os_code(error));
        self.problems.push(format!(
            "{PROBLEM_NO_HINT_SAVE}{}：刪除或清空的內容還在磁碟上，程式結束後會再出現。",
            code_note(os_code(error))
        ));
    }

    fn remove_no_hint(&mut self) {
        let Some(form) = self.settings_form else { return };
        // 先讀選取的項目：取消「全部清空」的確認狀態會重畫清單，選取會跟著消失。
        let selected = form.list_selection(id::NOHINT_LIST);
        self.disarm_clear();
        if selected.is_empty() {
            return;
        }
        let removed = self.lock_no_hint().remove_at(&selected);
        if removed > 0 {
            self.save_no_hint();
        }
        self.refresh_no_hint_page();
    }

    /// 「全部清空」：按第一次只是換成確認的文字，幾秒內再按一次才真的清。
    fn clear_no_hint(&mut self) {
        if !self.clear_armed {
            self.clear_armed = true;
            // SAFETY：`self.main` 是本程式的視窗；時間到會收到 WM_TIMER。
            unsafe { SetTimer(Some(self.main), TIMER_DISARM, DISARM_MS, None) };
            self.refresh_no_hint_page();
            return;
        }
        self.lock_no_hint().clear();
        self.save_no_hint();
        // 清單損毀或讀不到時改名保留的檔案裡一樣是打過的內容，一併刪掉。
        self.problems.retain(|text| !text.starts_with(PROBLEM_KEPT_COPIES));
        if let Err(error) = nohint::remove_kept_copies(&self.no_hint_path) {
            self.logger.record(Module::Settings, Code::NoHintSaveFailed, os_code(&error));
            self.problems.push(format!(
                "{PROBLEM_KEPT_COPIES}{}：裡面的內容還在磁碟上，可以再按一次「全部清空」。",
                code_note(os_code(&error))
            ));
        } else if !self.no_hint_unsaved {
            // 清單存好了、保留檔也都刪了：啟動時「讀不到」「已改名保留為…」的訊息說的檔案已經不在。
            self.problems.retain(|text| {
                !text.starts_with(PROBLEM_NO_HINT_UNREADABLE) && !text.starts_with(PROBLEM_NO_HINT_CORRUPT)
            });
        }
        self.disarm_clear();
    }

    fn disarm_clear(&mut self) {
        // SAFETY：`self.main` 是本程式的視窗；計時器不存在時 KillTimer 只會回報失敗。
        unsafe {
            let _ = KillTimer(Some(self.main), TIMER_DISARM);
        }
        if std::mem::take(&mut self.clear_armed)
            || self.settings_form.is_some_and(|form| form.page() == views::PAGE_NOHINT)
        {
            self.refresh_no_hint_page();
        }
    }

    /// 在表單上按了 Enter：焦點在按鈕上就等於按那個按鈕。
    fn click_focused(&self) {
        // SAFETY：GetFocus 沒有前提。
        let focus = unsafe { GetFocus() };
        if form::is_button(focus) {
            // SAFETY：`focus` 是本程式的按鈕。這個訊息讓按鈕像被滑鼠按了一下。
            unsafe { SendMessageW(focus, BM_CLICK, wparam(0), lparam(0)) };
        }
    }

    fn on_settings(&mut self, control: u16) {
        let Some(form) = self.settings_form else { return };
        match control {
            ID_ESCAPE if self.capturing => self.end_capture(),
            ID_ESCAPE => self.close(FormKind::Settings),
            // SAFETY：GetFocus 沒有前提。
            ID_ENTER => match form::id_of(unsafe { GetFocus() }) {
                id::BLOCK_INPUT => self.add_app(AppList::BlockEnter),
                id::DISABLED_INPUT => self.add_app(AppList::Disabled),
                _ => self.click_focused(),
            },
            nav if (id::NAV_FIRST..id::NAV_FIRST + views::NAV_LABELS.len() as u16).contains(&nav) => {
                // 分頁只有五個，差值一定放得進 u8。
                self.show_page((nav - id::NAV_FIRST) as u8);
            }
            id::AUTOSTART => self.toggle_autostart(),
            id::HOTKEY_CHANGE if self.capturing => self.end_capture(),
            id::HOTKEY_CHANGE => self.begin_capture(),
            id::HOTKEY_RESET => self.reset_hotkey(),
            id::BLOCK_ADD => self.add_app(AppList::BlockEnter),
            id::BLOCK_REMOVE => self.remove_app(AppList::BlockEnter),
            id::DISABLED_ADD => self.add_app(AppList::Disabled),
            id::DISABLED_REMOVE => self.remove_app(AppList::Disabled),
            id::MANUAL_CHECK | id::LEARNED_CHECK => {
                self.settings.use_manual_phrases = form.checked(id::MANUAL_CHECK);
                self.settings.use_learned_phrases = form.checked(id::LEARNED_CHECK);
                self.save_settings();
                self.reload_phrases();
            }
            id::EXPORT_PICK => {
                if let Some(path) = shell::pick_text_file(form.window()) {
                    self.settings.exported_phrases_path = Some(path);
                    self.save_settings();
                    self.reload_phrases();
                }
            }
            id::EXPORT_CLEAR => {
                self.settings.exported_phrases_path = None;
                self.save_settings();
                self.reload_phrases();
            }
            id::RELOAD => self.reload_phrases(),
            id::NOHINT_REMOVE => self.remove_no_hint(),
            id::NOHINT_CLEAR => self.clear_no_hint(),
            id::ABOUT_LINK => {
                shell::open(views::REPO_URL);
            }
            id::ABOUT_COPY => {
                let copied = shell::copy_text(form.window(), views::REPO_URL);
                form.set_text(id::ABOUT_COPY, if copied { views::COPIED_LABEL } else { views::COPY_FAILED_LABEL });
            }
            id::LICENSE_TOGGLE => {
                self.license_open = !self.license_open;
                views::about_layout(form, self.license_open);
            }
            id::THIRD_PARTY => self.open_licenses(true),
            _ => {}
        }
    }

    // ── 第三方授權視窗 ──

    fn open_licenses(&mut self, show: bool) {
        if self.licenses_form.is_none() {
            self.licenses_form = views::build_licenses(&self.icons);
            let Some(form) = self.licenses_form else {
                self.logger.record(Module::App, Code::WindowFailed, None);
                return;
            };
            // 搜尋不分大小寫。內容是英文，只需要處理 ASCII；位置要和編輯框裡的文字一致，所以從編輯框讀回來。
            self.notices = form
                .text(id::NOTICES)
                .encode_utf16()
                .map(|unit| match u8::try_from(unit) {
                    Ok(byte) => u16::from(byte.to_ascii_lowercase()),
                    Err(_) => unit,
                })
                .collect();
            form.focus(id::FIND_INPUT);
        }
        if let (Some(form), true) = (self.licenses_form, show) {
            form.present();
        }
    }

    fn find_next(&self) {
        let Some(form) = self.licenses_form else { return };
        let needle: Vec<u16> = form.text(id::FIND_INPUT).to_ascii_lowercase().encode_utf16().collect();
        if needle.is_empty() {
            form.set_text(id::FIND_STATUS, "");
            return;
        }
        let area = form.item(id::NOTICES);
        let (mut start, mut end) = (0u32, 0u32);
        // SAFETY：這個訊息把目前選取範圍的頭尾寫進兩個 u32，兩個位置在呼叫期間有效。
        unsafe {
            SendMessageW(
                area,
                EM_GETSEL,
                wparam(std::ptr::from_mut(&mut start) as usize),
                lparam(std::ptr::from_mut(&mut end) as isize),
            );
        }
        let from = (end as usize).min(self.notices.len());
        let search = |range: std::ops::Range<usize>| {
            self.notices[range.clone()]
                .windows(needle.len())
                .position(|window| window == needle)
                .map(|at| at + range.start)
        };
        let (found, wrapped) = match search(from..self.notices.len()) {
            Some(at) => (Some(at), false),
            None => (search(0..self.notices.len()), true),
        };
        let Some(at) = found else {
            form.set_text(id::FIND_STATUS, "No matches");
            return;
        };
        // SAFETY：`area` 是本程式的編輯框；選取範圍在文字長度之內。
        unsafe {
            SendMessageW(area, EM_SETSEL, wparam(at), lparam((at + needle.len()) as isize));
            SendMessageW(area, EM_SCROLLCARET, wparam(0), lparam(0));
        }
        form.set_text(id::FIND_STATUS, if wrapped { "Continued from the top" } else { "" });
    }

    // ── 首次執行 ──

    fn open_first_run(&mut self, show: bool) {
        if self.first_run_form.is_none() {
            self.first_run_form = views::build_first_run(&self.icons);
            let Some(form) = self.first_run_form else {
                self.logger.record(Module::App, Code::WindowFailed, None);
                return;
            };
            // 開機自動啟動預設勾選。
            form.set_checked(id::FIRST_AUTOSTART, !self.portable);
            form.enable(id::FIRST_AUTOSTART, !self.portable);
            let note = if self.portable {
                "用 --data-dir 啟動時不提供開機自動啟動。"
            } else {
                "登入 Windows 後自動在系統匣執行。"
            };
            form.set_text(id::FIRST_AUTOSTART_NOTE, note);

            // 先讓使用者看到筆數和前 20 筆，確認之後才啟用。這裡只是讀出來顯示，還沒有用。
            let config = self.phrase_config(true, true);
            let preview = phrases::load(&config, &decode_big5);
            for (source, check, status, list) in [
                (Source::Manual, id::FIRST_MANUAL_CHECK, id::FIRST_MANUAL_STATUS, id::FIRST_MANUAL_LIST),
                (Source::Learned, id::FIRST_LEARNED_CHECK, id::FIRST_LEARNED_STATUS, id::FIRST_LEARNED_LIST),
            ] {
                let report = preview.report(source);
                let usable = matches!(report.state, SourceState::Loaded(_));
                form.set_text(status, &phrases::describe(&report.state));
                form.set_look(status, if usable { Look::Dim } else { Look::Warn });
                form.set_checked(check, usable);
                form.enable(check, usable);
                let lines = report
                    .path
                    .as_deref()
                    .filter(|_| usable)
                    .and_then(|path| phrases::read_source(source, path, &decode_big5).ok())
                    .map(|import| phrases::preview_lines(&import, PREVIEW_COUNT))
                    .unwrap_or_default();
                form.set_list(list, &lines);
            }
            form.focus(id::FIRST_START);
        }
        if let (Some(form), true) = (self.first_run_form, show) {
            form.present();
        }
    }

    fn confirm_first_run(&mut self) {
        let Some(form) = self.first_run_form else { return };
        self.settings.use_manual_phrases = form.checked(id::FIRST_MANUAL_CHECK);
        self.settings.use_learned_phrases = form.checked(id::FIRST_LEARNED_CHECK);
        self.settings.first_run_done = true;
        if !self.portable
            && let Err(code) = autostart::set(form.checked(id::FIRST_AUTOSTART))
        {
            self.logger.record(Module::App, Code::AutostartFailed, Some(i64::from(code)));
            self.problems.push(format!("{PROBLEM_AUTOSTART}（錯誤代碼 {code}），可以到「設定」再試一次。"));
        }
        self.save_settings();
        self.reload_phrases();
        self.close(FormKind::FirstRun);
    }

    // ── 事件 ──

    fn close(&mut self, kind: FormKind) {
        let slot = match kind {
            FormKind::Settings => {
                self.end_capture();
                self.disarm_clear();
                &mut self.settings_form
            }
            FormKind::Licenses => &mut self.licenses_form,
            FormKind::FirstRun => &mut self.first_run_form,
        };
        if let Some(form) = slot.take() {
            form.destroy();
        }
    }

    /// 「暫停 10 分鐘」到期了就恢復偵測；還沒到期（計時器提早觸發，或剛從睡眠醒來）就照剩下的時間重設計時器。
    fn check_pause_expiry(&mut self) {
        let (Pause::Until { .. }, Some(expires)) = (self.pause, self.pause_expires) else { return };
        let remaining = expires.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            self.set_pause(Pause::Running);
            return;
        }
        // 剩下的時間不會超過 10 分鐘，遠小於 u32 的上限；最少等一個餘裕的長度，免得連續觸發。
        let wait = remaining.max(PAUSE_TIMER_SLACK).as_millis().min(u128::from(PAUSE_MINUTES * MS_PER_MINUTE));
        // SAFETY：`self.main` 是本程式的視窗；同一個編號的計時器會被新的設定取代。
        unsafe { SetTimer(Some(self.main), TIMER_PAUSE, wait as u32, None) };
    }

    fn drain_link(&mut self) {
        while let Some(message) = self.link.take() {
            match message {
                UiMsg::Show { content, anchor, generation } => {
                    let ok = self.overlay.as_mut().is_some_and(|overlay| overlay.show(&content, anchor));
                    // 畫不出來時由背景流程收到這個回覆之後記錄（`Core::handle`），這裡不重複記。
                    self.send(Msg::OverlayShown { generation, ok });
                }
                UiMsg::Hide => {
                    if let Some(overlay) = self.overlay.as_mut() {
                        overlay.hide();
                    }
                }
                UiMsg::NoHintChanged => {
                    if self.settings_form.is_some_and(|form| form.page() == views::PAGE_NOHINT) {
                        self.refresh_no_hint_page();
                    }
                }
            }
        }
    }

    pub fn handle(&mut self, event: UiEvent) {
        match event {
            UiEvent::Link => self.drain_link(),
            UiEvent::TrayMenu => self.tray_menu(),
            UiEvent::TrayOpen | UiEvent::OpenSettings => {
                let page = self.settings_form.map_or(views::PAGE_GENERAL, Form::page);
                self.open_settings(page, true);
            }
            UiEvent::UndoHotkey => self.send(Msg::UndoHotkey),
            // 到期的事件可能已經排在佇列裡，輪到它時使用者卻剛改選了別的暫停方式或重新暫停一次。
            // 只有現在真的是「暫停 10 分鐘」、而且時間到了才恢復。
            UiEvent::Timer(TIMER_PAUSE) => self.check_pause_expiry(),
            UiEvent::Timer(TIMER_DISARM) => self.disarm_clear(),
            UiEvent::Timer(TIMER_SELF_TEST) => self.quit(),
            UiEvent::Timer(_) => {}
            UiEvent::Resumed => {
                // 睡眠喚醒後立刻重裝攔截，不等定期的那一次。
                if let Some(hook) = &self.hook {
                    hook.reinstall();
                }
                self.send(Msg::Refresh);
                // 睡眠期間計時器不一定照著走：醒來時核對一次，到期了就恢復，還沒到就照剩下的時間重設。
                self.check_pause_expiry();
            }
            UiEvent::TaskbarCreated => {
                let paused = self.pause != Pause::Running;
                self.tray.add(paused, self.tip(paused));
            }
            // 控制項的通知裡，只有「按了一下」的代碼是 0；其餘（取得焦點、內容改變等）都不用處理。
            UiEvent::Command { code, .. } if code != 0 => {}
            UiEvent::Command { form: FormKind::Settings, id, .. } => self.on_settings(id),
            UiEvent::Command { form: FormKind::Licenses, id, .. } => match id {
                ID_ESCAPE => self.close(FormKind::Licenses),
                ID_ENTER | id::FIND_NEXT => self.find_next(),
                _ => {}
            },
            UiEvent::Command { form: FormKind::FirstRun, id, .. } => match id {
                ID_ESCAPE => self.close(FormKind::FirstRun),
                ID_ENTER => self.click_focused(),
                id::FIRST_START => self.confirm_first_run(),
                _ => {}
            },
            UiEvent::Close(kind) => self.close(kind),
            UiEvent::Deactivated(FormKind::Settings) => self.end_capture(),
            UiEvent::Deactivated(_) => {}
        }
    }

    /// 訊息送給視窗之前先看一眼。回傳 `true` 表示已經處理，不用再送。
    pub fn pre_translate(&mut self, message: &MSG) -> bool {
        // SAFETY：GetAncestor 接受任何視窗代碼。
        let root = unsafe { GetAncestor(message.hwnd, GA_ROOT) };
        let forms = [self.settings_form, self.licenses_form, self.first_run_form];
        if root.is_invalid() || !forms.iter().flatten().any(|form| form.window() == root) {
            return false;
        }
        let on_settings = self.settings_form.is_some_and(|form| form.window() == root);
        if self.capturing && on_settings && (WM_KEYFIRST..=WM_KEYLAST).contains(&message.message) {
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                // 虛擬鍵碼在 wparam 的低位元。
                self.capture_key(u32::from(low_word(message.wParam.0)));
            }
            return true;
        }
        // 讓 Tab、方向鍵、Enter、Esc 在控制項之間照對話框的習慣運作。
        // SAFETY：`root` 是本程式的表單，`message` 在呼叫期間有效。
        unsafe { IsDialogMessageW(root, message) }.as_bool()
    }

    /// 把指定的畫面畫成圖檔（`--render`）。
    pub fn render(&mut self, view: &str, output: &Path, dpi: Option<u32>) -> std::io::Result<()> {
        let (form, client) = match view {
            "licenses" => {
                self.open_licenses(false);
                (self.licenses_form, views::LICENSES_CLIENT)
            }
            "first-run" => {
                self.open_first_run(false);
                (self.first_run_form, views::FIRST_RUN_CLIENT)
            }
            other => {
                let page = match other {
                    "apps" => views::PAGE_APPS,
                    "phrases" => views::PAGE_PHRASES,
                    "nohint" => views::PAGE_NOHINT,
                    "about" | "about-license" => views::PAGE_ABOUT,
                    _ => views::PAGE_GENERAL,
                };
                self.open_settings(page, false);
                if other == "about-license"
                    && let Some(form) = self.settings_form
                {
                    self.license_open = true;
                    views::about_layout(form, true);
                }
                (self.settings_form, views::SETTINGS_CLIENT)
            }
        };
        let form = form.ok_or_else(|| std::io::Error::other("視窗建立失敗"))?;
        if let Some(dpi) = dpi.and_then(|dpi| i32::try_from(dpi).ok()) {
            form.force_dpi(client, dpi);
        }
        capture::save(form.window(), output)
    }

    /// 程式結束前的收尾。
    pub fn shut_down(mut self) {
        for kind in [FormKind::Settings, FormKind::Licenses, FormKind::FirstRun] {
            self.close(kind);
        }
        self.unregister_hotkey();
        self.tray.remove();
        // 先停鍵盤攔截，再請背景執行緒結束：它結束前會把暫存的按鍵還給使用者。
        self.hook = None;
        self.focus_watch = None;
        let _ = self.sender.send(WorkerMsg::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.overlay = None;
        // SAFETY：`self.main` 是本程式的視窗，之後不再使用。
        unsafe {
            let _ = DestroyWindow(self.main);
        }
    }
}
