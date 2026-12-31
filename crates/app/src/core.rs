//! 背景執行緒的核心：把狀態機、引擎和平台層接起來。
//!
//! 這裡不呼叫任何作業系統功能。要問其他程式或要畫東西時，都透過 [`Platform`]；
//! Windows 的實作在 `win` 模組，測試則用假的平台，所以整條流程可以在任何平台上測試。
//!
//! 設計時沒有細寫、由實作決定的行為：
//!
//! - 偵測的前提分兩層查。便宜的（輸入法狀態、程式名稱、全螢幕、標準密碼框）
//!   在切換視窗後、放開 Shift 或其他可能切換輸入法的鍵之後、滑鼠點擊之後重新查，
//!   另外在有按鍵活動時每隔一段時間查一次。貴的（透過協助工具介面問游標位置和密碼欄）
//!   只在一輪提示第一次要顯示之前查。
//! - 一輪提示的位置在第一次顯示時決定，之後打字只更新內容；
//!   每隔一段時間在背景重查一次，輸入行的上下位置變了才移動提示框，避免左右跳動。
//! - 本程式自己的視窗一律不偵測。
//! - 輸入法狀態偶爾會短暫查不到（對方程式正在忙）。同一個視窗剛剛還查到英文模式時，
//!   先沿用英文、照常累積按鍵，但還沒顯示的提示等查到了才顯示；超過 [`MODE_DOUBT_MS`] 仍查不到才當作查不到。
//! - 打字之後輸入欄位在同一個視窗裡換了（例如 Excel 打第一個字時從格線換到儲存格的編輯框），
//!   是程式自己把輸入交給另一個欄位，累積的按鍵要留著，不當成使用者換了地方。
//! - 開始打字時讀到的不是英文模式，不一定是真的：剛拿到焦點的輸入欄位可能回報過期的狀態。
//!   2026-12-28 實機追蹤：Excel 剛開的活頁簿，格線回報中文模式；1.4 秒後打第一個字，
//!   中間沒有按過 Shift，編輯框回報的是英文模式，前三個按鍵因此沒有被算進去。
//!   所以一段輸入的第一個字元鍵起，先照常累積按鍵、提示不顯示，並早一點重查；
//!   [`MODE_DOUBT_MS`] 以內讀到英文模式才顯示提示，否則當作沒打過。
//!   這段期間單獨按放 Shift、按了打字以外的鍵或點了滑鼠（都可能真的切換了輸入法），就立刻改用讀到的狀態。
//! - 查提示位置逾時，不等於查不到：對方程式可能只是這一刻沒有回應。
//!   2026-12-29 實測：Chrome 上有一句完全沒有提示、原文被送出，記錄檔是「這一次查不到游標位置」；
//!   接著量 468 次查詢，1 次超過時限，其餘約 6 毫秒。所以逾時之後這一輪先留著、提示不顯示也不攔截，
//!   等那一次查詢有答覆（表示對方又有回應）再照第一次顯示的規矩重查一次；
//!   超過 [`ANCHOR_WAIT_MAX_MS`] 才當作查不到。查得到答覆但沒有位置的，仍然立刻當作查不到。

use std::sync::{Arc, Mutex, PoisonError};

use forgotshift_engine::{Engine, Key, UserPhrases};
use forgotshift_hook::{HookEvent, ScreenRect};
use forgotshift_overlay::Content;
use forgotshift_state::{
    Action, Context, ConversionOutcome, ConversionPlan, Event, InputMode, KeyEvent, KeyKind, Machine, Message,
    OverlayTarget, PhaseKind, Snapshot, UndoPlan,
};

use crate::logfile::{Code, Module};
use crate::nohint::NoHintList;
use crate::settings::contains_app;

/// 放開 Shift 這類可能切換輸入法的鍵之後，隔多久重新查輸入法狀態。
///
/// 輸入法要先處理完那個按鍵，馬上查會讀到舊的狀態。還沒有實測過，是起始值。
pub const IME_REQUERY_DELAY_MS: u64 = 60;

/// 滑鼠點擊之後隔多久重新查前提。點擊可能換了輸入欄位，或點了工作列上的中英切換。起始值，未實測。
pub const CLICK_REQUERY_DELAY_MS: u64 = 150;

/// 有按鍵活動時，至少每隔多久重新查一次前提，補上沒有被事件通知到的變化。起始值，未實測。
pub const CONTEXT_POLL_MS: u64 = 1_000;

/// 提示顯示期間，每隔多久在背景重查一次輸入行的位置。起始值，未實測。
pub const REANCHOR_INTERVAL_MS: u64 = 400;

/// 輸入法狀態查不到時，最多沿用「英文」多久。這段期間每隔 [`IME_REQUERY_DELAY_MS`] 重查一次。
///
/// 2026-12-27 在實機用 `probe` 範例觀察到：Excel 啟動、開新活頁簿、進入編輯、關閉時各有一次查不到，
/// 每次不到 1 秒；記事本一次 0.3 秒。取觀察到的上限的兩倍。
pub const MODE_DOUBT_MS: u64 = 2_000;

/// 查提示位置逾時之後，最多再等晚到的答覆多久。超過就當作查不到。
///
/// 2026-12-29 在 Chrome 實測：468 次查詢裡有 1 次超過 150 毫秒的上限，其餘都在 50 毫秒以內（中位數 5.7 毫秒）；
/// 超過的那一次在 150 到 450 毫秒之間恢復。
/// 等待期間每 [`ANCHOR_RETRY_MS`] 才同步查一次（每次最多等 150 毫秒），所以取寬鬆的值，和 [`MODE_DOUBT_MS`] 相同。**只有一筆卡住的資料，是起始值。**
pub const ANCHOR_WAIT_MAX_MS: u64 = 2_000;

/// 等位置的期間，隔多久自己再查一次。
///
/// 逾時的查詢之後會有晚到的答覆來觸發重查；但「查不出是不是密碼欄」的答覆當場就收到了，
/// 不會有第二個，所以要定時重查。間隔和提示顯示期間重查位置的相同。
pub const ANCHOR_RETRY_MS: u64 = REANCHOR_INTERVAL_MS;

/// 按下打字用的鍵之後多久以內，同一個視窗裡的輸入欄位換了，算是程式自己把輸入交給另一個欄位。
///
/// 要涵蓋沒收到切換通知、靠定期重查才發現的情況，所以和 [`CONTEXT_POLL_MS`] 相同。
pub const FOCUS_HANDOFF_MAX_MS: u64 = CONTEXT_POLL_MS;

/// 提示在使用者沒有動作的情況下被收掉的原因。數值寫進記錄檔（`docs/log-codes.md` 的 `I004`），不能改動。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Withdrawn {
    /// 輸入法狀態超過 [`MODE_DOUBT_MS`] 都查不到。
    ModeUnknown = 1,
    /// 輸入法變成中文模式，而且不是剛按過 Shift。
    ModeChinese = 2,
    /// 協助工具介面說這是密碼欄。
    Password = 3,
    /// 前景變成全螢幕的遊戲或簡報。
    Fullscreen = 4,
    /// 輸入欄位換了，但使用者最後按的是打字用的鍵，沒有按別的鍵也沒有點滑鼠。
    FocusMoved = 5,
    /// 這個輸入欄位之前查得到游標位置，這一次查不到。
    CaretLost = 6,
}

/// 兩次前提之間，哪一個變化會讓提示被收掉。使用者自己造成的（暫停、改了程式清單）不算。
fn withdrawal_reason(old: &Context, new: &Context) -> Option<Withdrawn> {
    if new.password_field && !old.password_field {
        Some(Withdrawn::Password)
    } else if new.fullscreen && !old.fullscreen {
        Some(Withdrawn::Fullscreen)
    } else if old.input_mode == InputMode::English {
        match new.input_mode {
            InputMode::Unknown => Some(Withdrawn::ModeUnknown),
            InputMode::Chinese => Some(Withdrawn::ModeChinese),
            InputMode::English => None,
        }
    } else {
        None
    }
}

/// 「請自己切到中文」的訊息。
pub const TEXT_SWITCH_YOURSELF: &str = "已轉成中文，請自己切到中文模式";
/// 「無法還原」的訊息。
pub const TEXT_CANNOT_UNDO: &str = "已經有新的輸入，無法還原";

/// 透過協助工具介面查到的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Located {
    /// 是密碼欄。
    pub password: bool,
    /// 輸入行（游標）在螢幕上的位置。查不到就是 `None`，這時提示畫不出來。
    pub caret: Option<ScreenRect>,
}

/// 背景執行緒需要平台層做的事。
pub trait Platform {
    /// 使用者正在打字的地方。
    type Focus: Copy;

    /// 目前的時間，毫秒，只要遞增即可。要和鍵盤事件的時間同一個基準。
    fn now_ms(&self) -> u64;
    /// 目前的前景視窗與輸入欄位。
    fn focus(&mut self) -> Option<Self::Focus>;
    /// 是否還在同一個視窗的同一個輸入欄位。
    fn same_target(&self, a: &Self::Focus, b: &Self::Focus) -> bool;
    /// 是否還在同一個視窗（輸入欄位可以不同）。
    fn same_window(&self, a: &Self::Focus, b: &Self::Focus) -> bool;
    /// 是不是本程式自己的視窗。
    fn is_own_window(&self, focus: &Self::Focus) -> bool;
    /// 執行檔名稱，例如 `chrome.exe`。
    fn app_name(&mut self, focus: &Self::Focus) -> Option<String>;
    fn input_mode(&mut self, focus: &Self::Focus) -> InputMode;
    /// 輸入欄位是不是標準的密碼輸入框（不用問其他程式就知道的那一種）。
    fn has_password_style(&mut self, focus: &Self::Focus) -> bool;
    fn is_fullscreen(&mut self) -> bool;
    /// 查游標位置和密碼欄，會等到有結果或逾時。逾時回傳 `None`；
    /// 那一次查詢（或排在它前面的那一次）之後有答覆時，一樣要送 [`Msg::Located`]。
    ///
    /// 是不是密碼欄查不出來時也回傳 `None`：要確定不是密碼欄才顯示，查不出來不能當成不是。
    fn locate(&mut self, focus: &Self::Focus) -> Option<Located>;
    /// 在背景查一次，不等結果。查完會收到 [`Msg::Located`]。上一次還沒查完時回傳 `false`。
    fn request_locate(&mut self, focus: &Self::Focus) -> bool;
    /// 取回 [`Platform::request_locate`] 的結果。
    fn take_located(&mut self) -> Option<Located>;
    /// 顯示或更新提示框。畫完要回覆 [`Msg::OverlayShown`]，帶同一個 `generation`。
    fn show(&mut self, content: &Content, anchor: ScreenRect, generation: u64);
    fn hide(&mut self);
    /// 執行轉換，包含暫存與補送使用者的按鍵。
    fn convert(&mut self, focus: &Self::Focus, plan: &ConversionPlan) -> ConversionOutcome;
    /// 執行還原。`tail_len` 是轉換後重打的未完成音節有幾個按鍵。
    /// 回傳 `false` 表示沒有還原成功：多半是沒有動任何文字，也可能是按鍵送到一半失敗。
    fn undo(&mut self, focus: &Self::Focus, plan: &UndoPlan, tail_len: usize) -> bool;
    /// 停止暫存按鍵並補送。
    fn release_held_keys(&mut self);
    /// 取回最近一次 [`Platform::convert`]、[`Platform::undo`] 或 [`Platform::release_held_keys`]
    /// 補送回畫面上的使用者按鍵（只有按下的事件），照補送的順序。取過就清掉。
    fn take_replayed_keys(&mut self) -> Vec<KeyEvent>;
    /// 把最新的狀態交給鍵盤攔截端。
    fn publish(&mut self, snapshot: Snapshot);
    /// 不提示清單有變，請存檔。
    fn no_hint_changed(&mut self, list: &NoHintList);
    fn log(&mut self, module: Module, code: Code, detail: Option<i64>);
}

/// 背景執行緒收到的訊息。
#[derive(Clone, Debug)]
pub enum Msg {
    /// 鍵盤與滑鼠攔截送來的事件。
    Hook(HookEvent),
    /// 前景視窗或輸入欄位可能變了。
    FocusMaybeChanged,
    /// 提示框回報有沒有畫出來。
    OverlayShown {
        generation: u64,
        ok: bool,
    },
    OverlayClick(OverlayTarget),
    /// 使用者按了還原快捷鍵。
    UndoHotkey,
    /// [`Platform::request_locate`] 有結果了，或 [`Platform::locate`] 逾時的那一次查詢晚到了。
    Located,
    /// 暫停或恢復偵測。
    SetPaused(bool),
    /// 設定頁改了程式清單。
    SetApps {
        block_enter: Vec<String>,
        disabled: Vec<String>,
    },
    /// 還原快捷鍵改了。空字串表示目前沒有可用的快捷鍵。
    SetHotkeyText(String),
    /// 造詞重新讀過了。
    SetUserPhrases(UserPhrases),
    /// 重新查一次前提，例如剛啟動、從睡眠喚醒或解鎖之後。
    Refresh,
    /// 沒有別的事，只是到期時間到了。
    Tick,
}

/// 和設定視窗共用的不提示清單。
pub type SharedNoHint = Arc<Mutex<NoHintList>>;

/// 背景執行緒的狀態。
pub struct Core<P: Platform> {
    platform: P,
    machine: Machine,
    engine: Engine<'static>,
    no_hint: SharedNoHint,
    block_enter_apps: Vec<String>,
    disabled_apps: Vec<String>,
    hotkey_text: String,
    paused: bool,

    focus: Option<P::Focus>,
    /// 每換一次輸入欄位加一，用來認出過期的背景查詢結果。
    focus_epoch: u64,
    app: Option<String>,
    own_window: bool,
    /// 協助工具介面說目前的欄位是密碼欄。換欄位時清掉。
    password_by_probe: bool,
    context: Context,
    /// 下一次重新查前提的時間。
    context_due: Option<u64>,
    /// 最近一次按下打字用的鍵（字元或 Backspace）的時間。之後按了其他鍵或點了滑鼠就清掉；單獨的 Shift 不算。
    typed_at_ms: Option<u64>,
    /// 目前這個視窗最近一次查到的明確輸入法狀態（英文或中文）。換視窗時清掉。
    window_mode: Option<InputMode>,
    /// 輸入法狀態從什麼時候開始查不到。查到明確的狀態或換了視窗就清掉。
    mode_unknown_since_ms: Option<u64>,
    /// 輸入法狀態這一刻查不到，先沿用英文。
    mode_assumed: bool,
    /// 開始沿用時提示已經在畫面上。記錄用。
    assumed_over_prompt: bool,
    /// 使用者從什麼時候開始在「讀到的不是英文模式」的情況下打字。這段期間先沿用英文（見模組說明）。
    typing_doubt_since_ms: Option<u64>,
    /// 這一段輸入已經給過寬限，到期時讀到的仍然不是英文模式。
    /// 使用者做了打字以外的事（可能切換了輸入法，或換了地方）才重新給。
    doubt_spent: bool,
    /// 最近一次按下的是 Shift，之後還沒有按下別的鍵。放開時就是一次單獨的按放。
    shift_alone: bool,
    /// 目前的輸入欄位曾經查到過游標位置。
    caret_seen: bool,

    /// 提示框現在該顯示的內容。
    wanted: Option<Content>,
    /// 這一輪提示的位置。
    anchor: Option<ScreenRect>,
    /// 這一輪的位置查不出來（逾時，或查不出是不是密碼欄），從什麼時候開始等。
    /// 等的期間不逐鍵查詢，只隔 [`ANCHOR_RETRY_MS`] 重查一次，或在晚到的答覆回來時重查。
    anchor_wait_since_ms: Option<u64>,
    generation: u64,
    last_locate_ms: u64,
    /// 背景查詢是替哪一個 `focus_epoch` 查的。
    locate_epoch: Option<u64>,
    /// 最近一次轉換後重打了幾個未完成音節的按鍵，還原時要一併刪掉。
    last_tail_len: usize,
}

impl<P: Platform> Core<P> {
    pub fn new(platform: P, engine: Engine<'static>, no_hint: SharedNoHint) -> Core<P> {
        Core {
            platform,
            machine: Machine::new(),
            engine,
            no_hint,
            block_enter_apps: Vec::new(),
            disabled_apps: Vec::new(),
            hotkey_text: String::new(),
            paused: false,
            focus: None,
            focus_epoch: 0,
            app: None,
            own_window: false,
            password_by_probe: false,
            context: Context::default(),
            context_due: None,
            typed_at_ms: None,
            window_mode: None,
            mode_unknown_since_ms: None,
            mode_assumed: false,
            assumed_over_prompt: false,
            typing_doubt_since_ms: None,
            doubt_spent: false,
            shift_alone: false,
            caret_seen: false,
            wanted: None,
            anchor: None,
            anchor_wait_since_ms: None,
            generation: 0,
            last_locate_ms: 0,
            locate_epoch: None,
            last_tail_len: 0,
        }
    }

    pub fn platform(&mut self) -> &mut P {
        &mut self.platform
    }

    pub fn phase(&self) -> PhaseKind {
        self.machine.phase()
    }

    /// 目前套用的前提，診斷與測試用。
    pub fn context(&self) -> Context {
        self.context
    }

    /// 下一次需要被叫醒的時間。到時候請送 [`Msg::Tick`]。
    pub fn next_deadline(&self) -> Option<u64> {
        let anchor_due = self.anchor_wait_since_ms.map(|since| since.saturating_add(ANCHOR_WAIT_MAX_MS));
        let anchor_retry = self.anchor_wait_since_ms.map(|_| self.last_locate_ms.saturating_add(ANCHOR_RETRY_MS));
        [self.machine.next_deadline(), self.context_due, anchor_due, anchor_retry].into_iter().flatten().min()
    }

    /// 處理一個訊息，並把最新的狀態交給鍵盤攔截端。
    pub fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Hook(event) => self.on_hook(event),
            Msg::FocusMaybeChanged | Msg::Refresh => self.refresh_context(),
            Msg::OverlayShown { generation, ok } => {
                if !ok {
                    self.platform.log(Module::Overlay, Code::OverlayShowFailed, None);
                }
                // 只認最新的一次：前面的內容已經被換掉了。
                if generation == self.generation {
                    match self.wanted {
                        Some(Content::Hint { .. }) => self.feed(Event::OverlayShown { ok }),
                        // 擋下 Enter 之後的框畫不出來：不能停在「已擋下」。
                        // 「已轉成中文」或訊息畫不出來：畫面上沒有東西，狀態機不能再當成它在畫面上（會吃掉 Esc）。
                        Some(Content::Blocked { .. } | Content::Converted { .. } | Content::Notice { .. }) if !ok => {
                            self.feed(Event::OverlayShown { ok: false });
                        }
                        _ => {}
                    }
                }
            }
            Msg::OverlayClick(target) => self.feed(Event::OverlayClick(target)),
            Msg::UndoHotkey => self.feed(Event::UndoHotkey),
            Msg::Located => self.on_located(),
            Msg::SetPaused(paused) => {
                self.paused = paused;
                self.refresh_context();
            }
            Msg::SetApps { block_enter, disabled } => {
                self.block_enter_apps = block_enter;
                self.disabled_apps = disabled;
                self.refresh_context();
            }
            Msg::SetHotkeyText(text) => self.hotkey_text = text,
            Msg::SetUserPhrases(user) => self.engine.set_user_phrases(user),
            Msg::Tick => self.feed(Event::Tick),
        }
        if self.context_due.is_some_and(|due| self.platform.now_ms() >= due) {
            self.refresh_context();
        }
        let now = self.platform.now_ms();
        if self.anchor_wait_since_ms.is_some_and(|since| now.saturating_sub(since) >= ANCHOR_WAIT_MAX_MS) {
            // 位置等太久了：當作查不到。
            self.cannot_show(true);
        } else if self.anchor_wait_since_ms.is_some() && now.saturating_sub(self.last_locate_ms) >= ANCHOR_RETRY_MS {
            // 還在等，而且距離上一次查詢夠久了：自己再查一次，不能只靠晚到的答覆（見 `ANCHOR_RETRY_MS`）。
            self.retry_anchor();
        }
        self.show_waiting_hint();
        self.platform.publish(self.machine.snapshot());
    }

    fn on_hook(&mut self, event: HookEvent) {
        match event {
            HookEvent::Key { key, decision, seq } => {
                if key.down {
                    match key.kind {
                        KeyKind::Char(_) | KeyKind::Backspace => self.typed_at_ms = Some(self.platform.now_ms()),
                        // 單獨的 Shift 不會讓輸入欄位換地方。
                        KeyKind::Shift => {}
                        _ => {
                            self.typed_at_ms = None;
                            self.forget_password_probe();
                        }
                    }
                    match key.kind {
                        // 按著 Shift 打字不會切換輸入法；單獨按放要等放開才知道，見下面。
                        KeyKind::Shift => {}
                        KeyKind::Char(_) | KeyKind::Backspace if !key.mods.is_command() => {
                            if matches!(key.kind, KeyKind::Char(_)) && !key.repeat {
                                self.start_typing_doubt();
                            }
                        }
                        // 其他按鍵和組合鍵都可能切換了輸入法，或讓使用者離開這一段輸入。
                        _ => self.end_typing_doubt(),
                    }
                    self.shift_alone = key.kind == KeyKind::Shift;
                } else if key.kind == KeyKind::Shift && std::mem::take(&mut self.shift_alone) {
                    // 單獨按放一次 Shift：微軟注音預設用它切換中英。
                    if self.typing_doubt_since_ms.is_some() {
                        // 寬限期間的按鍵是切換之前打的，當時讀到的不是英文模式。輸入法可能已經切好了，
                        // 所以不管現在讀到什麼，那些按鍵都不能拿來提示：先照「不是英文模式」處理一次，
                        // 把累積的按鍵清掉，再改用現在讀到的狀態。
                        let before = Context { input_mode: InputMode::Chinese, ..self.context };
                        self.context = before;
                        self.feed(Event::Context(before));
                    }
                    self.end_typing_doubt();
                }
                self.feed(Event::Key { key, decision, seq });
                let may_toggle_ime =
                    !key.down && matches!(key.kind, KeyKind::Shift | KeyKind::Modifier | KeyKind::Other);
                // 輸入法狀態查不到時，每個按鍵之後都早一點重查：一恢復就能接著累積按鍵。
                let unknown = self.context.input_mode == InputMode::Unknown;
                let delay = if may_toggle_ime || unknown { IME_REQUERY_DELAY_MS } else { CONTEXT_POLL_MS };
                self.requery_within(delay);
            }
            HookEvent::ForeignKey(kind) => {
                self.typed_at_ms = None;
                self.forget_password_probe();
                self.end_typing_doubt();
                self.feed(Event::ForeignKey(kind));
            }
            HookEvent::MouseDown => {
                self.typed_at_ms = None;
                self.forget_password_probe();
                self.end_typing_doubt();
                self.feed(Event::MouseDown);
                self.requery_within(CLICK_REQUERY_DELAY_MS);
            }
            HookEvent::InstallFailed { code } => {
                self.platform.log(Module::Hook, Code::HookInstallFailed, Some(i64::from(code)));
            }
            HookEvent::HoldTimedOut => self.platform.log(Module::Hook, Code::HoldTimedOut, None),
        }
    }

    /// 一段輸入的第一個字元鍵，而讀到的不是英文模式：先沿用英文累積按鍵，提示不顯示，並早一點重查。
    ///
    /// 已經連續查不到超過 [`MODE_DOUBT_MS`] 的不算，那不是暫時的。
    fn start_typing_doubt(&mut self) {
        let now = self.platform.now_ms();
        let unknown_for_long = self.context.input_mode == InputMode::Unknown
            && self.mode_unknown_since_ms.is_some_and(|since| now.saturating_sub(since) >= MODE_DOUBT_MS);
        if self.context.input_mode == InputMode::English
            || self.focus.is_none()
            || self.doubt_spent
            || unknown_for_long
            // 剛轉換完也算一段新的輸入：使用者可能馬上單按 Shift 切回英文，背景還沒重查就接著打下一句。
            || !matches!(self.machine.phase(), PhaseKind::Idle | PhaseKind::Converted)
            || self.machine.buffered_keys() > 0
        {
            return;
        }
        self.typing_doubt_since_ms = Some(now);
        self.mode_assumed = true;
        self.assumed_over_prompt = false;
        let context = Context { input_mode: InputMode::English, ..self.context };
        self.context = context;
        self.feed(Event::Context(context));
        self.requery_within(IME_REQUERY_DELAY_MS);
    }

    /// 使用者做了打字以外的事：不再沿用英文，改用現在讀到的狀態；下一段輸入重新給一次寬限。
    fn end_typing_doubt(&mut self) {
        self.doubt_spent = false;
        if self.typing_doubt_since_ms.take().is_some() {
            // 寬限期間畫面上沒有提示，沒有東西被收掉，不記原因。
            self.apply_context_noting(false);
        }
    }

    /// 使用者做了可能換欄位的事（點滑鼠、按了打字以外的鍵）。
    ///
    /// 同一個視窗裡換欄位，焦點不一定看得出來：瀏覽器的網頁欄位共用同一個視窗。
    /// 所以「這個欄位是密碼欄」的結論不能再沿用，下一輪提示顯示之前會重查一次；還在密碼欄的話會再查到。
    fn forget_password_probe(&mut self) {
        if std::mem::take(&mut self.password_by_probe) {
            self.apply_context();
        }
    }

    /// 最晚在 `delay_ms` 之後重新查前提。已經排了更早的就不動。
    fn requery_within(&mut self, delay_ms: u64) {
        let due = self.platform.now_ms().saturating_add(delay_ms);
        self.context_due = Some(self.context_due.map_or(due, |current| current.min(due)));
    }

    /// 把事件交給狀態機，並執行它要求的動作。
    fn feed(&mut self, event: Event) {
        let now = self.platform.now_ms();
        let engine = &self.engine;
        let no_hint = &self.no_hint;
        let analyzer = |keys: &[Key]| {
            engine.analyze(keys, &|raw: &str| no_hint.lock().unwrap_or_else(PoisonError::into_inner).contains(raw))
        };
        let actions = self.machine.handle(event, now, &analyzer);
        for action in actions {
            self.perform(action);
        }
    }

    /// 把事件交給狀態機。如果它讓畫面上（或正要顯示）的提示被收掉，把原因寫進記錄檔。
    /// 只記原因的編號，不含任何打字內容。
    fn feed_noting(&mut self, event: Event, reason: Option<Withdrawn>) {
        let prompting = matches!(self.machine.phase(), PhaseKind::Hinting | PhaseKind::Blocked);
        self.feed(event);
        if let Some(reason) = reason
            && prompting
            && self.machine.phase() == PhaseKind::Idle
        {
            self.platform.log(Module::App, Code::HintWithdrawn, Some(reason as i64));
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::ShowHint { preview } => self.present(Content::Hint { preview }),
            Action::ShowBlocked { preview, original } => self.present(Content::Blocked { preview, original }),
            Action::ShowConverted => self.present(Content::Converted { hotkey: self.hotkey_text.clone() }),
            Action::ShowMessage(message) => {
                let text = match message {
                    Message::SwitchToChineseYourself => TEXT_SWITCH_YOURSELF,
                    Message::CannotUndo => TEXT_CANNOT_UNDO,
                };
                self.present(Content::Notice { text: text.to_owned() });
            }
            Action::HideOverlay => {
                self.wanted = None;
                self.anchor = None;
                self.anchor_wait_since_ms = None;
                self.platform.hide();
            }
            Action::Convert(plan) => self.convert(&plan),
            Action::Undo(plan) => self.undo(&plan),
            Action::AddToNoHintList(raw) => {
                let mut list = self.no_hint.lock().unwrap_or_else(PoisonError::into_inner);
                if list.add(&raw) {
                    self.platform.no_hint_changed(&list);
                }
            }
            Action::ReleaseHeldKeys => {
                self.platform.release_held_keys();
                // 轉換沒有進行，文字和輸入法都沒有動。
                self.count_replayed_keys(true);
            }
        }
    }

    /// 取回平台層剛補送回畫面上的使用者按鍵。`count` 為真時把它們當成一般的按鍵接著累積
    /// （見 [`Event::Replayed`]），否則下一句會少算開頭；為假時只是清掉。
    ///
    /// 只有確定它們是英文模式下打在原文後面的時候才能算：轉換成功之後輸入法已經是中文，
    /// 補送的按鍵是交給輸入法的；送鍵失敗時畫面上的文字狀態不明。
    fn count_replayed_keys(&mut self, count: bool) {
        let keys = self.platform.take_replayed_keys();
        if count {
            for key in keys {
                self.feed(Event::Replayed(key));
            }
        }
    }

    fn convert(&mut self, plan: &ConversionPlan) {
        let outcome = match self.focus {
            Some(focus) => self.platform.convert(&focus, plan),
            None => {
                self.platform.release_held_keys();
                ConversionOutcome::Cancelled
            }
        };
        match outcome {
            ConversionOutcome::Done { ime_switched, .. } => {
                self.last_tail_len = plan.replay_keys.chars().count();
                if !ime_switched {
                    self.platform.log(Module::Platform, Code::ImeSwitchFailed, None);
                }
            }
            ConversionOutcome::Failed => self.platform.log(Module::Platform, Code::ConversionFailed, None),
            ConversionOutcome::Cancelled => {}
        }
        self.feed(Event::ConversionFinished(outcome));
        // 取消的轉換沒有動文字，也沒有切換輸入法。
        self.count_replayed_keys(outcome == ConversionOutcome::Cancelled);
        // 輸入法狀態剛被改過。
        self.requery_within(IME_REQUERY_DELAY_MS);
    }

    fn undo(&mut self, plan: &UndoPlan) {
        let ok = match self.focus {
            Some(focus) => self.platform.undo(&focus, plan, self.last_tail_len),
            None => {
                self.platform.release_held_keys();
                false
            }
        };
        if !ok {
            self.platform.log(Module::Platform, Code::UndoFailed, None);
        }
        self.feed(Event::UndoFinished { ok });
        // 還原成功之後原文回到畫面上，輸入法也切回英文。
        self.count_replayed_keys(ok);
        self.requery_within(IME_REQUERY_DELAY_MS);
    }

    /// 顯示或更新提示框。
    fn present(&mut self, content: Content) {
        let is_hint = matches!(content, Content::Hint { .. });
        // 畫面上還留著訊息時，新一輪的提示不能沿用它的位置：
        // 顯示前的檢查（輸入法狀態、密碼欄）都在 `find_anchor`，已經有位置就不會做。
        if is_hint && matches!(self.wanted, Some(Content::Notice { .. } | Content::Converted { .. })) {
            self.anchor = None;
        }
        self.wanted = Some(content);
        // 位置還在等晚到的答覆時不再查：內容留著，答覆到了再畫（見 `retry_anchor`）。
        if self.anchor.is_none() && (self.anchor_wait_since_ms.is_some() || !self.find_anchor(is_hint)) {
            return;
        }
        self.show_wanted();
    }

    /// 把 `wanted` 畫在 `anchor`。
    fn show_wanted(&mut self) {
        let (Some(content), Some(anchor)) = (self.wanted.clone(), self.anchor) else { return };
        self.generation += 1;
        self.platform.show(&content, anchor, self.generation);

        // 輸入行可能換行了：隔一段時間在背景重查，不擋住按鍵的處理。
        let now = self.platform.now_ms();
        if now.saturating_sub(self.last_locate_ms) >= REANCHOR_INTERVAL_MS
            && let Some(focus) = self.focus
        {
            self.last_locate_ms = now;
            if self.platform.request_locate(&focus) {
                self.locate_epoch = Some(self.focus_epoch);
            }
        }
    }

    /// 一輪提示第一次要顯示：再確認一次前提，並查出要畫在哪裡。
    /// 回傳 `false` 表示這次不顯示，該做的後續已經處理好。
    fn find_anchor(&mut self, is_hint: bool) -> bool {
        if is_hint {
            // 顯示提示之前要再確認一次輸入法狀態。
            self.refresh_context();
            if self.wanted.is_none() || self.machine.phase() != PhaseKind::Hinting {
                return false;
            }
            if self.mode_assumed {
                // 輸入法狀態這一刻查不到：內容留著，等查到是英文模式再顯示（見 `show_waiting_hint`）。
                return false;
            }
        }
        // 提示和擋下 Enter 之後的框畫不出來時，都要讓狀態機知道（見 `cannot_show`）。
        let prompt = is_hint || matches!(self.wanted, Some(Content::Blocked { .. }));
        let Some(focus) = self.focus else { return self.cannot_show(prompt) };
        let located = self.platform.locate(&focus);
        self.last_locate_ms = self.platform.now_ms();
        match located {
            Some(Located { password: true, .. }) => {
                self.password_by_probe = true;
                self.apply_context();
                self.cannot_show(prompt)
            }
            Some(Located { caret: Some(rect), .. }) => {
                self.anchor = Some(rect);
                self.anchor_wait_since_ms = None;
                self.caret_seen = true;
                true
            }
            Some(Located { caret: None, .. }) => self.cannot_show(prompt),
            None => {
                // 逾時：對方這一刻沒有回應。這一輪先留著，等那一次查詢有答覆再重查（見 `retry_anchor`）。
                self.anchor_wait_since_ms.get_or_insert(self.last_locate_ms);
                false
            }
        }
    }

    /// 逾時的那一次查詢有答覆了（表示對方又有回應），或等了一段時間：
    /// 照第一次顯示的規矩重查一次，查得到就把等著的內容畫出來。
    fn retry_anchor(&mut self) {
        let since = self.anchor_wait_since_ms.take();
        let Some(content) = self.wanted.clone() else { return };
        if self.find_anchor(matches!(content, Content::Hint { .. })) {
            self.show_wanted();
        } else if self.anchor_wait_since_ms.is_some() {
            // 又逾時了：期限從第一次逾時算起。
            self.anchor_wait_since_ms = since;
        }
    }

    /// 提示的內容已經有了，但還沒有位置：輸入法狀態剛才查不到，或輸入欄位剛換手。現在補上。
    fn show_waiting_hint(&mut self) {
        if self.mode_assumed || self.anchor.is_some() || self.machine.phase() != PhaseKind::Hinting {
            return;
        }
        if let Some(content @ Content::Hint { .. }) = self.wanted.clone() {
            self.present(content);
        }
    }

    /// 提示畫不出來：這時完全不偵測、不攔截。
    ///
    /// `prompt` 表示畫不出來的是提示，或擋下 Enter 之後的框；其他內容（訊息）畫不出來不影響偵測。
    fn cannot_show(&mut self, prompt: bool) -> bool {
        self.wanted = None;
        self.anchor_wait_since_ms = None;
        self.platform.hide();
        let phase = self.machine.phase();
        if prompt && matches!(phase, PhaseKind::Hinting | PhaseKind::Blocked) {
            if self.caret_seen {
                self.platform.log(Module::App, Code::HintWithdrawn, Some(Withdrawn::CaretLost as i64));
            }
            self.feed(Event::OverlayShown { ok: false });
        } else if phase == PhaseKind::Converted {
            // 「已轉成中文」或訊息畫不出來：畫面上沒有東西了，狀態機不能再當成它在畫面上（會吃掉 Esc）。
            self.feed(Event::OverlayShown { ok: false });
        }
        false
    }

    fn on_located(&mut self) {
        let Some(located) = self.platform.take_located() else { return };
        let for_this_field = self.locate_epoch.take() == Some(self.focus_epoch);
        if self.anchor_wait_since_ms.is_some() {
            // 不管這個答覆是替哪一個欄位查的，它回來了就表示查詢不再卡住。答覆本身不用，重查才是最新的。
            self.retry_anchor();
            return;
        }
        if !for_this_field {
            return;
        }
        if located.password {
            self.password_by_probe = true;
            self.apply_context();
            return;
        }
        if let (Some(new), Some(old), Some(content)) = (located.caret, self.anchor, self.wanted.clone())
            && (new.top != old.top || new.bottom != old.bottom)
        {
            self.anchor = Some(new);
            self.generation += 1;
            self.platform.show(&content, new, self.generation);
        }
    }

    /// 重新查輸入欄位和偵測的前提。
    fn refresh_context(&mut self) {
        self.context_due = None;
        let current = self.platform.focus();
        let changed = match (&self.focus, &current) {
            (Some(old), Some(new)) => !self.platform.same_target(old, new),
            (None, None) => false,
            _ => true,
        };
        if changed {
            let same_window = match (&self.focus, &current) {
                (Some(old), Some(new)) => self.platform.same_window(old, new),
                _ => false,
            };
            let typed_recently =
                self.typed_at_ms.is_some_and(|at| self.platform.now_ms().saturating_sub(at) <= FOCUS_HANDOFF_MAX_MS);
            // 打字之後同一個視窗裡的輸入欄位換了：程式自己把輸入交給另一個欄位，累積的按鍵留著。
            let handed_over = same_window && typed_recently && self.machine.buffered_keys() > 0;
            self.focus = current;
            self.focus_epoch += 1;
            self.app = current.and_then(|focus| self.platform.app_name(&focus));
            self.own_window = current.is_some_and(|focus| self.platform.is_own_window(&focus));
            self.password_by_probe = false;
            self.anchor = None;
            // 等的是舊欄位的答覆。新的欄位直接查，不用等它。
            self.anchor_wait_since_ms = None;
            self.caret_seen = false;
            if !same_window {
                self.window_mode = None;
                self.mode_unknown_since_ms = None;
            }
            if !handed_over {
                // 換了地方：先前的寬限不再適用，新的輸入欄位重新給一次。寬限期間畫面上沒有提示，不記原因。
                let doubting = self.typing_doubt_since_ms.take().is_some();
                self.doubt_spent = false;
                self.feed_noting(Event::FocusChanged, (typed_recently && !doubting).then_some(Withdrawn::FocusMoved));
            }
        }
        self.apply_context();
    }

    /// 決定這一次查到的輸入法狀態要不要照單全收。
    ///
    /// 查到英文或中文一律採信。查不到時，如果同一個視窗剛剛還是英文模式，先沿用英文，
    /// 並且早一點重查；連續查不到超過 [`MODE_DOUBT_MS`] 才當作查不到。
    ///
    /// 例外是使用者剛開始打字的寬限（見 [`Core::start_typing_doubt`]）：期間讀到的不是英文模式也先沿用英文。
    fn settle_input_mode(&mut self, read: InputMode) -> InputMode {
        let now = self.platform.now_ms();
        if let Some(since) = self.typing_doubt_since_ms {
            if read != InputMode::English && now.saturating_sub(since) < MODE_DOUBT_MS {
                if read == InputMode::Unknown {
                    self.mode_unknown_since_ms.get_or_insert(now);
                }
                self.requery_within(IME_REQUERY_DELAY_MS);
                return InputMode::English;
            }
            // 讀到英文模式，或寬限到期。
            self.typing_doubt_since_ms = None;
            self.doubt_spent = read != InputMode::English;
        }
        let lasted = self.mode_unknown_since_ms.map_or(0, |since| now.saturating_sub(since));
        let assume =
            read == InputMode::Unknown && lasted < MODE_DOUBT_MS && self.window_mode == Some(InputMode::English);
        if assume {
            self.mode_unknown_since_ms.get_or_insert(now);
            if !self.mode_assumed {
                self.mode_assumed = true;
                // 有位置表示提示已經畫在畫面上了。
                self.assumed_over_prompt = self.wanted.is_some() && self.anchor.is_some();
            }
            self.requery_within(IME_REQUERY_DELAY_MS);
            return InputMode::English;
        }
        if self.mode_assumed {
            self.mode_assumed = false;
            // 查到是英文：先前的查不到是暫時的，提示沒有被收掉。留一筆紀錄，數字是持續了幾毫秒。
            if self.assumed_over_prompt && read == InputMode::English {
                self.platform.log(Module::App, Code::ModeBlipIgnored, i64::try_from(lasted).ok());
            }
        }
        if read == InputMode::Unknown {
            if self.mode_unknown_since_ms.is_none() {
                // 剛換到這個視窗就查不到：沒有可以沿用的狀態，但一樣早一點重查。
                self.mode_unknown_since_ms = Some(now);
            }
            if lasted < MODE_DOUBT_MS {
                self.requery_within(IME_REQUERY_DELAY_MS);
            }
        } else {
            self.window_mode = Some(read);
            self.mode_unknown_since_ms = None;
        }
        read
    }

    fn apply_context(&mut self) {
        self.apply_context_noting(true);
    }

    /// `note` 是 `false` 時，提示因此被收掉也不寫進記錄檔。
    fn apply_context_noting(&mut self, note: bool) {
        // 打字寬限期間提示沒有顯示過，結束時沒有東西被收掉。
        let doubting = self.typing_doubt_since_ms.is_some();
        let in_list = |list: &[String]| self.app.as_deref().is_some_and(|app| contains_app(list, app));
        let app_blocks_enter = in_list(&self.block_enter_apps);
        let app_disabled = self.own_window || in_list(&self.disabled_apps);
        let context = match self.focus {
            Some(focus) => {
                let read = self.platform.input_mode(&focus);
                Context {
                    input_mode: self.settle_input_mode(read),
                    password_field: self.password_by_probe || self.platform.has_password_style(&focus),
                    fullscreen: self.platform.is_fullscreen(),
                    app_disabled,
                    app_blocks_enter,
                    paused: self.paused,
                }
            }
            // 沒有前景視窗：輸入法狀態不明，不偵測。
            None => {
                self.mode_assumed = false;
                self.typing_doubt_since_ms = None;
                Context { paused: self.paused, ..Context::default() }
            }
        };
        if context != self.context {
            let reason = if note && !doubting { withdrawal_reason(&self.context, &context) } else { None };
            self.context = context;
            self.feed_noting(Event::Context(context), reason);
        }
    }
}

#[cfg(test)]
mod tests;
