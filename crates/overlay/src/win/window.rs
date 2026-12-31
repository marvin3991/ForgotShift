//! 提示框的視窗：分層、最上層、不取得焦點、不出現在工作列和 Alt+Tab。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use forgotshift_hook::ScreenRect;
use forgotshift_state::OverlayTarget;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetSystemMetrics, GetWindowLongPtrW, HTCLIENT,
    IDC_ARROW, IDC_HAND, KillTimer, LoadCursorW, MA_NOACTIVATE, RegisterClassExW, SM_REMOTESESSION,
    SPI_GETCLIENTAREAANIMATION, SW_HIDE, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetCursor, SetTimer,
    SetWindowLongPtrW, ShowWindow, SystemParametersInfoW, ULW_ALPHA, UpdateLayeredWindow, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

use super::paint::{Painter, Scene};
use super::surface::Surface;
use crate::Content;
use crate::design::{
    ANCHOR_GAP, FADE_FRAME_INTERVAL_MS, FRAME_INTERVAL_MS, GLOW_MARGIN, Leave, Tick, Visibility, opacity_byte, place,
};

const CLASS_NAME: PCWSTR = w!("ForgotShiftOverlay");
/// 動畫計時器的識別碼。視窗只有這一個計時器，任何非 0 的數值都可以。
const FRAME_TIMER: usize = 1;
/// 100% 縮放時的螢幕解析度（Windows 的定義）。
const BASE_DPI: f32 = 96.0;

type ClickHandler = Rc<dyn Fn(OverlayTarget)>;
type MoveHandler = Rc<dyn Fn(Option<ScreenRect>)>;

struct State {
    painter: Option<Painter>,
    scene: Option<Scene>,
    surface: Option<Surface>,
    /// 視窗左上角在螢幕上的位置。
    origin: POINT,
    /// 這一次是從什麼時候開始顯示的。內容更新時不重設，動畫才不會跳回起點。
    shown_at: Option<Instant>,
    animated: bool,
    /// 在不在螢幕上、是不是正在淡入或淡出。
    visibility: Visibility,
    /// 淡入淡出計時的起點：提示框建立的時間。
    created: Instant,
    /// 滑鼠按下時所在的區域。放開時還在同一個區域才算點擊。
    pressed: Option<OverlayTarget>,
}

impl State {
    /// 從提示框建立到現在的毫秒數。淡入淡出的時間都用它算。
    fn now_ms(&self) -> u64 {
        // 程式執行期間的毫秒數不會超過 u64。
        self.created.elapsed().as_millis() as u64
    }
}

struct Inner {
    state: RefCell<State>,
    on_click: ClickHandler,
    on_move: MoveHandler,
    /// 現在要不要播放動畫。每次顯示與隱藏時都重新問一次。
    animations: fn() -> bool,
}

/// 提示框。只能在建立它的執行緒上使用，而且那條執行緒要有訊息迴圈。
pub struct Overlay {
    window: HWND,
    // 視窗的使用者資料存了指向它的指標，所以要放在固定的位置，並且比視窗晚釋放。
    inner: Box<Inner>,
}

impl Overlay {
    /// 建立提示框（還不顯示）。
    ///
    /// - `on_click`：使用者點了提示框上的某個區域。
    /// - `on_move`：提示框本體在螢幕上的位置變了；`None` 表示已經隱藏。
    ///
    /// 失敗時回傳 Windows 的錯誤代碼。
    pub fn create(
        on_click: impl Fn(OverlayTarget) + 'static,
        on_move: impl Fn(Option<ScreenRect>) + 'static,
    ) -> Result<Overlay, i32> {
        Overlay::create_with(on_click, on_move, animations_enabled)
    }

    /// 和 [`Overlay::create`] 相同，但由呼叫端決定怎麼判斷「現在要不要播放動畫」。
    fn create_with(
        on_click: impl Fn(OverlayTarget) + 'static,
        on_move: impl Fn(Option<ScreenRect>) + 'static,
        animations: fn() -> bool,
    ) -> Result<Overlay, i32> {
        let inner = Box::new(Inner {
            state: RefCell::new(State {
                painter: None,
                scene: None,
                surface: None,
                origin: POINT::default(),
                shown_at: None,
                animated: false,
                visibility: Visibility::default(),
                created: Instant::now(),
                pressed: None,
            }),
            on_click: Rc::new(on_click),
            on_move: Rc::new(on_move),
            animations,
        });
        // SAFETY：傳入空指標取得本程式自己的模組代碼。
        let module = unsafe { GetModuleHandleW(None) }.map_err(|error| forgotshift_hook::win32_code(error.code().0))?;
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            // 結構的大小遠小於 u32 的上限。
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // 同一個類別註冊第二次會失敗，但類別仍然可用，所以不檢查結果；真的不能用時下面建立視窗會失敗。
        // SAFETY：`class` 的欄位都有效，類別名稱是以 0 結尾的字串常數。
        unsafe { RegisterClassExW(&class) };
        // SAFETY：類別已經註冊；沒有父視窗、選單和額外參數。
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS_NAME,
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
        .map_err(|error| forgotshift_hook::win32_code(error.code().0))?;
        let pointer: *const Inner = &*inner;
        // SAFETY：`window` 是剛建立的視窗。`inner` 在 Overlay 存在期間位置固定，
        // Overlay 被丟棄時會先清掉這個指標再銷毀視窗。
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, pointer as isize) };
        Ok(Overlay { window, inner })
    }

    /// 顯示或更新提示框。`anchor` 是輸入行（游標）在螢幕上的位置。
    ///
    /// 回傳有沒有畫出來。畫不出來時呼叫端要停止偵測。
    pub fn show(&mut self, content: &Content, anchor: ScreenRect) -> bool {
        let Ok(mut state) = self.inner.state.try_borrow_mut() else { return false };
        let (scale, work) = monitor_at(anchor);
        if state.painter.is_none() {
            state.painter = Painter::new().ok();
        }
        let Some(painter) = state.painter.as_ref() else { return false };
        let Ok(scene) = Scene::compose(painter, content, scale) else { return false };

        let reusable = state
            .surface
            .as_ref()
            .is_some_and(|surface| surface.width() == scene.width && surface.height() == scene.height);
        if !reusable {
            state.surface = Surface::new(scene.width, scene.height);
        }
        if state.surface.is_none() {
            return false;
        }

        // 讓本體（不含微光）和輸入行的左邊對齊，並留出間距。
        let margin = (GLOW_MARGIN * scale).ceil() as i32;
        let aligned = ScreenRect { left: anchor.left - margin, right: anchor.right - margin, ..anchor };
        let gap = (ANCHOR_GAP * scale).round() as i32 - margin;
        // 提示框的尺寸遠小於 i32 的上限。
        let (x, y) = place(aligned, scene.width as i32, scene.height as i32, work, gap);
        state.origin = POINT { x, y };
        let body = ScreenRect {
            left: x + scene.body.left as i32,
            top: y + scene.body.top as i32,
            right: x + scene.body.right as i32,
            bottom: y + scene.body.bottom as i32,
        };
        state.scene = Some(scene);
        let animated = (self.inner.animations)();
        state.animated = animated;
        let now = state.now_ms();
        // 原本不在螢幕上的從透明淡入；淡出途中的從當下的不透明度接著淡入；其餘只是更新內容。
        let first_show = state.visibility.show(now, animated);
        if first_show {
            state.shown_at = Some(Instant::now());
        }
        if !present(self.window, &mut state) {
            // 畫不出來：當作沒顯示，把狀態收乾淨。
            drop(state);
            self.hide_now();
            return false;
        }
        let fading = state.visibility.fading();
        drop(state);

        if first_show {
            // SAFETY：`self.window` 是這個物件擁有的視窗。
            unsafe {
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
        if animated {
            let interval = if fading { FADE_FRAME_INTERVAL_MS } else { FRAME_INTERVAL_MS };
            if !start_timer(self.window, interval)
                && fading
                && let Ok(mut state) = self.inner.state.try_borrow_mut()
            {
                // 沒有計時器就沒有下一個畫面：不淡入，直接完整顯示，免得停在透明。
                state.visibility.skip_fade();
                let _ = present(self.window, &mut state);
            }
        } else {
            stop_timer(self.window);
        }
        (self.inner.on_move)(Some(body));
        true
    }

    /// 隱藏提示框。
    ///
    /// 要播放動畫時先淡出，淡完才從畫面上拿掉並停止繪製（平常不佔用繪圖資源）。
    /// 不論哪一種，從這一刻起就當成已經隱藏：按鈕不能按，也會回報「已經隱藏」。
    pub fn hide(&mut self) {
        let (was_interactive, leave) = match self.inner.state.try_borrow_mut() {
            Ok(mut state) => {
                state.pressed = None;
                let was_interactive = state.visibility.interactive();
                let now = state.now_ms();
                let leave = state.visibility.hide(now, (self.inner.animations)());
                if leave == Leave::Gone {
                    leave_screen(self.window, &mut state);
                }
                (was_interactive, leave)
            }
            Err(_) => {
                take_off_screen(self.window);
                (true, Leave::Gone)
            }
        };
        if leave == Leave::FadingOut
            && !start_timer(self.window, FADE_FRAME_INTERVAL_MS)
            && let Ok(mut state) = self.inner.state.try_borrow_mut()
        {
            // 沒有計時器就淡不完：直接拿掉，免得半透明的提示框留在畫面上。
            leave_screen(self.window, &mut state);
        }
        if was_interactive {
            (self.inner.on_move)(None);
        }
    }

    /// 不淡出，直接隱藏。
    fn hide_now(&mut self) {
        let was_interactive = match self.inner.state.try_borrow_mut() {
            Ok(mut state) => {
                let was_interactive = state.visibility.interactive();
                leave_screen(self.window, &mut state);
                was_interactive
            }
            Err(_) => {
                take_off_screen(self.window);
                true
            }
        };
        if was_interactive {
            (self.inner.on_move)(None);
        }
    }

    /// 提示框是不是顯示中。淡出途中的不算：使用者已經不能操作它了。
    pub fn is_visible(&self) -> bool {
        self.inner.state.try_borrow().is_ok_and(|state| state.visibility.interactive())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY：先清掉視窗裡指向 `inner` 的指標，之後收到的訊息就不會再用到它；再銷毀視窗。
        unsafe {
            let _ = KillTimer(Some(self.window), FRAME_TIMER);
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.window);
        }
    }
}

/// 游標所在螢幕的縮放比例和工作區。查不到時用 100% 和一個極大的範圍（等於不限制）。
fn monitor_at(anchor: ScreenRect) -> (f32, ScreenRect) {
    let point = POINT { x: anchor.left, y: anchor.top };
    // SAFETY：任何座標都可以查；指定了找不到時回傳最近的螢幕。
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY：`info` 是有效的可寫入位置，cbSize 已經填好。
    let work = if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        ScreenRect {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        }
    } else {
        ScreenRect { left: i32::MIN / 2, top: i32::MIN / 2, right: i32::MAX / 2, bottom: i32::MAX / 2 }
    };
    let (mut dpi_x, mut dpi_y) = (0, 0);
    // SAFETY：兩個輸出位置都有效。
    let scale = match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } {
        // 解析度是幾百的整數，轉成 f32 不會失真。
        Ok(()) if dpi_x > 0 => dpi_x as f32 / BASE_DPI,
        _ => 1.0,
    };
    (scale, work)
}

/// 設定畫面計時器的間隔；已經在跑的會改用新的間隔。回傳有沒有設成功。
fn start_timer(window: HWND, interval_ms: u32) -> bool {
    // SAFETY：`window` 是提示框自己的視窗。同一個編號的計時器會被新的設定取代。
    unsafe { SetTimer(Some(window), FRAME_TIMER, interval_ms, None) != 0 }
}

fn stop_timer(window: HWND) {
    // SAFETY：`window` 是提示框自己的視窗。計時器不存在時 KillTimer 只會回報失敗。
    unsafe {
        let _ = KillTimer(Some(window), FRAME_TIMER);
    }
}

/// 停止繪製，並把視窗從畫面上拿掉。
fn take_off_screen(window: HWND) {
    stop_timer(window);
    // SAFETY：`window` 是提示框自己的視窗。
    unsafe {
        let _ = ShowWindow(window, SW_HIDE);
    }
}

/// 把視窗從畫面上拿掉，並把狀態收乾淨。
fn leave_screen(window: HWND, state: &mut State) {
    state.scene = None;
    state.pressed = None;
    state.shown_at = None;
    state.visibility = Visibility::default();
    take_off_screen(window);
}

/// 要不要播放動畫（Windows 的「動畫效果」關閉時，或在遠端桌面中，改成靜止的漸層，也不淡入淡出）。
fn animations_enabled() -> bool {
    // SAFETY：GetSystemMetrics 接受任何索引。
    if unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
        return false;
    }
    let mut enabled = BOOL(1);
    // SAFETY：這個查詢把結果寫進一個 BOOL，`enabled` 是有效的可寫入位置。
    let queried = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::from_mut(&mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    // 查不到時當作開啟：這是 Windows 的預設值。
    queried.is_err() || enabled.as_bool()
}

/// 畫一個畫面並交給視窗顯示。回傳是否成功。
fn present(window: HWND, state: &mut State) -> bool {
    let opacity = state.visibility.opacity(state.now_ms());
    let (Some(painter), Some(scene), Some(surface)) = (&state.painter, &state.scene, &state.surface) else {
        return false;
    };
    let elapsed = match (state.animated, state.shown_at) {
        // 經過的毫秒數在程式執行期間不會超過 u64。
        (true, Some(shown_at)) => Some(shown_at.elapsed().as_millis() as u64),
        _ => None,
    };
    if painter.draw(scene, surface, elapsed).is_err() {
        // 繪圖資源失效（例如顯示設定變了）：丟掉，下次顯示時重建。
        state.painter = None;
        return false;
    }
    // 提示框的尺寸遠小於 i32 的上限。
    let size = SIZE { cx: surface.width() as i32, cy: surface.height() as i32 };
    let source = POINT::default();
    // 每個像素各自的不透明度：圓角和微光靠這個。整個視窗再乘上淡入淡出的不透明度。
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: opacity_byte(opacity),
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // SAFETY：所有指標都指向這個函式裡仍然有效的值；`surface` 的裝置內容在呼叫期間有效。
    unsafe {
        UpdateLayeredWindow(
            window,
            None,
            Some(&state.origin),
            Some(&size),
            Some(surface.dc()),
            Some(&source),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
    .is_ok()
}

/// 滑鼠訊息的座標：低 16 位元是 x，接著 16 位元是 y，都是有號數。
fn point_of(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16;
    (f32::from(x), f32::from(y))
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY：GetWindowLongPtrW 接受任何視窗代碼。
    let pointer = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const Inner;
    // SAFETY：指標不是空值時指向 Overlay 擁有的 Inner；Overlay 被丟棄前會先把它清成空值，
    // 而且視窗訊息只會在建立視窗的那條執行緒上處理。
    let Some(inner) = (unsafe { pointer.as_ref() }) else {
        // SAFETY：把訊息原封不動交給系統的預設處理。
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        // 點提示框不能把焦點從使用者正在打字的程式搶走。
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER if wparam.0 == FRAME_TIMER => {
            if let Ok(mut state) = inner.state.try_borrow_mut()
                && state.visibility.on_screen()
            {
                let now = state.now_ms();
                match state.visibility.tick(now) {
                    Tick::Draw => {
                        let _ = present(window, &mut state);
                    }
                    Tick::FadedIn => {
                        let _ = present(window, &mut state);
                        // 淡入完了：回到平常的節奏。
                        let _ = start_timer(window, FRAME_INTERVAL_MS);
                    }
                    Tick::FadedOut => leave_screen(window, &mut state),
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Ok(mut state) = inner.state.try_borrow_mut() {
                let (x, y) = point_of(lparam);
                // 淡出途中視窗還在，但已經當成隱藏：按了沒有作用。
                let interactive = state.visibility.interactive();
                state.pressed = state.scene.as_ref().filter(|_| interactive).and_then(|scene| scene.hit(x, y));
                if state.pressed.is_some() {
                    // 按下後拖到視窗外才放開，也要收到放開的訊息。
                    // SAFETY：`window` 是正在處理訊息的視窗。
                    unsafe { SetCapture(window) };
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let clicked = inner.state.try_borrow_mut().ok().and_then(|mut state| {
                let (x, y) = point_of(lparam);
                let released = state.scene.as_ref().and_then(|scene| scene.hit(x, y));
                let pressed = state.pressed.take();
                pressed.filter(|&target| released == Some(target))
            });
            // SAFETY：沒有擷取滑鼠時只會回報失敗。
            let _ = unsafe { ReleaseCapture() };
            if let Some(target) = clicked {
                // 回呼可能會回頭更新或隱藏提示框，所以要在放開借用之後才呼叫。
                (inner.on_click)(target);
            }
            LRESULT(0)
        }
        // 低 16 位元是滑鼠所在的區域代碼。
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            let over_target = inner.state.try_borrow().is_ok_and(|state| {
                let mut point = POINT::default();
                // SAFETY：`point` 是有效的可寫入位置。
                let located = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) }.is_ok();
                located
                    && state.visibility.interactive()
                    && state.scene.as_ref().is_some_and(|scene| {
                        // 螢幕座標遠小於 f32 能精確表示的範圍。
                        scene.hit((point.x - state.origin.x) as f32, (point.y - state.origin.y) as f32).is_some()
                    })
            });
            let shape = if over_target { IDC_HAND } else { IDC_ARROW };
            // SAFETY：載入系統內建的游標，不需要模組代碼。
            if let Ok(cursor) = unsafe { LoadCursorW(None, shape) } {
                // SAFETY：`cursor` 是剛載入的有效游標。
                unsafe { SetCursor(Some(cursor)) };
            }
            LRESULT(1)
        }
        // SAFETY：把訊息原封不動交給系統的預設處理。
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, SendMessageW, TranslateMessage,
    };

    use super::*;
    use crate::design::{FADE_IN_MS, FADE_OUT_MS};

    /// 淡入或淡出該結束之後再多等的時間：計時器不保證準時，測試的電腦也可能很忙。
    const SETTLE_MS: u64 = 400;
    /// 輸入行在螢幕上的位置。測試時提示框會在這附近短暫出現。
    const ANCHOR: ScreenRect = ScreenRect { left: 60, top: 300, right: 61, bottom: 320 };

    struct Rig {
        overlay: Overlay,
        clicks: Rc<RefCell<Vec<OverlayTarget>>>,
        moves: Rc<RefCell<Vec<Option<ScreenRect>>>>,
    }

    fn rig(animations: fn() -> bool) -> Rig {
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let moves = Rc::new(RefCell::new(Vec::new()));
        let (click_log, move_log) = (Rc::clone(&clicks), Rc::clone(&moves));
        let overlay = Overlay::create_with(
            move |target| click_log.borrow_mut().push(target),
            move |rect| move_log.borrow_mut().push(rect),
            animations,
        )
        .expect("建立提示框");
        Rig { overlay, clicks, moves }
    }

    fn notice() -> Content {
        Content::Notice { text: "測試".to_owned() }
    }

    fn blocked() -> Content {
        Content::Blocked { preview: "你好".to_owned(), original: "su3cl3".to_owned() }
    }

    /// 讓這條執行緒處理訊息一段時間。計時器的訊息要有人處理，畫面才會往下走。
    fn pump(ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        let mut message = MSG::default();
        while Instant::now() < until {
            // SAFETY：`message` 是有效的可寫入位置；取出的訊息原封不動交給視窗處理。
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    impl Rig {
        /// 視窗是不是真的在螢幕上（問系統，不是問提示框自己）。
        fn on_screen(&self) -> bool {
            // SAFETY：IsWindowVisible 接受任何視窗代碼。
            unsafe { IsWindowVisible(self.overlay.window) }.as_bool()
        }

        /// 最後一次回報的位置：`Some(None)` 是「已經隱藏」。
        fn last_move(&self) -> Option<Option<ScreenRect>> {
            self.moves.borrow().last().copied()
        }

        /// 最後一個可以點的區域（按鈕）的正中央，視窗裡的座標。
        fn button_point(&self) -> (i32, i32) {
            let state = self.overlay.inner.state.borrow();
            let area = state.scene.as_ref().and_then(|scene| scene.hits.last().copied()).expect("畫面上要有按鈕");
            // 提示框的尺寸遠小於 i32 的上限。
            (((area.left + area.right) / 2.0) as i32, ((area.top + area.bottom) / 2.0) as i32)
        }

        /// 在視窗裡的這個位置按一下滑鼠左鍵。
        fn click(&self, (x, y): (i32, i32)) {
            let position = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
            // SAFETY：送給這個測試自己建立的視窗，訊息在這條執行緒上直接處理。
            unsafe {
                SendMessageW(self.overlay.window, WM_LBUTTONDOWN, Some(WPARAM(0)), Some(position));
                SendMessageW(self.overlay.window, WM_LBUTTONUP, Some(WPARAM(0)), Some(position));
            }
        }
    }

    #[test]
    fn hiding_fades_out_before_the_window_leaves_the_screen() {
        let mut rig = rig(|| true);
        assert!(rig.overlay.show(&notice(), ANCHOR));
        assert!(rig.on_screen());
        assert!(rig.overlay.is_visible());
        assert!(matches!(rig.last_move(), Some(Some(_))));
        pump(FADE_IN_MS + SETTLE_MS);
        assert!(rig.on_screen());

        rig.overlay.hide();
        // 一開始淡出就當成已經消失：回報已經隱藏……
        assert!(!rig.overlay.is_visible());
        assert!(matches!(rig.last_move(), Some(None)));
        // ……但視窗還在螢幕上，要等淡完才拿掉。
        assert!(rig.on_screen());
        pump(FADE_OUT_MS + SETTLE_MS);
        assert!(!rig.on_screen());

        // 淡完之後可以再顯示一次。
        assert!(rig.overlay.show(&notice(), ANCHOR));
        assert!(rig.on_screen());
        assert!(rig.overlay.is_visible());
    }

    #[test]
    fn without_animations_it_appears_and_disappears_at_once() {
        let mut rig = rig(|| false);
        assert!(rig.overlay.show(&notice(), ANCHOR));
        assert!(rig.on_screen());
        rig.overlay.hide();
        assert!(!rig.on_screen());
        assert!(!rig.overlay.is_visible());
        assert!(matches!(rig.last_move(), Some(None)));
    }

    #[test]
    fn showing_again_during_the_fade_out_keeps_the_overlay() {
        let mut rig = rig(|| true);
        assert!(rig.overlay.show(&notice(), ANCHOR));
        pump(FADE_IN_MS + SETTLE_MS);
        rig.overlay.hide();
        pump(40);

        assert!(rig.overlay.show(&notice(), ANCHOR));
        assert!(rig.overlay.is_visible());
        assert!(matches!(rig.last_move(), Some(Some(_))));
        // 先前那一次淡出不會在這之後把視窗拿掉。
        pump(FADE_OUT_MS + SETTLE_MS);
        assert!(rig.on_screen());
        assert!(rig.overlay.is_visible());
    }

    #[test]
    fn buttons_work_while_fading_in_but_not_while_fading_out() {
        let mut rig = rig(|| true);
        assert!(rig.overlay.show(&blocked(), ANCHOR));
        let button = rig.button_point();
        // 剛顯示、還在淡入：按鈕就可以按。
        rig.click(button);
        assert_eq!(rig.clicks.borrow().len(), 1);

        pump(FADE_IN_MS + SETTLE_MS);
        rig.overlay.hide();
        assert!(rig.on_screen());
        // 淡出途中視窗還在，但按了沒有作用。
        rig.click(button);
        assert_eq!(rig.clicks.borrow().len(), 1);
    }
}
