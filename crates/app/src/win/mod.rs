//! ForgotShift 在 Windows 上的主程式。
//!
//! 三條執行緒：
//!
//! - 介面執行緒（這裡的 [`run`]）：系統匣、提示框、設定視窗，以及監看視窗切換。
//! - 鍵盤攔截執行緒（`hook`）：只決定按鍵放行或擋下，把事件交給背景執行緒。
//! - 背景執行緒（[`worker`]）：查詞庫、判斷前提、執行轉換與還原。

mod app;
mod autostart;
mod capture;
mod events;
mod form;
mod gdi;
mod icons;
mod link;
mod platform;
mod shell;
mod theme;
mod tray;
mod util;
mod views;
mod worker;

use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DispatchMessageW, FindWindowW, GetMessageW, MB_ICONWARNING, MB_OK, MSG,
    MessageBoxW, PostMessageW, TranslateMessage,
};
use windows::core::{PCWSTR, w};

use crate::cli::{Mode, Options};
use crate::logfile::{Code, Logger, Module};
use crate::paths;

/// 程式結束時回報給系統的代碼。
const EXIT_OK: i32 = 0;
const EXIT_FAILED: i32 = 1;
const EXIT_USAGE: i32 = 2;

/// 「已經有一個 ForgotShift 在執行」的記號。程式結束時自動消失。
struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY：這個代碼是 `single_instance` 取得的，之後不再使用。
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// 確認沒有另一個 ForgotShift 在執行。已經有的話這一個回傳 `None`；
/// `open_settings` 是 `true` 時另外請原本那一個開啟設定視窗。
///
/// 兩個同時執行會各裝一組鍵盤攔截，同一段字會被提示和轉換兩次。
fn single_instance(open_settings: bool) -> Option<Instance> {
    // SAFETY：名稱是以 0 結尾的字串常數；不需要特別的安全性設定。
    let Ok(handle) = (unsafe { CreateMutexW(None, false, w!("Local\\ForgotShift.SingleInstance")) }) else {
        // 連記號都建不起來時無從判斷，照常啟動。
        return Some(Instance(HANDLE::default()));
    };
    let instance = Instance(handle);
    // SAFETY：GetLastError 沒有前提。記號已經存在時，建立仍然成功，但錯誤代碼會是這一個。
    if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
        return Some(instance);
    }
    if open_settings {
        // SAFETY：類別名稱是以 0 結尾的字串常數；訊息不帶指標。先允許對方把視窗帶到前景，否則系統會擋。
        unsafe {
            if let Ok(window) = FindWindowW(app::MAIN_CLASS, PCWSTR::null()) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(Some(window), app::WM_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
            }
        }
    }
    None
}

/// 程式內部出錯（panic）時記錄下來並立刻結束整個程式。
///
/// 只讓出錯的那條執行緒停掉的話，鍵盤攔截還在、背景卻沒有人處理，行為會變得難以預期。
/// 整個結束最安全：系統會自動移除鍵盤攔截，鍵盤恢復原狀。只記錄出錯的程式行號，不記錄任何內容。
///
/// 用一般的結束，不用 `abort`：`abort` 在 Windows 上會交給錯誤報告處理，可能留下記憶體傾印，
/// 裡面可能有還在累積的按鍵（打過的內容只留在記憶體）。
fn exit_on_panic(logger: Arc<Logger>) {
    std::panic::set_hook(Box::new(move |info| {
        let line = info.location().map(|location| i64::from(location.line()));
        logger.record(Module::App, Code::InternalError, line);
        std::process::exit(PANIC_EXIT_CODE);
    }));
}

/// 程式內部出錯時的結束碼，和 Rust 程式因為 panic 結束時慣用的相同。
const PANIC_EXIT_CODE: i32 = 101;

/// 命令列參數看不懂：告訴使用者之後結束。
pub fn usage_error(problem: &str) -> i32 {
    let text = super::win::util::wide(&format!("{problem}\n\n一般使用不需要加任何參數。"));
    // SAFETY：兩個字串都以 0 結尾，呼叫期間有效。
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), w!("ForgotShift"), MB_OK | MB_ICONWARNING) };
    EXIT_USAGE
}

/// 執行程式，直到使用者從系統匣選「結束」。回傳要回報給系統的結束代碼。
pub fn run(options: &Options) -> i32 {
    // 資訊清單已經宣告過；這裡再設一次，讓沒有資訊清單的建置（例如開發中）也有相同的行為。
    // 已經設定過時會失敗，沒有需要處理的事。
    // SAFETY：只傳遞一個系統定義的常數。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let dirs = paths::from_env(options.data_dir.clone());
    let logger = Arc::new(Logger::new(dirs.logs.clone()));
    exit_on_panic(Arc::clone(&logger));

    if let Mode::Render { view, output, dpi } = &options.mode {
        let Some(mut app) = app::App::start(options, dirs, logger) else { return EXIT_FAILED };
        let result = app.render(view, output, *dpi);
        app.shut_down();
        return if result.is_ok() { EXIT_OK } else { EXIT_FAILED };
    }

    let self_test = options.mode == Mode::SelfTest;
    // 自我檢查時不打擾已經在執行的那一個。
    let Some(_instance) = single_instance(!self_test) else {
        logger.record(Module::App, Code::AlreadyRunning, None);
        // 自我檢查遇到這種情況等於什麼都沒檢查，不能回報成功。
        return if self_test { EXIT_FAILED } else { EXIT_OK };
    };
    logger.record(Module::App, Code::Started, None);
    let Some(mut app) = app::App::start(options, dirs, Arc::clone(&logger)) else { return EXIT_FAILED };
    let mut message = MSG::default();
    loop {
        while let Some(event) = events::pop() {
            app.handle(event);
        }
        // SAFETY：`message` 是有效的可寫入位置。
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        // 0 是結束的訊息，-1 是錯誤：兩者都結束。
        if result.0 <= 0 {
            break;
        }
        if !app.pre_translate(&message) {
            // SAFETY：`message` 是剛取得的訊息。
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    let failed = self_test && !app.started_cleanly();
    app.shut_down();
    logger.record(Module::App, Code::Stopped, None);
    if failed { EXIT_FAILED } else { EXIT_OK }
}
