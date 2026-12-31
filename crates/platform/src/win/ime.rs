//! 輸入法狀態的查詢與設定。
//!
//! 微軟注音沒有公開的查詢介面。這裡用的是相容舊版輸入法的訊息：
//! 對輸入欄位的預設輸入法視窗送 `WM_IME_CONTROL`。2026-12-29 在記事本、LINE、Chrome、Edge、Excel
//! 實測過查詢與切換；Windows Terminal 查不到，其他程式沒有測過。

use std::thread::sleep;
use std::time::{Duration, Instant};

use forgotshift_state::InputMode;
use windows::Win32::Foundation::{ERROR_SUCCESS, ERROR_TIMEOUT, GetLastError, HWND, LPARAM, SetLastError, WPARAM};
use windows::Win32::UI::Input::Ime::{
    IMC_SETCONVERSIONMODE, IME_CMODE_CHARCODE, IME_CMODE_EUDC, IME_CMODE_FIXED, IME_CMODE_FULLSHAPE,
    IME_CMODE_HANJACONVERT, IME_CMODE_KATAKANA, IME_CMODE_NATIVE, IME_CMODE_NOCONVERSION, IME_CMODE_RESERVED,
    IME_CMODE_ROMAN, IME_CMODE_SOFTKBD, IME_CMODE_SYMBOL, ImmGetDefaultIMEWnd,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_IME_CONTROL, WM_INPUTLANGCHANGEREQUEST,
};

use super::focus::Focus;
use super::{hwnd, inject};
use crate::timing::{
    IME_AFTER_ANSWER_MS, IME_NO_ANSWER_POLL_MS, IME_NO_ANSWER_WAIT_MS, IME_SET_ATTEMPTS, IME_SETTLE_MS, LAYOUT_POLL_MS,
    LAYOUT_SWITCH_WAIT_MS, QUERY_TIMEOUT_MS,
};

/// 查詢輸入法轉換模式的指令。Windows SDK 的 `immdev.h` 定義為 `0x0001`；
/// `windows` 套件只收錄了設定用的 `IMC_SETCONVERSIONMODE`。
const IMC_GETCONVERSIONMODE: usize = 0x0001;

/// 查詢輸入法是否開啟的指令。同樣出自 `immdev.h`。
const IMC_GETOPENSTATUS: usize = 0x0005;

/// 轉換模式裡有定義的位元（Windows SDK `imm.h` 的 `IME_CMODE_*`，保留給輸入法自己用的也算）。
///
/// 讀到的數值帶有其他位元時，就不是轉換模式：2026-12-27 實機在 LINE 讀到過一次 `0xFFFF`，
/// 當時工作列顯示的是英文模式。
const DEFINED_MODE_BITS: u32 = IME_CMODE_NATIVE.0
    | IME_CMODE_KATAKANA.0
    | IME_CMODE_FULLSHAPE.0
    | IME_CMODE_ROMAN.0
    | IME_CMODE_CHARCODE.0
    | IME_CMODE_HANJACONVERT.0
    | IME_CMODE_SOFTKBD.0
    | IME_CMODE_NOCONVERSION.0
    | IME_CMODE_EUDC.0
    | IME_CMODE_SYMBOL.0
    | IME_CMODE_FIXED.0
    | IME_CMODE_RESERVED.0;

/// 語言代碼：中文（台灣）。出自 Microsoft 的 Language Identifier Constants and Strings
/// （<https://learn.microsoft.com/en-us/windows/win32/intl/language-identifier-constants-and-strings>）。
const LANGID_ZH_TW: u16 = 0x0404;

/// 語言代碼的低 10 位元是主要語言，其餘是地區。出處同上。
const PRIMARY_LANGUAGE_MASK: u16 = 0x03FF;

/// 主要語言：英文。出處同上。
const LANG_ENGLISH: u16 = 0x09;

/// 一次最多列出幾個已安裝的鍵盤配置。一般使用者只有兩三個。
const MAX_LAYOUTS: usize = 32;

/// 輸入欄位目前使用的鍵盤。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keyboard {
    /// 英文鍵盤（任何地區的英文）。
    English,
    /// 中文（台灣）的輸入法，也就是微軟注音所在的語言。
    TraditionalChinese,
    /// 其他語言，不處理。
    Other,
}

/// 從輸入法讀到的原始數值，診斷用。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ImeReading {
    /// 鍵盤配置的語言代碼。
    pub language: u16,
    /// 轉換模式。查不到時是 `None`。
    pub conversion_mode: Option<usize>,
    /// 輸入法是否開啟。查不到時是 `None`。
    pub open_status: Option<usize>,
}

fn language_of(layout: HKL) -> u16 {
    // 鍵盤配置代碼的低 16 位元是語言代碼。
    (layout.0 as usize & 0xFFFF) as u16
}

/// 輸入欄位所屬執行緒目前的鍵盤配置代碼。
pub fn keyboard_layout(focus: &Focus) -> isize {
    // SAFETY：接受任何執行緒編號，查不到時回傳 0。
    unsafe { GetKeyboardLayout(focus.thread) }.0 as isize
}

/// 輸入欄位目前使用的鍵盤。
pub fn keyboard(focus: &Focus) -> Keyboard {
    let language = language_of(HKL(keyboard_layout(focus) as *mut core::ffi::c_void));
    if language == LANGID_ZH_TW {
        Keyboard::TraditionalChinese
    } else if language & PRIMARY_LANGUAGE_MASK == LANG_ENGLISH {
        Keyboard::English
    } else {
        Keyboard::Other
    }
}

fn ime_window(focus: &Focus) -> Option<HWND> {
    // SAFETY：接受任何視窗代碼，查不到時回傳空值。
    let window = unsafe { ImmGetDefaultIMEWnd(hwnd(focus.control)) };
    (!window.is_invalid()).then_some(window)
}

/// 對一個視窗送控制指令的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reply {
    /// 對方的答覆。
    Value(usize),
    /// 等了 [`QUERY_TIMEOUT_MS`] 對方都沒有處理：它這一刻沒有回應，晚一點可能就有。
    TimedOut,
    /// 其他原因送不到，例如視窗已經不存在。
    Failed,
}

/// 對輸入法視窗送一個控制指令，並分辨沒有答覆的原因。
fn send_control(ime: HWND, command: usize, data: isize) -> Reply {
    let mut reply = 0usize;
    // 這個函式失敗時不一定會留下錯誤代碼，所以先清掉，之後讀到的才是這一次的
    // （<https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendmessagetimeoutw>）。
    // SAFETY：`reply` 是有效的可寫入位置；訊息只帶數值，沒有指標。SetLastError 沒有前提。
    let sent = unsafe {
        SetLastError(ERROR_SUCCESS);
        SendMessageTimeoutW(
            ime,
            WM_IME_CONTROL,
            WPARAM(command),
            LPARAM(data),
            SMTO_ABORTIFHUNG,
            QUERY_TIMEOUT_MS,
            Some(&mut reply),
        )
    };
    if sent.0 != 0 {
        return Reply::Value(reply);
    }
    // SAFETY：GetLastError 沒有前提，讀的是這條執行緒剛才那個呼叫留下的代碼。
    if unsafe { GetLastError() } == ERROR_TIMEOUT { Reply::TimedOut } else { Reply::Failed }
}

/// 對輸入法視窗送一個控制指令，回傳它的答覆。逾時或失敗回傳 `None`。
fn control(ime: HWND, command: usize, data: isize) -> Option<usize> {
    match send_control(ime, command, data) {
        Reply::Value(reply) => Some(reply),
        Reply::TimedOut | Reply::Failed => None,
    }
}

/// 讀取輸入法的原始狀態，診斷用。
pub fn read_ime(focus: &Focus) -> ImeReading {
    let language = language_of(HKL(keyboard_layout(focus) as *mut core::ffi::c_void));
    let ime = ime_window(focus);
    ImeReading {
        language,
        conversion_mode: ime.and_then(|ime| control(ime, IMC_GETCONVERSIONMODE, 0)),
        open_status: ime.and_then(|ime| control(ime, IMC_GETOPENSTATUS, 0)),
    }
}

/// 把讀到的轉換模式換成中文模式或英文模式。
///
/// 只看「本國文字」位元。讀不到，或讀到的數值帶有沒定義的位元，就回報無法判斷，
/// 由呼叫端當成中文模式處理（寧可漏掉，也不要在正常打中文時跳出來）。
fn mode_from_conversion(mode: Option<usize>) -> InputMode {
    match mode {
        Some(mode) if mode & !(DEFINED_MODE_BITS as usize) != 0 => InputMode::Unknown,
        Some(mode) if mode & IME_CMODE_NATIVE.0 as usize != 0 => InputMode::Chinese,
        Some(_) => InputMode::English,
        None => InputMode::Unknown,
    }
}

/// 切換輸入法模式時讀到的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reading {
    /// 對方有答覆。答覆看不懂、或根本沒有輸入法視窗時是 [`InputMode::Unknown`]。
    Mode(InputMode),
    /// 對方這一刻沒有回應（查詢逾時）。和查不出來不同：等它恢復回應就讀得到。
    NoAnswer,
}

/// 讀中文（台灣）輸入法的模式，並分辨對方是不是這一刻沒有回應。
fn read_mode(focus: &Focus) -> Reading {
    let Some(ime) = ime_window(focus) else { return Reading::Mode(InputMode::Unknown) };
    match send_control(ime, IMC_GETCONVERSIONMODE, 0) {
        Reply::Value(mode) => Reading::Mode(mode_from_conversion(Some(mode))),
        Reply::TimedOut => Reading::NoAnswer,
        Reply::Failed => Reading::Mode(InputMode::Unknown),
    }
}

/// 中文（台灣）輸入法目前是中文模式還是英文模式。
fn chinese_ime_mode(focus: &Focus) -> InputMode {
    match read_mode(focus) {
        Reading::Mode(mode) => mode,
        Reading::NoAnswer => InputMode::Unknown,
    }
}

/// 目前的輸入狀態。
pub fn input_mode(focus: &Focus) -> InputMode {
    match keyboard(focus) {
        Keyboard::English => InputMode::English,
        Keyboard::TraditionalChinese => chinese_ime_mode(focus),
        Keyboard::Other => InputMode::Unknown,
    }
}

/// 把轉換模式的「本國文字」位元設成指定的值。回傳訊息有沒有送到。
fn set_native(focus: &Focus, native: bool) -> bool {
    let Some(ime) = ime_window(focus) else { return false };
    let Some(mode) = control(ime, IMC_GETCONVERSIONMODE, 0) else { return false };
    let native_bit = IME_CMODE_NATIVE.0 as usize;
    let wanted = if native { mode | native_bit } else { mode & !native_bit };
    // 模式是位元旗標，數值很小，轉成 isize 不會失真。
    control(ime, IMC_SETCONVERSIONMODE as usize, wanted as isize).is_some()
}

/// 要求輸入欄位改用指定的鍵盤配置，並等它生效。
pub fn activate_layout(focus: &Focus, layout: isize) -> bool {
    if layout == 0 {
        return false;
    }
    if keyboard_layout(focus) == layout {
        return true;
    }
    // SAFETY：訊息只帶數值；視窗已經不存在時會回傳錯誤。
    let posted =
        unsafe { PostMessageW(Some(hwnd(focus.control)), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(layout)) };
    if posted.is_err() {
        return false;
    }
    let deadline = Instant::now() + Duration::from_millis(LAYOUT_SWITCH_WAIT_MS);
    while Instant::now() < deadline {
        sleep(Duration::from_millis(LAYOUT_POLL_MS));
        if keyboard_layout(focus) == layout {
            return true;
        }
    }
    false
}

/// 已安裝的鍵盤配置裡，中文（台灣）的那一個。
fn traditional_chinese_layout() -> Option<isize> {
    let mut layouts = [HKL::default(); MAX_LAYOUTS];
    // SAFETY：`layouts` 是有效的可寫入緩衝區。
    let count = unsafe { GetKeyboardLayoutList(Some(&mut layouts)) };
    let count = usize::try_from(count).ok()?.min(layouts.len());
    layouts[..count].iter().find(|layout| language_of(**layout) == LANGID_ZH_TW).map(|layout| layout.0 as isize)
}

/// 把輸入法設成中文模式，並讀回來確認。
///
/// 原本是英文鍵盤時先換到中文（台灣）的輸入法。最多設定 [`IME_SET_ATTEMPTS`] 次，
/// 過了 `deadline` 就不再嘗試。回傳 `true` 表示最後讀到的確實是中文模式。
///
/// 對方的程式這一刻沒有回應時（查詢逾時）會另外等它，最多 [`IME_NO_ANSWER_WAIT_MS`]，
/// 這段時間不受 `deadline` 限制。開始等的時候呼叫一次 `waiting`，讓呼叫端知道這一次會比平常久。
pub fn switch_to_chinese(focus: &Focus, deadline: Instant, waiting: &dyn Fn()) -> bool {
    if keyboard(focus) != Keyboard::TraditionalChinese {
        let Some(layout) = traditional_chinese_layout() else { return false };
        if !activate_layout(focus, layout) {
            return false;
        }
    }
    switch_mode(focus, InputMode::Chinese, deadline, waiting)
}

/// 把輸入法切回英文模式（還原時用）。已經是英文鍵盤時不用做任何事。
/// `deadline` 與 `waiting` 的意思和 [`switch_to_chinese`] 相同。
pub fn switch_to_english(focus: &Focus, deadline: Instant, waiting: &dyn Fn()) -> bool {
    match keyboard(focus) {
        Keyboard::English => true,
        Keyboard::TraditionalChinese => switch_mode(focus, InputMode::English, deadline, waiting),
        Keyboard::Other => false,
    }
}

/// 鍵盤配置代碼是不是英文鍵盤。
pub fn is_english_layout(layout: isize) -> bool {
    language_of(HKL(layout as *mut core::ffi::c_void)) & PRIMARY_LANGUAGE_MASK == LANG_ENGLISH
}

/// 切換流程要做的每一種動作。和實際呼叫 Windows 的部分分開，才測得到對方沒有回應的各種情況。
trait SwitchSteps {
    /// 讀目前的模式。
    fn read(&mut self) -> Reading;
    /// 把模式設成要的那一個。要先讀到目前的模式才設得了，對方沒有回應時等於沒做。
    fn set(&mut self);
    /// 單獨按一下 Shift：微軟注音預設的切換鍵。
    fn tap_shift(&mut self);
    /// 使用者還在同一個輸入欄位。
    fn still_here(&mut self) -> bool;
    /// 從切換開始算起過了幾毫秒。
    fn elapsed_ms(&mut self) -> u64;
    fn wait_ms(&mut self, ms: u64);
    /// 對方沒有回應，接下來要等它：讓呼叫端知道這一次會比平常久。
    fn waiting_for_answer(&mut self);
}

/// 把輸入法切到 `wanted`，並讀回來確認。`budget_ms` 是對方有回應時，從現在起最多可以花多久。
///
/// 對方沒有回應時（例如它正忙著處理剛送進去的文字）不算在裡面：這時設定不進去，按 Shift 也無從確認，
/// 所以只等，最多 [`IME_NO_ANSWER_WAIT_MS`]。等到它有回應，再給 [`IME_AFTER_ANSWER_MS`] 照平常的方式切換。
fn switch_with(steps: &mut dyn SwitchSteps, wanted: InputMode, budget_ms: u64) -> bool {
    let mut attempts = 0;
    let mut budget_ms = budget_ms;
    // 對方第一次沒有回應之後，最晚等到什麼時候。整個切換只算一次，不會每停頓一次就重新計時。
    let mut no_answer_limit_ms: Option<u64> = None;
    let mut waiting = false;
    loop {
        let Reading::Mode(mut current) = steps.read() else {
            let now_ms = steps.elapsed_ms();
            let limit_ms = match no_answer_limit_ms {
                Some(limit_ms) => limit_ms,
                None => {
                    steps.waiting_for_answer();
                    *no_answer_limit_ms.insert(now_ms.saturating_add(IME_NO_ANSWER_WAIT_MS))
                }
            };
            // 使用者離開這個輸入欄位之後就不用等了：切好了他也不在這裡。
            if now_ms >= limit_ms || !steps.still_here() {
                return false;
            }
            waiting = true;
            steps.wait_ms(IME_NO_ANSWER_POLL_MS);
            continue;
        };
        if waiting {
            waiting = false;
            budget_ms = budget_ms.max(steps.elapsed_ms().saturating_add(IME_AFTER_ANSWER_MS));
        }
        if current == wanted {
            // 使用者剛按的切換鍵（例如連按兩下 Shift 的第二下）可能還沒被輸入法處理完：
            // 隔一下再讀一次，兩次都對才算數。
            steps.wait_ms(IME_SETTLE_MS);
            match steps.read() {
                Reading::Mode(mode) if mode == wanted => return true,
                Reading::Mode(mode) => current = mode,
                // 確認的這一次沒有回應：回到上面等它，不能因此去設定或按 Shift。
                Reading::NoAnswer => continue,
            }
        }
        if attempts == IME_SET_ATTEMPTS || steps.elapsed_ms() >= budget_ms {
            return false;
        }
        // 第二次改用微軟注音預設的切換鍵。只有在確定目前是另一個模式時才按：
        // 讀不到狀態時按下去無從確認結果，可能反而切錯。
        // 按鍵是送給目前有焦點的地方，所以還要確定使用者沒有離開這個輸入欄位，否則會切到別的程式的輸入法。
        let still_here = steps.still_here();
        if attempts == 1 && current != InputMode::Unknown && still_here {
            steps.tap_shift();
        } else {
            steps.set();
        }
        attempts += 1;
        steps.wait_ms(IME_SETTLE_MS);
    }
}

/// [`SwitchSteps`] 在 Windows 上的實作。
struct WinSwitch<'a> {
    focus: &'a Focus,
    wanted: InputMode,
    started: Instant,
    waiting: &'a dyn Fn(),
}

impl SwitchSteps for WinSwitch<'_> {
    fn read(&mut self) -> Reading {
        read_mode(self.focus)
    }

    fn set(&mut self) {
        set_native(self.focus, self.wanted == InputMode::Chinese);
    }

    fn tap_shift(&mut self) {
        inject::tap_shift();
    }

    fn still_here(&mut self) -> bool {
        Focus::current().is_some_and(|now| now.same_target(self.focus))
    }

    fn elapsed_ms(&mut self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn wait_ms(&mut self, ms: u64) {
        sleep(Duration::from_millis(ms));
    }

    fn waiting_for_answer(&mut self) {
        (self.waiting)();
    }
}

fn switch_mode(focus: &Focus, wanted: InputMode, deadline: Instant, waiting: &dyn Fn()) -> bool {
    let started = Instant::now();
    let budget_ms = u64::try_from(deadline.saturating_duration_since(started).as_millis()).unwrap_or(u64::MAX);
    switch_with(&mut WinSwitch { focus, wanted, started, waiting }, wanted, budget_ms)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW, WINDOW_EX_STYLE,
        WINDOW_STYLE,
    };
    use windows::core::w;

    use super::*;

    #[test]
    fn the_native_bit_decides_between_chinese_and_english() {
        let fullshape = IME_CMODE_FULLSHAPE.0 as usize;
        let native = IME_CMODE_NATIVE.0 as usize;
        assert_eq!(mode_from_conversion(Some(0)), InputMode::English);
        assert_eq!(mode_from_conversion(Some(fullshape)), InputMode::English);
        assert_eq!(mode_from_conversion(Some(native)), InputMode::Chinese);
        assert_eq!(mode_from_conversion(Some(native | fullshape)), InputMode::Chinese);
        assert_eq!(mode_from_conversion(Some(native | IME_CMODE_RESERVED.0 as usize)), InputMode::Chinese);
    }

    #[test]
    fn a_missing_or_impossible_value_cannot_be_judged() {
        assert_eq!(mode_from_conversion(None), InputMode::Unknown);
        // 實機讀到過的數值：低位元是 1，但其他位元不是任何一種轉換模式。
        assert_eq!(mode_from_conversion(Some(0xFFFF)), InputMode::Unknown);
        assert_eq!(mode_from_conversion(Some(0x1000)), InputMode::Unknown);
    }

    /// 測試裡給切換的時間：和轉換時暫存按鍵的時限相同（state 的 `KEY_HOLD_MAX_MS`）。
    const BUDGET_MS: u64 = 300;

    /// 假的輸入欄位：照時間決定有沒有回應，並記下切換流程對它做過的事。
    struct FakeTarget {
        wanted: InputMode,
        mode: InputMode,
        now_ms: u64,
        /// 從這個時間到 `silent_until_ms` 之間不回應任何查詢。
        silent_from_ms: u64,
        silent_until_ms: u64,
        /// 設定模式有沒有作用。
        set_works: bool,
        /// 使用者在這個時間離開輸入欄位。
        leaves_at_ms: Option<u64>,
        /// 依序做過的事：`set`、`tap`、`waiting`。
        done: Vec<&'static str>,
    }

    impl FakeTarget {
        /// 英文模式、有回應、設定會生效的輸入欄位，要切到中文。
        fn english() -> FakeTarget {
            FakeTarget {
                wanted: InputMode::Chinese,
                mode: InputMode::English,
                now_ms: 0,
                silent_from_ms: 0,
                silent_until_ms: 0,
                set_works: true,
                leaves_at_ms: None,
                done: Vec::new(),
            }
        }

        fn silent(&self) -> bool {
            (self.silent_from_ms..self.silent_until_ms).contains(&self.now_ms)
        }

        /// 沒有回應的查詢要等滿逾時才返回。
        fn time_out(&mut self) {
            self.now_ms += u64::from(QUERY_TIMEOUT_MS);
        }
    }

    impl SwitchSteps for FakeTarget {
        fn read(&mut self) -> Reading {
            if self.silent() {
                self.time_out();
                return Reading::NoAnswer;
            }
            Reading::Mode(self.mode)
        }

        fn set(&mut self) {
            self.done.push("set");
            if self.silent() {
                // 設定之前要先讀到目前的模式，讀不到就不會寫入。
                self.time_out();
            } else if self.set_works {
                self.mode = self.wanted;
            }
        }

        fn tap_shift(&mut self) {
            self.done.push("tap");
            self.mode = match self.mode {
                InputMode::English => InputMode::Chinese,
                InputMode::Chinese => InputMode::English,
                InputMode::Unknown => InputMode::Unknown,
            };
        }

        fn still_here(&mut self) -> bool {
            self.leaves_at_ms.is_none_or(|at| self.now_ms < at)
        }

        fn elapsed_ms(&mut self) -> u64 {
            self.now_ms
        }

        fn wait_ms(&mut self, ms: u64) {
            self.now_ms += ms;
        }

        fn waiting_for_answer(&mut self) {
            self.done.push("waiting");
        }
    }

    #[test]
    fn a_target_that_answers_is_set_once_and_read_back_twice() {
        let mut target = FakeTarget::english();
        assert!(switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert_eq!(target.done, ["set"]);
        // 設定之後等一次，讀到中文之後再等一次確認。
        assert_eq!(target.now_ms, IME_SETTLE_MS * 2);
    }

    #[test]
    fn nothing_is_done_when_the_mode_is_already_the_wanted_one() {
        let mut target = FakeTarget { mode: InputMode::Chinese, ..FakeTarget::english() };
        assert!(switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert!(target.done.is_empty());
    }

    #[test]
    fn the_second_attempt_taps_shift_when_setting_had_no_effect() {
        let mut target = FakeTarget { set_works: false, ..FakeTarget::english() };
        assert!(switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert_eq!(target.done, ["set", "tap"]);
    }

    #[test]
    fn shift_is_not_tapped_once_the_user_has_left_and_three_attempts_are_the_most() {
        // 按鍵是送給目前有焦點的地方：使用者離開之後按 Shift 會切到別的程式的輸入法。
        let mut target = FakeTarget { set_works: false, leaves_at_ms: Some(0), ..FakeTarget::english() };
        assert!(!switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert_eq!(target.done, ["set", "set", "set"]);
    }

    #[test]
    fn it_gives_up_when_the_time_runs_out() {
        // 只夠試兩次：每次之後要等 IME_SETTLE_MS。
        let budget_ms = IME_SETTLE_MS + 10;
        let mut target = FakeTarget { set_works: false, leaves_at_ms: Some(0), ..FakeTarget::english() };
        assert!(!switch_with(&mut target, InputMode::Chinese, budget_ms));
        assert_eq!(target.done, ["set", "set"]);
    }

    /// 2026-12-31 在虛擬機量到的情況：記事本第一次出現中文字時停頓了 0.6 秒，
    /// 這段時間查詢全部逾時，原本約 0.3 秒就放棄，模式一次都沒有寫進去。
    const MEASURED_STALL_MS: u64 = 600;

    #[test]
    fn a_target_that_stops_answering_is_waited_for_and_then_switched() {
        let mut target = FakeTarget { silent_until_ms: MEASURED_STALL_MS, ..FakeTarget::english() };
        assert!(switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        // 等的時候不設定（設不進去），等到有回應才設定一次。呼叫端只被告知一次。
        assert_eq!(target.done, ["waiting", "set"]);
        // 對方恢復之後很快就完成：不會把等待的上限用完。
        assert!(target.now_ms < MEASURED_STALL_MS + IME_AFTER_ANSWER_MS, "花了 {} 毫秒", target.now_ms);
    }

    #[test]
    fn waiting_for_an_answer_does_not_use_up_the_attempts() {
        // 恢復之後設定沒有作用，還要能照原本的順序改按 Shift。
        let mut target = FakeTarget { silent_until_ms: MEASURED_STALL_MS, set_works: false, ..FakeTarget::english() };
        assert!(switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert_eq!(target.done, ["waiting", "set", "tap"]);
    }

    #[test]
    fn the_wait_for_an_answer_has_a_limit() {
        let mut target = FakeTarget { silent_until_ms: u64::MAX, ..FakeTarget::english() };
        assert!(!switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert_eq!(target.done, ["waiting"]);
        // 最後一次查詢自己還要等滿逾時，所以會超過上限一點。
        let longest = IME_NO_ANSWER_WAIT_MS + u64::from(QUERY_TIMEOUT_MS) + IME_NO_ANSWER_POLL_MS;
        assert!((IME_NO_ANSWER_WAIT_MS..=longest).contains(&target.now_ms), "花了 {} 毫秒", target.now_ms);
    }

    #[test]
    fn the_wait_stops_as_soon_as_the_user_leaves_the_field() {
        const LEAVES_AT_MS: u64 = 200;
        let mut target =
            FakeTarget { silent_until_ms: u64::MAX, leaves_at_ms: Some(LEAVES_AT_MS), ..FakeTarget::english() };
        assert!(!switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert_eq!(target.done, ["waiting"]);
        let longest = LEAVES_AT_MS + u64::from(QUERY_TIMEOUT_MS) + IME_NO_ANSWER_POLL_MS;
        assert!(target.now_ms <= longest, "花了 {} 毫秒", target.now_ms);
    }

    #[test]
    fn a_read_back_that_gets_no_answer_is_waited_for_too() {
        // 已經是中文模式，但確認的那一次剛好碰上對方沒有回應：不能因此去設定或按 Shift。
        let mut target = FakeTarget {
            mode: InputMode::Chinese,
            silent_from_ms: 1,
            silent_until_ms: MEASURED_STALL_MS,
            ..FakeTarget::english()
        };
        assert!(switch_with(&mut target, InputMode::Chinese, BUDGET_MS));
        assert_eq!(target.done, ["waiting"]);
    }

    /// 在另一條執行緒建立一個看不見、只收訊息的視窗，回傳它的代碼與結束它的方法。
    ///
    /// `answers` 為真時那條執行緒照常處理訊息；為假時建立之後就不再處理，別人送來的訊息會等到逾時。
    fn spawn_window(answers: bool) -> (isize, mpsc::Sender<()>, thread::JoinHandle<()>) {
        let (ready, created) = mpsc::channel();
        let (stop, stopped) = mpsc::channel::<()>();
        let owner = thread::spawn(move || {
            // SAFETY：用系統內建的 STATIC 類別建立只收訊息的視窗，沒有選單和額外參數。
            let window = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!(""),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )
            }
            .expect("建立測試用的視窗");
            // 視窗代碼不能直接帶到另一條執行緒，先轉成整數。
            ready.send(window.0 as isize).expect("交出視窗代碼");
            if answers {
                let mut message = MSG::default();
                while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
                    // SAFETY：`message` 是有效的可寫入位置。別的執行緒傳送來的訊息在這個呼叫裡面處理。
                    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                        // SAFETY：`message` 是剛取得的訊息。
                        unsafe { DispatchMessageW(&message) };
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            } else {
                // 等在這裡的期間不處理任何訊息。
                let _ = stopped.recv();
            }
            // SAFETY：視窗是這條執行緒建立的。
            let _ = unsafe { DestroyWindow(window) };
        });
        (created.recv().expect("等視窗建立"), stop, owner)
    }

    #[test]
    fn a_window_that_handles_messages_gives_a_reply() {
        let (window, stop, owner) = spawn_window(true);
        let reply = send_control(hwnd(window), IMC_GETCONVERSIONMODE, 0);
        stop.send(()).expect("請視窗結束");
        owner.join().expect("視窗的執行緒");
        assert!(matches!(reply, Reply::Value(_)), "{reply:?}");
    }

    #[test]
    fn a_window_that_does_not_handle_messages_in_time_is_a_timeout() {
        let (window, stop, owner) = spawn_window(false);
        let reply = send_control(hwnd(window), IMC_GETCONVERSIONMODE, 0);
        stop.send(()).expect("請視窗結束");
        owner.join().expect("視窗的執行緒");
        assert_eq!(reply, Reply::TimedOut);
    }

    #[test]
    fn a_window_that_no_longer_exists_is_a_failure_and_not_a_timeout() {
        let (window, stop, owner) = spawn_window(true);
        stop.send(()).expect("請視窗結束");
        owner.join().expect("視窗的執行緒");
        assert_eq!(send_control(hwnd(window), IMC_GETCONVERSIONMODE, 0), Reply::Failed);
    }
}
