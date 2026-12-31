//! 深色的表單視窗，設定、第三方授權、首次執行三個視窗共用。
//!
//! 控制項都是表單的直接子視窗，用系統內建的類別，外觀由表單自己畫（owner-draw）或指定顏色。
//! 位置用 96 DPI 下的座標記錄，螢幕縮放比例改變時整個重新排一次。
//! 表單的視窗程序不改動程式狀態，只把通知放進 [`events`] 的佇列。

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, EndPaint, FW_BOLD, FW_NORMAL, GetMonitorInfoW, HDC,
    HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    SetBkColor, SetTextColor,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{SS_CENTERIMAGE, SS_EDITCONTROL, SS_ENDELLIPSIS, SS_NOPREFIX};
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETLIMITTEXT, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED,
    ODT_BUTTON, ODT_LISTBOX, SetWindowTheme,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, BS_OWNERDRAW, CW_USEDEFAULT, CreateWindowExW, DI_NORMAL, DefWindowProcW, DestroyIcon, DestroyWindow,
    DrawIconEx, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_NOHIDESEL, ES_READONLY, GWL_STYLE, GWLP_USERDATA,
    GetClientRect, GetDlgCtrlID, GetDlgItem, GetNextDlgTabItem, GetWindowLongPtrW, GetWindowLongW,
    GetWindowTextLengthW, GetWindowTextW, HICON, HMENU, HTCLIENT, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IsChild,
    IsIconic, IsWindow, LB_ADDSTRING, LB_GETCOUNT, LB_GETCURSEL, LB_GETSEL, LB_GETTEXT, LB_GETTEXTLEN, LB_RESETCONTENT,
    LB_SETITEMHEIGHT, LBS_EXTENDEDSEL, LBS_HASSTRINGS, LBS_NOINTEGRALHEIGHT, LBS_NOSEL, LBS_NOTIFY, LBS_OWNERDRAWFIXED,
    LoadCursorW, RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, WA_INACTIVE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_MEASUREITEM, WM_NCDESTROY, WM_NEXTDLGCTL,
    WM_PAINT, WM_PRINTCLIENT, WM_SETCURSOR, WM_SETFOCUS, WM_SETFONT, WM_SETICON, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_CLIPCHILDREN, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{BOOL, PCWSTR, w};

use super::events::{self, UiEvent};
use super::gdi::{self, dc_brush};
use super::icons;
use super::theme::{
    ACCENT, BACKGROUND, BODY_FONT_SIZE, BORDER, CHECK_BOX_SIZE, CHECK_GAP, CHECK_MARK, DISABLED_TEXT, FIELD,
    FIELD_PADDING, LIST_ROW_HEIGHT, MONO_FONT_FACE, MONO_FONT_SIZE, NAV_BAR_WIDTH, NAV_PADDING, PANEL,
    PRIMARY_GRADIENT, PRIMARY_TEXT, ROW_PADDING, SELECTED, SMALL_FONT_SIZE, STRIP_GRADIENT, STRIP_HEIGHT,
    SYMBOL_FONT_FACE, TEXT, TEXT_DIM, TITLE_FONT_SIZE, WARN,
};
use super::util::{from_wide, high_word, low_word, lparam, scale, wide, wparam};
use crate::icon;

const CLASS_NAME: PCWSTR = w!("ForgotShiftForm");
/// 表單的視窗樣式：有標題列和關閉、最小化按鈕，大小固定。
const FORM_STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);
/// 控制項的額外資料裡，這個位元表示「已勾選」或「目前的分頁」。
const CHECKED_FLAG: isize = 0x100;
/// 按 Enter 時系統送出的指令代碼（Windows 的 IDOK）。
pub const ID_ENTER: u16 = 1;
/// 按 Esc 時系統送出的指令代碼（Windows 的 IDCANCEL）。
pub const ID_ESCAPE: u16 = 2;

/// 三個表單。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormKind {
    Settings,
    Licenses,
    FirstRun,
}

/// 96 DPI 下的位置與大小。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Dip {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const fn dip(x: i32, y: i32, w: i32, h: i32) -> Dip {
    Dip { x, y, w, h }
}

/// 控制項的外觀。存在控制項的額外資料裡，表單畫它的時候依這個決定顏色與畫法。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// 主要文字。
    Text,
    /// 說明文字。
    Dim,
    /// 強調色文字。
    Accent,
    /// 需要注意的訊息。
    Warn,
    /// 有框的單行文字，用來顯示一個值。
    Field,
    /// 主按鈕（漸層）。
    Primary,
    /// 次要按鈕。
    Secondary,
    /// 勾選框。
    Check,
    /// 左側的分頁按鈕。
    Nav,
    /// 連結。
    Link,
    /// 程式圖示。
    Icon,
    /// 輸入框。
    Input,
    /// 清單。
    List,
    /// 多行的唯讀文字。
    Area,
}

const LOOKS: [Look; 14] = [
    Look::Text,
    Look::Dim,
    Look::Accent,
    Look::Warn,
    Look::Field,
    Look::Primary,
    Look::Secondary,
    Look::Check,
    Look::Nav,
    Look::Link,
    Look::Icon,
    Look::Input,
    Look::List,
    Look::Area,
];

impl Look {
    /// 存進控制項額外資料的數值。0 保留給「沒有設定」。
    fn code(self) -> isize {
        // 列舉只有十幾項，位置加 1 不會溢位。
        LOOKS.iter().position(|&look| look == self).map_or(0, |index| index as isize + 1)
    }

    fn from_code(code: isize) -> Option<Look> {
        let index = usize::try_from((code & !CHECKED_FLAG) - 1).ok()?;
        LOOKS.get(index).copied()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FontKind {
    Body,
    Small,
    Bold,
    Title,
    Mono,
}

struct Fonts {
    body: HFONT,
    small: HFONT,
    bold: HFONT,
    title: HFONT,
    mono: HFONT,
    /// 加底線的內文字，給連結用。
    link: HFONT,
    /// 勾選記號。
    symbol: HFONT,
}

fn make_font(face: &str, size: i32, dpi: i32, weight: i32, underline: bool) -> HFONT {
    let face = wide(face);
    // 字重是 100 到 900 的整數。
    let weight = weight.unsigned_abs() as i32;
    // SAFETY：`face` 是以 0 結尾的字串，呼叫期間有效。高度給負值表示指定字元本身的高度。
    unsafe {
        CreateFontW(
            -scale(size, dpi),
            0,
            0,
            0,
            weight,
            0,
            u32::from(underline),
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

impl Fonts {
    fn create(dpi: i32) -> Fonts {
        // FW_NORMAL 是 400、FW_BOLD 是 700，轉成 i32 不會失真。
        let (normal, bold) = (FW_NORMAL.0 as i32, FW_BOLD.0 as i32);
        // 介面文字和提示框用同一個字型：微軟正黑體 UI，這台電腦沒有的話是系統預設的介面字型。
        let face = forgotshift_overlay::ui_font_face();
        Fonts {
            body: make_font(face, BODY_FONT_SIZE, dpi, normal, false),
            small: make_font(face, SMALL_FONT_SIZE, dpi, normal, false),
            bold: make_font(face, BODY_FONT_SIZE, dpi, bold, false),
            title: make_font(face, TITLE_FONT_SIZE, dpi, bold, false),
            mono: make_font(MONO_FONT_FACE, MONO_FONT_SIZE, dpi, normal, false),
            link: make_font(face, BODY_FONT_SIZE, dpi, normal, true),
            symbol: make_font(SYMBOL_FONT_FACE, SMALL_FONT_SIZE, dpi, bold, false),
        }
    }

    fn get(&self, kind: FontKind) -> HFONT {
        match kind {
            FontKind::Body => self.body,
            FontKind::Small => self.small,
            FontKind::Bold => self.bold,
            FontKind::Title => self.title,
            FontKind::Mono => self.mono,
        }
    }

    fn destroy(&self) {
        for font in [self.body, self.small, self.bold, self.title, self.mono, self.link, self.symbol] {
            // SAFETY：這些字型是 `create` 建立的，呼叫端保證已經沒有控制項在用。
            unsafe {
                let _ = DeleteObject(font.into());
            }
        }
    }
}

struct Item {
    window: HWND,
    rect: Cell<Dip>,
    font: FontKind,
    look: Look,
    /// 屬於哪一個分頁。`None` 表示每一頁都顯示。
    page: Option<u8>,
    /// 即使在目前的分頁也不顯示。
    hidden: Cell<bool>,
    /// 表單替它畫底色和框線，控制項本身往內縮。
    framed: bool,
}

struct FormData {
    kind: FormKind,
    dpi: Cell<i32>,
    fonts: RefCell<Fonts>,
    items: RefCell<Vec<Item>>,
    /// 左側分頁欄的寬度。沒有分頁欄時是 0。
    nav_width: i32,
    page: Cell<u8>,
    /// 視窗失去作用中狀態時，焦點在哪個控制項上。
    last_focus: Cell<HWND>,
}

impl FormData {
    fn shows(&self, item: &Item) -> bool {
        !item.hidden.get() && item.page.is_none_or(|page| page == self.page.get())
    }
}

/// 一個表單視窗。只是視窗代碼的包裝，可以複製；視窗銷毀後不能再用。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Form {
    window: HWND,
}

/// 清單的選取方式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListMode {
    Single,
    Multiple,
    /// 只能看，不能選。
    ReadOnly,
}

fn send(window: HWND, message: u32, w: usize, l: isize) -> isize {
    // SAFETY：呼叫端傳入的是本程式自己的控制項，參數的意義由各個訊息決定，這裡只轉送。
    unsafe { SendMessageW(window, message, wparam(w), lparam(l)) }.0
}

fn user_data(window: HWND) -> isize {
    // SAFETY：GetWindowLongPtrW 接受任何視窗代碼。
    unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) }
}

fn look_of(window: HWND) -> Option<Look> {
    Look::from_code(user_data(window))
}

/// 視窗目前的文字。
pub fn window_text(window: HWND) -> String {
    // SAFETY：GetWindowTextLengthW 接受任何視窗代碼。
    let length = unsafe { GetWindowTextLengthW(window) };
    let Ok(length) = usize::try_from(length) else { return String::new() };
    let mut buffer = vec![0u16; length + 1];
    // SAFETY：`buffer` 在呼叫期間有效，長度已經包含結尾的 0。
    unsafe { GetWindowTextW(window, &mut buffer) };
    from_wide(&buffer)
}

fn to_rect(area: Dip, dpi: i32) -> RECT {
    RECT {
        left: scale(area.x, dpi),
        top: scale(area.y, dpi),
        right: scale(area.x + area.w, dpi),
        bottom: scale(area.y + area.h, dpi),
    }
}

/// 把控制項放到它在目前解析度下的位置。
fn place(item: &Item, dpi: i32) {
    let mut rect = to_rect(item.rect.get(), dpi);
    if item.framed {
        // 框線固定 1 像素，再加上留白。清單和多行文字貼著框線，才不會讓捲軸浮在中間。
        let (pad_x, pad_y) = match item.look {
            Look::List | Look::Area => (0, 0),
            _ => (scale(FIELD_PADDING.0, dpi), scale(FIELD_PADDING.1, dpi)),
        };
        rect.left += 1 + pad_x;
        rect.right -= 1 + pad_x;
        rect.top += 1 + pad_y;
        rect.bottom -= 1 + pad_y;
    }
    // SAFETY：`item.window` 是表單擁有的控制項。
    unsafe {
        let _ = SetWindowPos(
            item.window,
            None,
            rect.left,
            rect.top,
            (rect.right - rect.left).max(0),
            (rect.bottom - rect.top).max(0),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn apply_font(item: &Item, fonts: &Fonts, dpi: i32) {
    let font = match item.look {
        Look::Link => fonts.link,
        _ => fonts.get(item.font),
    };
    // 第二個參數是 1：要求控制項立刻重畫。
    send(item.window, WM_SETFONT, font.0 as usize, 1);
    if item.look == Look::List {
        send(item.window, LB_SETITEMHEIGHT, 0, scale(LIST_ROW_HEIGHT, dpi) as isize);
    }
}

impl Form {
    /// 建立表單（還不顯示）。`client` 是內容區在 96 DPI 下的寬與高。
    pub fn create(
        kind: FormKind,
        title: &str,
        client: (i32, i32),
        nav_width: i32,
        icon_small: HICON,
        icon_large: HICON,
    ) -> Option<Form> {
        // SAFETY：傳入空指標取得本程式自己的模組代碼。
        let instance = HINSTANCE(unsafe { GetModuleHandleW(None) }.ok()?.0);
        let class = WNDCLASSEXW {
            // 結構的大小遠小於 u32 的上限。
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(form_proc),
            hInstance: instance,
            // SAFETY：載入系統內建的游標。
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // 同一個類別註冊第二次會失敗，但類別仍然可用，所以不檢查結果；真的不能用時下面建立視窗會失敗。
        // SAFETY：`class` 的欄位都有效，類別名稱是以 0 結尾的字串常數。
        unsafe { RegisterClassExW(&class) };
        let title = wide(title);
        // SAFETY：類別已經註冊；`title` 在呼叫期間有效。
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS_NAME,
                PCWSTR(title.as_ptr()),
                FORM_STYLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                scale(client.0, super::util::BASE_DPI),
                scale(client.1, super::util::BASE_DPI),
                None,
                None,
                Some(instance),
                None,
            )
        }
        .ok()?;
        // SAFETY：`window` 是剛建立的視窗。解析度是幾百的整數，轉成 i32 不會失真。
        let dpi = unsafe { GetDpiForWindow(window) } as i32;
        let dpi = if dpi > 0 { dpi } else { super::util::BASE_DPI };
        let data = Box::new(FormData {
            kind,
            dpi: Cell::new(dpi),
            fonts: RefCell::new(Fonts::create(dpi)),
            items: RefCell::new(Vec::new()),
            nav_width,
            page: Cell::new(0),
            last_focus: Cell::new(HWND::default()),
        });
        // SAFETY：把資料的所有權交給視窗，視窗銷毀時（WM_NCDESTROY）收回並釋放。
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(data) as isize) };
        let dark = BOOL(1);
        // SAFETY：`dark` 在呼叫期間有效，大小正確。舊版 Windows 不支援時只會回報失敗，標題列維持淺色。
        unsafe {
            let _ = DwmSetWindowAttribute(
                window,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&dark).cast(),
                size_of::<BOOL>() as u32,
            );
        }
        send(window, WM_SETICON, ICON_SMALL as usize, icon_small.0 as isize);
        send(window, WM_SETICON, ICON_BIG as usize, icon_large.0 as isize);
        let form = Form { window };
        form.fit(client, dpi);
        Some(form)
    }

    /// 依內容區的大小決定視窗大小，並放在所在螢幕工作區的正中間。
    fn fit(self, client: (i32, i32), dpi: i32) {
        let mut rect = RECT { left: 0, top: 0, right: scale(client.0, dpi), bottom: scale(client.1, dpi) };
        // 標題列和邊框的大小跟著視窗實際所在的螢幕，不跟著排版用的解析度：
        // 平常兩者相同；畫成圖檔檢查版面時（`force_dpi`）排版的解析度是指定的，邊框仍然是螢幕的。
        // SAFETY：`self.window` 是有效的視窗。
        let frame_dpi = match unsafe { GetDpiForWindow(self.window) } {
            0 => dpi.unsigned_abs(),
            actual => actual,
        };
        // SAFETY：`rect` 是有效的可寫入位置。解析度是正數。
        if unsafe { AdjustWindowRectExForDpi(&mut rect, FORM_STYLE, false, WINDOW_EX_STYLE(0), frame_dpi) }.is_err() {
            return;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        // SAFETY：`self.window` 是有效的視窗；指定了找不到時回傳最近的螢幕。
        let monitor = unsafe { MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY：`info` 是有效的可寫入位置，cbSize 已經填好。
        let (x, y) = if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            let work = info.rcWork;
            // 視窗比工作區大時貼齊左上角，標題列才不會跑到螢幕外。
            (
                (work.left + (work.right - work.left - width) / 2).max(work.left),
                (work.top + (work.bottom - work.top - height) / 2).max(work.top),
            )
        } else {
            (0, 0)
        };
        // SAFETY：`self.window` 是有效的視窗。
        unsafe {
            let _ = SetWindowPos(self.window, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    pub fn window(self) -> HWND {
        self.window
    }

    /// 改用指定的解析度排版，不管視窗實際在哪個螢幕上。只有把表單畫成圖檔檢查版面時用。
    pub fn force_dpi(self, client: (i32, i32), dpi: i32) {
        let Some(data) = self.data() else { return };
        data.dpi.set(dpi);
        self.fit(client, dpi);
        relayout(self.window, data);
    }

    fn data(&self) -> Option<&FormData> {
        let pointer = user_data(self.window) as *const FormData;
        // SAFETY：指標不是空值時指向這個視窗擁有的資料，視窗銷毀前都有效；
        // 表單只在建立它的執行緒上使用，所以不會在使用期間被釋放。
        unsafe { pointer.as_ref() }
    }

    #[expect(clippy::too_many_arguments, reason = "建立控制項本來就需要這些資訊，包成結構只會讓呼叫端更難讀")]
    fn add(
        self,
        class: PCWSTR,
        text: &str,
        style: u32,
        id: u16,
        rect: Dip,
        look: Look,
        font: FontKind,
        page: Option<u8>,
        framed: bool,
    ) -> HWND {
        let Some(data) = self.data() else { return HWND::default() };
        let item =
            Item { window: HWND::default(), rect: Cell::new(rect), font, look, page, hidden: Cell::new(false), framed };
        let visible = if data.shows(&item) { WS_VISIBLE.0 } else { 0 };
        let text = wide(text);
        // SAFETY：傳入空指標取得本程式自己的模組代碼。
        let instance = unsafe { GetModuleHandleW(None) }.map(|module| HINSTANCE(module.0)).ok();
        // SAFETY：`class` 是系統內建的類別名稱；`text` 在呼叫期間有效；子視窗的「選單」參數放的是識別碼。
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR(text.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | visible | style),
                0,
                0,
                0,
                0,
                Some(self.window),
                Some(HMENU(usize::from(id) as *mut _)),
                instance,
                None,
            )
        }
        .unwrap_or_default();
        if window.is_invalid() {
            return window;
        }
        // SAFETY：`window` 是剛建立的控制項；系統內建的控制項不使用這個欄位。
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, look.code()) };
        let item = Item { window, ..item };
        let dpi = data.dpi.get();
        place(&item, dpi);
        if let Ok(fonts) = data.fonts.try_borrow() {
            apply_font(&item, &fonts, dpi);
        }
        if let Ok(mut items) = data.items.try_borrow_mut() {
            items.push(item);
        }
        window
    }

    /// 一段文字。超過寬度會自動換行；沒有空白的長字串（例如路徑）也會在邊界折行。
    pub fn label(self, id: u16, text: &str, rect: Dip, look: Look, font: FontKind, page: Option<u8>) -> HWND {
        self.add(w!("STATIC"), text, SS_NOPREFIX.0 | SS_EDITCONTROL.0, id, rect, look, font, page, false)
    }

    /// 有框的單行文字，太長時結尾顯示刪節號。
    pub fn field(self, id: u16, text: &str, rect: Dip, page: Option<u8>) -> HWND {
        let style = SS_NOPREFIX.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0;
        self.add(w!("STATIC"), text, style, id, rect, Look::Field, FontKind::Body, page, true)
    }

    /// 按鈕、勾選框、分頁按鈕、連結、圖示都是這一種，差別在 `look`。
    pub fn button(self, id: u16, text: &str, rect: Dip, look: Look, page: Option<u8>) -> HWND {
        // BS_OWNERDRAW 是 0xB，轉成 u32 不會失真。
        let mut style = BS_OWNERDRAW as u32;
        if look != Look::Icon {
            style |= WS_TABSTOP.0;
        }
        let font = if look == Look::Primary { FontKind::Bold } else { FontKind::Body };
        let window = self.add(w!("BUTTON"), text, style, id, rect, look, font, page, false);
        if look == Look::Icon {
            // SAFETY：`window` 是剛建立的控制項。圖示只是顯示，不接受點擊。
            unsafe {
                let _ = EnableWindow(window, false);
            }
        }
        window
    }

    /// 單行輸入框。`limit` 是最多可以輸入幾個字元。
    pub fn input(self, id: u16, rect: Dip, limit: usize, page: Option<u8>) -> HWND {
        // ES_AUTOHSCROLL 是小的正數，轉成 u32 不會失真。
        let style = WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
        let window = self.add(w!("EDIT"), "", style, id, rect, Look::Input, FontKind::Body, page, true);
        send(window, EM_SETLIMITTEXT, limit, 0);
        window
    }

    pub fn list(self, id: u16, rect: Dip, mode: ListMode, page: Option<u8>) -> HWND {
        // 清單的樣式常數都是小的正數，轉成 u32 不會失真。
        let mut style = WS_VSCROLL.0 | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32;
        match mode {
            ListMode::Single => style |= WS_TABSTOP.0,
            ListMode::Multiple => style |= WS_TABSTOP.0 | LBS_EXTENDEDSEL as u32,
            ListMode::ReadOnly => style |= LBS_NOSEL as u32,
        }
        let window = self.add(w!("LISTBOX"), "", style, id, rect, Look::List, FontKind::Body, page, true);
        dark_scrollbar(window);
        window
    }

    /// 多行的唯讀文字，可以捲動、選取和複製。
    pub fn area(self, id: u16, text: &str, rect: Dip, font: FontKind, page: Option<u8>) -> HWND {
        // 編輯框的樣式常數都是小的正數，轉成 u32 不會失真。
        let style = WS_VSCROLL.0 | WS_TABSTOP.0 | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32;
        // 編輯框要 CR LF 才會換行。
        let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let window = self.add(w!("EDIT"), &text, style, id, rect, Look::Area, font, page, true);
        dark_scrollbar(window);
        window
    }

    /// 表單上識別碼是 `id` 的控制項。找不到時回傳無效的代碼，之後對它的操作都沒有作用。
    pub fn item(self, id: u16) -> HWND {
        // SAFETY：`self.window` 是有效的視窗或已經銷毀；兩種情況函式都只回報結果。
        unsafe { GetDlgItem(Some(self.window), i32::from(id)) }.unwrap_or_default()
    }

    pub fn set_text(self, id: u16, text: &str) {
        let control = self.item(id);
        if window_text(control) == text {
            // 內容沒變就不重設，避免畫面閃一下。
            return;
        }
        let text = wide(text);
        // SAFETY：`text` 是以 0 結尾的字串，呼叫期間有效。
        unsafe {
            let _ = SetWindowTextW(control, PCWSTR(text.as_ptr()));
        }
    }

    pub fn text(self, id: u16) -> String {
        window_text(self.item(id))
    }

    /// 換一種外觀（例如把說明文字換成警告色）。
    pub fn set_look(self, id: u16, look: Look) {
        let control = self.item(id);
        let checked = user_data(control) & CHECKED_FLAG;
        if user_data(control) == look.code() | checked {
            return;
        }
        // SAFETY：`control` 是本表單的控制項；系統內建的控制項不使用這個欄位。
        unsafe {
            SetWindowLongPtrW(control, GWLP_USERDATA, look.code() | checked);
            let _ = InvalidateRect(Some(control), None, true);
        }
    }

    pub fn checked(self, id: u16) -> bool {
        user_data(self.item(id)) & CHECKED_FLAG != 0
    }

    pub fn set_checked(self, id: u16, checked: bool) {
        set_checked(self.item(id), checked);
    }

    pub fn enable(self, id: u16, enabled: bool) {
        let control = self.item(id);
        // SAFETY：`control` 是本表單的控制項。
        unsafe {
            if IsWindowEnabled(control).as_bool() != enabled {
                let _ = EnableWindow(control, enabled);
                let _ = InvalidateRect(Some(control), None, true);
            }
        }
    }

    /// 即使在它的分頁上也不顯示（或恢復顯示）。
    pub fn set_hidden(self, id: u16, hidden: bool) {
        let Some(data) = self.data() else { return };
        let control = self.item(id);
        let Ok(items) = data.items.try_borrow() else { return };
        let Some(item) = items.iter().find(|item| item.window == control) else { return };
        item.hidden.set(hidden);
        show(item, data.shows(item));
        self.repaint();
    }

    /// 把控制項移到新的位置。
    pub fn move_to(self, id: u16, rect: Dip) {
        let Some(data) = self.data() else { return };
        let control = self.item(id);
        let Ok(items) = data.items.try_borrow() else { return };
        let Some(item) = items.iter().find(|item| item.window == control) else { return };
        item.rect.set(rect);
        place(item, data.dpi.get());
        self.repaint();
    }

    pub fn page(self) -> u8 {
        self.data().map_or(0, |data| data.page.get())
    }

    /// 切換分頁：只顯示屬於這一頁和不分頁的控制項。
    pub fn show_page(self, page: u8) {
        let Some(data) = self.data() else { return };
        data.page.set(page);
        if let Ok(items) = data.items.try_borrow() {
            for item in items.iter().filter(|item| item.page.is_some()) {
                show(item, data.shows(item));
            }
        }
        self.repaint();
    }

    /// 把清單的內容換成 `lines`。
    pub fn set_list(self, id: u16, lines: &[String]) {
        let control = self.item(id);
        send(control, LB_RESETCONTENT, 0, 0);
        for line in lines {
            let line = wide(line);
            send(control, LB_ADDSTRING, 0, line.as_ptr() as isize);
        }
    }

    /// 清單裡被選取的列（從 0 算起）。
    pub fn list_selection(self, id: u16) -> Vec<usize> {
        let control = self.item(id);
        // SAFETY：GetWindowLongW 接受任何視窗代碼。樣式是位元旗標，照位元轉成 u32。
        let style = unsafe { GetWindowLongW(control, GWL_STYLE) } as u32;
        if style & LBS_EXTENDEDSEL as u32 == 0 {
            return usize::try_from(send(control, LB_GETCURSEL, 0, 0)).ok().into_iter().collect();
        }
        let count = usize::try_from(send(control, LB_GETCOUNT, 0, 0)).unwrap_or(0);
        (0..count).filter(|&index| send(control, LB_GETSEL, index, 0) > 0).collect()
    }

    pub fn focus(self, id: u16) {
        // SAFETY：`self.item` 回傳的是本表單的控制項或無效代碼，後者只會讓函式回報失敗。
        unsafe {
            let _ = SetFocus(Some(self.item(id)));
        }
    }

    fn repaint(self) {
        // SAFETY：`self.window` 是有效的視窗或已經銷毀，後者只會讓函式回報失敗。
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, true);
        }
    }

    /// 顯示視窗並帶到最前面。
    pub fn present(self) {
        // SAFETY：`self.window` 是有效的視窗。
        unsafe {
            // 縮到最小的視窗要用 SW_RESTORE 才會回來；SW_SHOW 只會照目前的狀態顯示，看起來沒有反應。
            let command = if IsIconic(self.window).as_bool() { SW_RESTORE } else { SW_SHOW };
            let _ = ShowWindow(self.window, command);
            let _ = SetForegroundWindow(self.window);
        }
    }

    pub fn destroy(self) {
        // SAFETY：`self.window` 是本程式建立的視窗；已經銷毀時函式只回報失敗。
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

fn show(item: &Item, visible: bool) {
    // SAFETY：`item.window` 是表單擁有的控制項。
    unsafe {
        let _ = ShowWindow(item.window, if visible { SW_SHOW } else { SW_HIDE });
    }
}

fn set_checked(control: HWND, checked: bool) {
    let old = user_data(control);
    let new = if checked { old | CHECKED_FLAG } else { old & !CHECKED_FLAG };
    if old == new || control.is_invalid() {
        return;
    }
    // SAFETY：`control` 是本程式的控制項；系統內建的控制項不使用這個欄位。
    unsafe {
        SetWindowLongPtrW(control, GWLP_USERDATA, new);
        let _ = InvalidateRect(Some(control), None, true);
    }
}

/// 讓清單和多行文字的捲軸用系統的深色樣式。
///
/// `DarkMode_Explorer` 是 Windows 10 1809 之後內建的佈景主題名稱。舊版沒有這個主題，
/// 設定會失敗，捲軸維持淺色，功能不受影響。
fn dark_scrollbar(window: HWND) {
    // SAFETY：`window` 是剛建立的控制項；主題名稱是以 0 結尾的字串常數。
    unsafe {
        let _ = SetWindowTheme(window, w!("DarkMode_Explorer"), None);
    }
}

fn paint(window: HWND, data: &FormData, hdc: HDC) {
    let mut client = RECT::default();
    // SAFETY：`client` 是有效的可寫入位置。
    if unsafe { GetClientRect(window, &mut client) }.is_err() {
        return;
    }
    let dpi = data.dpi.get();
    gdi::fill(hdc, &client, BACKGROUND);
    if data.nav_width > 0 {
        let edge = scale(data.nav_width, dpi);
        gdi::fill(hdc, &RECT { right: edge, ..client }, PANEL);
        gdi::fill(hdc, &RECT { left: edge, right: edge + 1, ..client }, BORDER);
    }
    gdi::gradient(hdc, &RECT { bottom: scale(STRIP_HEIGHT, dpi), ..client }, &STRIP_GRADIENT);
    let Ok(items) = data.items.try_borrow() else { return };
    for item in items.iter().filter(|item| item.framed && data.shows(item)) {
        let rect = to_rect(item.rect.get(), dpi);
        gdi::fill(hdc, &rect, FIELD);
        gdi::frame(hdc, &rect, BORDER);
    }
}

fn draw_button(data: &FormData, item: &DRAWITEMSTRUCT, look: Look) {
    let Ok(fonts) = data.fonts.try_borrow() else { return };
    let (hdc, rect, dpi) = (item.hDC, item.rcItem, data.dpi.get());
    let has = |flag: windows::Win32::UI::Controls::ODS_FLAGS| item.itemState.0 & flag.0 != 0;
    let (pressed, disabled) = (has(ODS_SELECTED), has(ODS_DISABLED));
    let focused = has(ODS_FOCUS) && !has(ODS_NOFOCUSRECT);
    let checked = user_data(item.hwndItem) & CHECKED_FLAG != 0;
    let label = window_text(item.hwndItem);
    let centered = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    let left = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
    match look {
        Look::Primary => {
            if disabled {
                gdi::fill(hdc, &rect, FIELD);
                gdi::text(hdc, &label, &rect, DISABLED_TEXT, fonts.bold, centered);
            } else {
                if pressed {
                    gdi::fill(hdc, &rect, PRIMARY_GRADIENT[0]);
                } else {
                    gdi::gradient(hdc, &rect, &PRIMARY_GRADIENT);
                }
                gdi::text(hdc, &label, &rect, PRIMARY_TEXT, fonts.bold, centered);
                if focused {
                    gdi::frame(hdc, &rect, TEXT);
                }
            }
        }
        Look::Secondary => {
            gdi::fill(hdc, &rect, if pressed { SELECTED } else { FIELD });
            gdi::frame(hdc, &rect, if focused { ACCENT } else { BORDER });
            gdi::text(hdc, &label, &rect, if disabled { DISABLED_TEXT } else { TEXT }, fonts.body, centered);
        }
        Look::Check => {
            gdi::fill(hdc, &rect, BACKGROUND);
            let size = scale(CHECK_BOX_SIZE, dpi);
            let top = rect.top + (rect.bottom - rect.top - size) / 2;
            let square = RECT { left: rect.left, top, right: rect.left + size, bottom: top + size };
            if checked {
                gdi::fill(hdc, &square, if disabled { DISABLED_TEXT } else { ACCENT });
                gdi::text(hdc, CHECK_MARK, &square, PRIMARY_TEXT, fonts.symbol, centered);
            } else {
                gdi::fill(hdc, &square, FIELD);
                gdi::frame(hdc, &square, BORDER);
            }
            if focused {
                gdi::frame(hdc, &square, TEXT);
            }
            let words = RECT { left: square.right + scale(CHECK_GAP, dpi), ..rect };
            gdi::text(hdc, &label, &words, if disabled { DISABLED_TEXT } else { TEXT }, fonts.body, left);
        }
        Look::Nav => {
            gdi::fill(hdc, &rect, if checked { BACKGROUND } else { PANEL });
            if checked {
                gdi::fill(hdc, &RECT { right: rect.left + scale(NAV_BAR_WIDTH, dpi), ..rect }, ACCENT);
            }
            if focused {
                gdi::frame(hdc, &rect, BORDER);
            }
            let words = RECT { left: rect.left + scale(NAV_PADDING, dpi), ..rect };
            let font = if checked { fonts.bold } else { fonts.body };
            gdi::text(hdc, &label, &words, if checked { TEXT } else { TEXT_DIM }, font, left);
        }
        Look::Link => {
            gdi::fill(hdc, &rect, BACKGROUND);
            gdi::text(hdc, &label, &rect, ACCENT, fonts.link, left);
            if focused {
                gdi::frame(hdc, &rect, BORDER);
            }
        }
        Look::Icon => {
            gdi::fill(hdc, &rect, BACKGROUND);
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            // 每次都照實際要畫的大小載入：圖示檔裡有這個大小就不必縮放，換到縮放比例不同的螢幕也一樣清楚。
            let picture = icons::load(icon::RESOURCE_NORMAL, width);
            // SAFETY：`hdc` 在這次繪製期間有效；圖示是剛載入的，畫完就釋放。代碼無效時兩個函式都只回報失敗。
            unsafe {
                let _ = DrawIconEx(hdc, rect.left, rect.top, picture, width, height, 0, None, DI_NORMAL);
                let _ = DestroyIcon(picture);
            }
        }
        _ => {}
    }
}

fn draw_list_row(data: &FormData, item: &DRAWITEMSTRUCT) {
    let Ok(fonts) = data.fonts.try_borrow() else { return };
    let (hdc, rect) = (item.hDC, item.rcItem);
    let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
    gdi::fill(hdc, &rect, if selected { SELECTED } else { FIELD });
    // 清單是空的時候，系統仍會要求畫一次，編號是全 1。
    let Ok(index) = usize::try_from(item.itemID as i32) else { return };
    let Ok(length) = usize::try_from(send(item.hwndItem, LB_GETTEXTLEN, index, 0)) else { return };
    let mut buffer = vec![0u16; length + 1];
    send(item.hwndItem, LB_GETTEXT, index, buffer.as_mut_ptr() as isize);
    let words = RECT { left: rect.left + scale(ROW_PADDING, data.dpi.get()), ..rect };
    let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
    gdi::text(hdc, &from_wide(&buffer), &words, TEXT, fonts.body, format);
}

/// 系統問某個控制項要用什麼顏色。回傳底色的筆刷。
fn control_color(message: u32, hdc: HDC, control: HWND) -> LRESULT {
    let look = look_of(control);
    let on_field = matches!(message, WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX)
        || matches!(look, Some(Look::Field | Look::Area | Look::Input | Look::List));
    let text = match look {
        Some(Look::Dim) => TEXT_DIM,
        Some(Look::Accent) => ACCENT,
        Some(Look::Warn) => WARN,
        _ => TEXT,
    };
    let back = if on_field { FIELD } else { BACKGROUND };
    // SAFETY：`hdc` 是系統在這個訊息裡交給我們的裝置內容。
    unsafe {
        SetTextColor(hdc, gdi::color(text));
        SetBkColor(hdc, gdi::color(back));
    }
    LRESULT(dc_brush(hdc, back).0 as isize)
}

/// 螢幕縮放比例變了：換字型、重排所有控制項。
fn relayout(window: HWND, data: &FormData) {
    let dpi = data.dpi.get();
    let Ok(mut fonts) = data.fonts.try_borrow_mut() else { return };
    let old = std::mem::replace(&mut *fonts, Fonts::create(dpi));
    if let Ok(items) = data.items.try_borrow() {
        for item in items.iter() {
            place(item, dpi);
            apply_font(item, &fonts, dpi);
        }
    }
    // 所有控制項都換成新字型之後，舊的才能釋放。
    old.destroy();
    // SAFETY：`window` 是正在處理訊息的視窗。
    unsafe {
        let _ = InvalidateRect(Some(window), None, true);
    }
}

/// 視窗重新成為作用中時，把焦點放回離開前的控制項。
///
/// 對話框會自動做這件事，一般視窗不會：不處理的話，切到別的視窗再回來就不能用 Tab 鍵操作了。
fn restore_focus(window: HWND, data: &FormData) {
    let last = data.last_focus.get();
    // SAFETY：以下函式都接受任何視窗代碼，無效時回報失敗。
    unsafe {
        let usable = IsWindow(Some(last)).as_bool()
            && IsChild(window, last).as_bool()
            && IsWindowEnabled(last).as_bool()
            && (GetWindowLongW(last, GWL_STYLE) as u32 & WS_VISIBLE.0) != 0;
        let target = if usable { Some(last) } else { GetNextDlgTabItem(window, None, false).ok() };
        if let Some(target) = target {
            let _ = SetFocus(Some(target));
        }
    }
}

unsafe extern "system" fn form_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let pointer = user_data(window) as *const FormData;
    // SAFETY：指標不是空值時指向這個視窗擁有的資料，到 WM_NCDESTROY 才釋放。
    let Some(data) = (unsafe { pointer.as_ref() }) else {
        // SAFETY：把訊息原樣交給系統的預設處理。
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        // 底色在 WM_PAINT 一次畫完，這裡不另外清，避免閃爍。
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut info = PAINTSTRUCT::default();
            // SAFETY：`info` 是有效的可寫入位置；BeginPaint 與 EndPaint 成對呼叫。
            unsafe {
                let hdc = BeginPaint(window, &mut info);
                paint(window, data, hdc);
                let _ = EndPaint(window, &info);
            }
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            paint(window, data, HDC(wparam.0 as *mut _));
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            control_color(message, HDC(wparam.0 as *mut _), HWND(lparam.0 as *mut _))
        }
        WM_DRAWITEM => {
            // SAFETY：這個訊息的 lparam 是系統提供的 DRAWITEMSTRUCT，處理期間有效。
            if let Some(item) = unsafe { (lparam.0 as *const DRAWITEMSTRUCT).as_ref() } {
                if item.CtlType == ODT_LISTBOX {
                    draw_list_row(data, item);
                } else if item.CtlType == ODT_BUTTON
                    && let Some(look) = look_of(item.hwndItem)
                {
                    draw_button(data, item, look);
                }
            }
            LRESULT(1)
        }
        WM_MEASUREITEM => {
            // SAFETY：這個訊息的 lparam 是系統提供的 MEASUREITEMSTRUCT，處理期間有效且可寫入。
            if let Some(item) = unsafe { (lparam.0 as *mut MEASUREITEMSTRUCT).as_mut() } {
                item.itemHeight = scale(LIST_ROW_HEIGHT, data.dpi.get()).unsigned_abs();
            }
            LRESULT(1)
        }
        WM_COMMAND => {
            let (id, code) = (low_word(wparam.0), high_word(wparam.0));
            let control = HWND(lparam.0 as *mut _);
            if u32::from(code) == BN_CLICKED && look_of(control) == Some(Look::Check) {
                set_checked(control, user_data(control) & CHECKED_FLAG == 0);
            }
            events::push(UiEvent::Command { form: data.kind, id, code });
            LRESULT(0)
        }
        WM_CLOSE => {
            events::push(UiEvent::Close(data.kind));
            LRESULT(0)
        }
        WM_DPICHANGED => {
            data.dpi.set(i32::from(high_word(wparam.0)));
            // SAFETY：這個訊息的 lparam 是系統建議的新位置，處理期間有效。
            if let Some(suggested) = unsafe { (lparam.0 as *const RECT).as_ref() } {
                // SAFETY：`window` 是正在處理訊息的視窗。
                unsafe {
                    let _ = SetWindowPos(
                        window,
                        None,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            relayout(window, data);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let over_link = u32::from(low_word(lparam.0 as usize)) == HTCLIENT
                && look_of(HWND(wparam.0 as *mut _)) == Some(Look::Link);
            if over_link {
                // SAFETY：載入系統內建的游標並設定。
                unsafe {
                    if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                        SetCursor(Some(hand));
                    }
                }
                return LRESULT(1);
            }
            // SAFETY：把訊息原樣交給系統的預設處理。
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_ACTIVATE => {
            if u32::from(low_word(wparam.0)) == WA_INACTIVE {
                // SAFETY：GetFocus 沒有前提；IsChild 接受任何視窗代碼。
                unsafe {
                    let focus = GetFocus();
                    if IsChild(window, focus).as_bool() {
                        data.last_focus.set(focus);
                    }
                }
                events::push(UiEvent::Deactivated(data.kind));
            }
            // SAFETY：把訊息原樣交給系統的預設處理。
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_SETFOCUS => {
            restore_focus(window, data);
            LRESULT(0)
        }
        // 多行文字框裡按 Tab 時，文字框會請表單把焦點移到下一個控制項。
        // 對話框會自動處理這個請求，一般視窗要自己來，否則焦點會卡在文字框裡。
        WM_NEXTDLGCTL => {
            // SAFETY：以下函式都接受任何視窗代碼，無效時回報失敗。
            unsafe {
                // lparam 的低位元不是 0 時，wparam 直接指定要取得焦點的控制項；否則 wparam 表示往前或往後。
                let target = if low_word(lparam.0 as usize) != 0 {
                    Some(HWND(wparam.0 as *mut _))
                } else {
                    GetNextDlgTabItem(window, Some(GetFocus()), wparam.0 != 0).ok()
                };
                if let Some(target) = target {
                    let _ = SetFocus(Some(target));
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY：這是視窗收到的最後一個訊息。先清掉指標，再收回建立時交出去的所有權並釋放。
            unsafe {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                let data = Box::from_raw(pointer.cast_mut());
                data.fonts.borrow().destroy();
                drop(data);
                DefWindowProcW(window, message, wparam, lparam)
            }
        }
        // SAFETY：把訊息原樣交給系統的預設處理。
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// 這個控制項是不是按鈕類（按鈕、勾選框、分頁按鈕、連結）。
pub fn is_button(control: HWND) -> bool {
    matches!(look_of(control), Some(Look::Primary | Look::Secondary | Look::Check | Look::Nav | Look::Link))
}

/// 控制項的識別碼。
pub fn id_of(control: HWND) -> u16 {
    // SAFETY：GetDlgCtrlID 接受任何視窗代碼。識別碼是建立時給的 16 位元數值。
    low_word(unsafe { GetDlgCtrlID(control) }.unsigned_abs() as usize)
}
