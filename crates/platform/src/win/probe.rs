//! 查游標位置和密碼欄。
//!
//! 這些查詢要透過協助工具介面問別的程式，對方沒回應時可能卡很久，系統又沒有逾時參數。
//! 所以全部放在專用的執行緒上做，呼叫端最多等 [`PROBE_TIMEOUT_MS`]，或者送出後不等、之後再取答覆。
//! 同一時間只會有一個查詢在進行，不會越積越多。
//!
//! 已知的代價：對瀏覽器這類自己畫輸入欄位的程式，只有 UI Automation 才問得到是不是密碼欄，
//! 而第一次被問到時它們會開啟協助工具支援，之後會多用一些資源。

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use forgotshift_hook::ScreenRect;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_BOOL, VT_UNKNOWN, VariantClear};
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromWindow, CUIAutomation8, IAccessible, IUIAutomation, IUIAutomation2, IUIAutomationElement,
    IUIAutomationTextPattern2, TextUnit_Character, UIA_IsPasswordPropertyId, UIA_TextPattern2Id,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, GUITHREADINFO, GetGUIThreadInfo, GetWindowRect, OBJID_CARET,
};
use windows::core::{BOOL, Interface};

use super::focus::Focus;
use super::hwnd;
use crate::timing::{PROBE_TIMEOUT_MS, UIA_TIMEOUT_MS};

/// UI Automation 回報的每個矩形由四個數字組成：左、上、寬、高。
const UIA_RECT_FIELDS: usize = 4;

/// 游標位置是用哪一種方式查到的。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaretSource {
    /// 系統回報的游標位置。
    System,
    /// 協助工具介面回報的游標（瀏覽器多半走這一種）。
    Accessible,
    /// UI Automation 的游標範圍。
    TextRange,
    /// 拿不到游標，改用輸入欄位的外框。
    FieldOutline,
}

/// 一次查詢的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Probe {
    /// 是不是密碼欄。`None` 表示查不出來：呼叫端不能把它當成「不是」。
    pub password: Option<bool>,
    /// 游標（或輸入欄位）在螢幕上的位置，實體像素。都拿不到，或不確定不是密碼欄，就是 `None`。
    pub caret: Option<(ScreenRect, CaretSource)>,
}

/// 專用查詢執行緒的代理。只能在建立它的執行緒上使用。
pub struct Prober {
    requests: Sender<(u64, Focus)>,
    replies: Receiver<(u64, Probe)>,
    next_id: Cell<u64>,
    /// 已經送出、還沒收到答覆的查詢。
    pending: Cell<Option<u64>>,
    /// 查詢執行緒建不起 UI Automation。這時標準文字方塊以外的欄位都查不出是不是密碼欄。
    automation_failed: Arc<AtomicBool>,
}

impl Prober {
    /// 啟動查詢執行緒。執行緒開不起來時回傳 `None`。
    ///
    /// `notify` 會在每一次查詢有答覆時，在查詢執行緒上被呼叫。它必須立刻返回，例如只放一個訊息進佇列；
    /// 用 [`Prober::request`] 送出的查詢要靠它得知可以 [`Prober::take`] 了。
    pub fn spawn(notify: impl Fn() + Send + 'static) -> Option<Prober> {
        let (requests, request_rx) = mpsc::channel::<(u64, Focus)>();
        let (reply_tx, replies) = mpsc::channel();
        let automation_failed = Arc::new(AtomicBool::new(false));
        let failed = Arc::clone(&automation_failed);
        std::thread::Builder::new()
            .name("forgotshift-probe".to_owned())
            .spawn(move || run(&request_rx, &reply_tx, &notify, &failed))
            .ok()?;
        Some(Prober { requests, replies, next_id: Cell::new(1), pending: Cell::new(None), automation_failed })
    }

    /// 查詢執行緒建不起 UI Automation（整次執行都不會再試）。第一次查詢有答覆之後才準。
    pub fn automation_unavailable(&self) -> bool {
        self.automation_failed.load(Ordering::Relaxed)
    }

    fn send(&self, focus: Focus) -> Option<u64> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.requests.send((id, focus)).ok()?;
        self.pending.set(Some(id));
        Some(id)
    }

    /// 查詢 `focus` 的游標位置和是不是密碼欄，最多等 [`PROBE_TIMEOUT_MS`]。逾時回傳 `None`。
    ///
    /// 上一次查詢還沒回來時先等它（答覆丟掉不用），剩下的時間再查這一次。
    pub fn probe(&self, focus: Focus) -> Option<Probe> {
        let deadline = Instant::now() + Duration::from_millis(PROBE_TIMEOUT_MS);
        let mut wanted = None;
        loop {
            if wanted.is_none() && self.pending.get().is_none() {
                wanted = Some(self.send(focus)?);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.replies.recv_timeout(remaining) {
                Ok((id, probe)) => {
                    if self.pending.get() == Some(id) {
                        self.pending.set(None);
                    }
                    if wanted == Some(id) {
                        return Some(probe);
                    }
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// 送出一次查詢，不等答覆。上一次查詢還沒回來時不送，回傳 `false`。
    pub fn request(&self, focus: Focus) -> bool {
        self.pending.get().is_none() && self.send(focus).is_some()
    }

    /// 取回 [`Prober::request`] 的答覆。還沒有就回傳 `None`。
    pub fn take(&self) -> Option<Probe> {
        while let Ok((id, probe)) = self.replies.try_recv() {
            if self.pending.get() == Some(id) {
                self.pending.set(None);
                return Some(probe);
            }
        }
        None
    }
}

fn run(
    requests: &Receiver<(u64, Focus)>,
    replies: &Sender<(u64, Probe)>,
    notify: &dyn Fn(),
    automation_failed: &AtomicBool,
) {
    // SAFETY：這條執行緒自己初始化 COM，結束前對應地釋放。
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let automation = if initialized { create_automation() } else { None };
    if automation.is_none() {
        automation_failed.store(true, Ordering::Relaxed);
    }
    while let Ok((id, focus)) = requests.recv() {
        let probe = probe_now(&focus, automation.as_ref());
        if replies.send((id, probe)).is_err() {
            break;
        }
        notify();
    }
    drop(automation);
    if initialized {
        // SAFETY：對應上面成功的 CoInitializeEx，而且所有 COM 物件都已經釋放。
        unsafe { CoUninitialize() };
    }
}

fn create_automation() -> Option<IUIAutomation> {
    // SAFETY：COM 已經在這條執行緒初始化。
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }.ok()?;
    if let Ok(settings) = automation.cast::<IUIAutomation2>() {
        // 設定失敗時沿用系統預設的時限；呼叫端另有自己的時限，所以不當成錯誤。
        // SAFETY：只傳遞數值。
        unsafe {
            let _ = settings.SetConnectionTimeout(UIA_TIMEOUT_MS);
            let _ = settings.SetTransactionTimeout(UIA_TIMEOUT_MS);
        }
    }
    Some(automation)
}

/// 診斷用：查目前有鍵盤焦點的元件有沒有提供「是不是密碼欄」這個屬性。
///
/// 對方沒有提供時，[`probe_now`] 把它當成查不出來、不顯示提示。這個工具用同一種讀法，
/// 把「有沒有提供」單獨顯示出來，用來量各個程式的實際情形。
///
/// 它在建立它的執行緒上初始化 COM、建立自己的 UI Automation 物件，每次查詢都直接等對方回應
/// （時限是 [`UIA_TIMEOUT_MS`]）。只給診斷工具用，背景流程不要用。
pub struct PasswordPropertyCheck {
    automation: Option<IUIAutomation>,
    initialized: bool,
}

impl PasswordPropertyCheck {
    pub fn new() -> PasswordPropertyCheck {
        // SAFETY：這條執行緒自己初始化 COM，丟棄時對應地釋放。
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let automation = if initialized { create_automation() } else { None };
        PasswordPropertyCheck { automation, initialized }
    }

    /// `Some(true)` 有提供，`Some(false)` 沒有提供，`None` 查不出來
    /// （介面建不起來、取不到焦點元件，或對方沒有回應）。
    pub fn supported(&self) -> Option<bool> {
        let automation = self.automation.as_ref()?;
        // SAFETY：COM 物件在建立它的執行緒上使用。
        let element = unsafe { automation.GetFocusedElement() }.ok()?;
        let (kind, _) = read_password_property(&element)?;
        support_from(kind)
    }
}

impl Default for PasswordPropertyCheck {
    fn default() -> PasswordPropertyCheck {
        PasswordPropertyCheck::new()
    }
}

impl Drop for PasswordPropertyCheck {
    fn drop(&mut self) {
        self.automation = None;
        if self.initialized {
            // SAFETY：對應 `new` 裡成功的 CoInitializeEx，而且 COM 物件已經釋放。
            unsafe { CoUninitialize() };
        }
    }
}

/// 把 `GetCurrentPropertyValueEx` 回報的資料型別換成結論：有沒有提供這個屬性。
///
/// 有提供時是布林值。沒有提供時是一個物件（`IUIAutomation::ReservedNotSupportedValue`）。其他型別看不懂。
fn support_from(kind: VARENUM) -> Option<bool> {
    if kind == VT_BOOL {
        Some(true)
    } else if kind == VT_UNKNOWN {
        Some(false)
    } else {
        None
    }
}

/// 把讀到的資料型別與數值換成「是不是密碼欄」的答覆。對方沒有提供這個屬性時不算有答覆。
///
/// 沒有提供時系統原本會代填預設值「不是」。那不是對方說的：自己畫輸入欄位、又沒有提供這個屬性的程式，
/// 密碼欄會因此被當成一般欄位。要確定不是密碼欄才顯示提示，所以當成沒問到。
/// 2026-12-30 用診斷工具量過，LINE、Excel 編輯中的儲存格、Chrome、Edge、記事本的輸入欄位都有提供。
fn password_answer(kind: VARENUM, flag: bool) -> Option<bool> {
    (support_from(kind) == Some(true)).then_some(flag)
}

/// 向元件讀「是不是密碼欄」，不接受系統代填的預設值。回傳資料型別與數值；
/// 數值只有在型別是布林值時才有意義。對方沒有回應時回傳 `None`。
fn read_password_property(element: &IUIAutomationElement) -> Option<(VARENUM, bool)> {
    // 第二個參數是「不要用預設值代替」：沒有提供時會拿到代表「不支援」的物件，而不是布林值。
    // SAFETY：COM 物件在建立它的執行緒上使用。
    let mut value = unsafe { element.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true) }.ok()?;
    // SAFETY：型別欄位在 VARIANT 的任何型別下都有效。
    let kind = unsafe { value.Anonymous.Anonymous.vt };
    // SAFETY：型別是布林值時，這個欄位就是它的內容。
    let flag = kind == VT_BOOL && unsafe { value.Anonymous.Anonymous.Anonymous.boolVal }.as_bool();
    // 清掉才會釋放裡面的物件；失敗時沒有別的事可以做。
    // SAFETY：`value` 是系統填好的 VARIANT，之後不再使用。
    let _ = unsafe { VariantClear(&mut value) };
    Some((kind, flag))
}

/// 協助工具介面對「是不是密碼欄」的答覆，換成這次查詢的結論。
///
/// `answer` 是 `None` 表示沒問到：介面建不起來、取不到焦點元件，或讀不到這個屬性。
/// 標準文字方塊的密碼樣式已經另外看過，沒問到也確定不是；其他輸入欄位只有這一個來源。
fn password_verdict(standard_edit: bool, answer: Option<bool>) -> Option<bool> {
    answer.or(standard_edit.then_some(false))
}

fn probe_now(focus: &Focus, automation: Option<&IUIAutomation>) -> Probe {
    if focus.has_password_style() {
        return Probe { password: Some(true), caret: None };
    }
    let mut caret = system_caret(focus)
        .map(|rect| (rect, CaretSource::System))
        .or_else(|| accessible_caret(focus).map(|rect| (rect, CaretSource::Accessible)));

    // 標準文字方塊的密碼樣式上面已經看過，不用再問 UI Automation。
    let standard_edit = focus.is_standard_edit();
    let needs_automation = !standard_edit || caret.is_none();
    if !needs_automation {
        return Probe { password: Some(false), caret };
    }
    // SAFETY：COM 物件在建立它的執行緒上使用。
    let element = automation.and_then(|automation| unsafe { automation.GetFocusedElement() }.ok());
    let answer = element.as_ref().and_then(read_password_property).and_then(|(kind, flag)| password_answer(kind, flag));
    let password = password_verdict(standard_edit, answer);
    if password != Some(false) {
        // 是密碼欄，或查不出來：不交出位置，呼叫端就算漏看了 `password` 也畫不出提示。
        return Probe { password, caret: None };
    }
    if caret.is_none()
        && let Some(element) = &element
    {
        caret = text_range_caret(element)
            .map(|rect| (rect, CaretSource::TextRange))
            .or_else(|| element_outline(element).map(|rect| (rect, CaretSource::FieldOutline)));
    }
    if caret.is_none() {
        caret = window_outline(focus).map(|rect| (rect, CaretSource::FieldOutline));
    }
    Probe { password, caret }
}

fn non_empty(left: i32, top: i32, right: i32, bottom: i32) -> Option<ScreenRect> {
    // 游標的寬度可以是 0（一條線），高度必須大於 0 才有意義。
    (right >= left && bottom > top).then_some(ScreenRect { left, top, right, bottom })
}

/// 第一種：系統記錄的游標。標準文字方塊和多數傳統程式都有。
fn system_caret(focus: &Focus) -> Option<ScreenRect> {
    // 結構的大小遠小於 u32 的上限。
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY：`info` 是有效的可寫入位置，cbSize 已經填好。
    unsafe { GetGUIThreadInfo(focus.thread, &mut info) }.ok()?;
    if info.hwndCaret.is_invalid() {
        return None;
    }
    let mut top_left = POINT { x: info.rcCaret.left, y: info.rcCaret.top };
    let mut bottom_right = POINT { x: info.rcCaret.right, y: info.rcCaret.bottom };
    // SAFETY：兩個點都是有效的可寫入位置。
    let converted = unsafe {
        ClientToScreen(info.hwndCaret, &mut top_left).as_bool()
            && ClientToScreen(info.hwndCaret, &mut bottom_right).as_bool()
    };
    if !converted {
        return None;
    }
    non_empty(top_left.x, top_left.y, bottom_right.x, bottom_right.y)
}

/// 第二種：向輸入欄位要它的「游標」協助工具物件。
fn accessible_caret(focus: &Focus) -> Option<ScreenRect> {
    let mut raw = std::ptr::null_mut();
    // 物件代碼是負數，這個函式的參數型別是無號數，依 Windows 的慣例直接轉型。
    let object_id = OBJID_CARET.0 as u32;
    // SAFETY：`raw` 是有效的可寫入位置；成功時裡面是一個已經增加引用計數的 IAccessible。
    unsafe { AccessibleObjectFromWindow(hwnd(focus.control), object_id, &IAccessible::IID, &mut raw) }.ok()?;
    if raw.is_null() {
        return None;
    }
    // SAFETY：上一步成功而且指標不是空值；from_raw 接手那一個引用計數。
    let accessible = unsafe { IAccessible::from_raw(raw) };
    let (mut left, mut top, mut width, mut height) = (0, 0, 0, 0);
    // 子項目代碼 0 代表物件本身，數值很小。
    let itself = VARIANT::from(CHILDID_SELF as i32);
    // SAFETY：四個輸出位置都有效。
    unsafe { accessible.accLocation(&mut left, &mut top, &mut width, &mut height, &itself) }.ok()?;
    // 沒有游標的程式有時會回傳全 0。
    if width == 0 && height == 0 {
        return None;
    }
    non_empty(left, top, left.checked_add(width)?, top.checked_add(height)?)
}

/// 第三種：UI Automation 的游標範圍。
fn text_range_caret(element: &IUIAutomationElement) -> Option<ScreenRect> {
    // SAFETY：COM 物件在建立它的執行緒上使用；`active` 是有效的可寫入位置。
    let range = unsafe {
        let pattern: IUIAutomationTextPattern2 = element.GetCurrentPatternAs(UIA_TextPattern2Id).ok()?;
        let mut active = BOOL::default();
        pattern.GetCaretRange(&mut active).ok()?
    };
    // SAFETY：同上。
    if let Some(rect) = unsafe { range.GetBoundingRectangles() }.ok().and_then(first_rectangle) {
        return Some(rect);
    }
    // 游標範圍沒有寬度時，很多程式回傳空的清單。改量游標後面那一個字，取它的左邊界。
    // SAFETY：同上。
    unsafe { range.ExpandToEnclosingUnit(TextUnit_Character) }.ok()?;
    // SAFETY：同上。
    let character = unsafe { range.GetBoundingRectangles() }.ok().and_then(first_rectangle)?;
    Some(ScreenRect { right: character.left, ..character })
}

/// 讀出 UI Automation 矩形清單裡的第一個矩形，並釋放清單。
fn first_rectangle(array: *mut SAFEARRAY) -> Option<ScreenRect> {
    if array.is_null() {
        return None;
    }
    let rect = read_first_rectangle(array);
    // SAFETY：`array` 是 UI Automation 交給我們負責釋放的陣列，之後不再使用。
    let _ = unsafe { SafeArrayDestroy(array) };
    rect
}

fn read_first_rectangle(array: *mut SAFEARRAY) -> Option<ScreenRect> {
    // SAFETY：`array` 不是空值，是 UI Automation 傳回的一維陣列。
    let (lower, upper) = unsafe { (SafeArrayGetLBound(array, 1).ok()?, SafeArrayGetUBound(array, 1).ok()?) };
    let count = usize::try_from(i64::from(upper) - i64::from(lower) + 1).ok()?;
    // SAFETY：`array` 的元素大小由陣列自己記錄，只讀不改。
    let element_size = unsafe { (*array).cbElements } as usize;
    if count < UIA_RECT_FIELDS || element_size != size_of::<f64>() {
        return None;
    }
    let mut data = std::ptr::null_mut();
    // SAFETY：`data` 是有效的可寫入位置；成功後陣列被鎖住，直到下面解鎖。
    unsafe { SafeArrayAccessData(array, &mut data) }.ok()?;
    let mut fields = [0f64; UIA_RECT_FIELDS];
    if !data.is_null() {
        // SAFETY：上面確認過陣列至少有四個 f64，資料在鎖住期間有效。
        fields.copy_from_slice(unsafe { std::slice::from_raw_parts(data.cast::<f64>(), UIA_RECT_FIELDS) });
    }
    // SAFETY：對應上面成功的 SafeArrayAccessData。
    let _ = unsafe { SafeArrayUnaccessData(array) };
    if data.is_null() || fields.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let [left, top, width, height] = fields;
    // 螢幕座標遠小於 i32 的範圍；超出範圍的數值會被截到邊界，下面的檢查會擋掉。
    non_empty(left as i32, top as i32, (left + width) as i32, (top + height) as i32)
}

fn from_rect(rect: RECT) -> Option<ScreenRect> {
    non_empty(rect.left, rect.top, rect.right, rect.bottom).filter(|rect| rect.right > rect.left)
}

/// 第四種之一：UI Automation 回報的輸入欄位外框。
fn element_outline(element: &IUIAutomationElement) -> Option<ScreenRect> {
    // SAFETY：COM 物件在建立它的執行緒上使用。
    from_rect(unsafe { element.CurrentBoundingRectangle() }.ok()?)
}

/// 第四種之二：有焦點的子視窗的外框。
fn window_outline(focus: &Focus) -> Option<ScreenRect> {
    let mut rect = RECT::default();
    // SAFETY：`rect` 是有效的可寫入位置。
    unsafe { GetWindowRect(hwnd(focus.control), &mut rect) }.ok()?;
    from_rect(rect)
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Variant::{VT_BOOL, VT_EMPTY, VT_UNKNOWN};

    use super::{password_answer, password_verdict, support_from};

    #[test]
    fn an_answer_counts_only_when_the_field_really_provides_the_property() {
        assert_eq!(password_answer(VT_BOOL, true), Some(true));
        assert_eq!(password_answer(VT_BOOL, false), Some(false));
        // 對方沒有提供這個屬性：系統原本會代填「不是」，那不是它說的，不能採信。
        assert_eq!(password_answer(VT_UNKNOWN, false), None);
        assert_eq!(password_answer(VT_EMPTY, false), None);
    }

    #[test]
    fn a_field_that_does_not_say_whether_it_is_a_password_field_is_not_assumed_to_be_safe() {
        // 自己畫輸入欄位、又沒有提供這個屬性的程式：查不出來，不顯示提示。
        assert_eq!(password_verdict(false, password_answer(VT_UNKNOWN, false)), None);
        // 標準文字方塊的密碼樣式已經另外看過，不受影響。
        assert_eq!(password_verdict(true, password_answer(VT_UNKNOWN, false)), Some(false));
    }

    #[test]
    fn the_kind_of_value_tells_whether_the_property_is_provided() {
        // 有提供時拿到的是布林值；沒有提供時拿到的是代表「不支援」的物件，不是預設的「不是」。
        assert_eq!(support_from(VT_BOOL), Some(true));
        assert_eq!(support_from(VT_UNKNOWN), Some(false));
        // 其他型別看不懂，不能猜。
        assert_eq!(support_from(VT_EMPTY), None);
    }

    #[test]
    fn a_field_we_could_not_ask_about_is_not_assumed_to_be_safe() {
        // 瀏覽器這類自己畫的輸入欄位只有協助工具介面知道是不是密碼欄。沒問到就是不知道。
        assert_eq!(password_verdict(false, None), None);
    }

    #[test]
    fn an_answer_is_taken_as_it_is() {
        assert_eq!(password_verdict(false, Some(true)), Some(true));
        assert_eq!(password_verdict(false, Some(false)), Some(false));
        assert_eq!(password_verdict(true, Some(true)), Some(true));
    }

    #[test]
    fn a_standard_edit_box_without_the_password_style_is_known_not_to_be_one() {
        // 標準文字方塊的密碼樣式在問協助工具介面之前就看過了。
        assert_eq!(password_verdict(true, None), Some(false));
    }
}
