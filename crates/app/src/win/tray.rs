//! 系統匣圖示與右鍵選單。

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MENU_ITEM_FLAGS, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    PostMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_NULL,
};
use windows::core::PCWSTR;

use super::icons::Icons;
use super::util::wide;

/// 系統匣圖示把滑鼠與鍵盤事件通知主視窗時用的訊息。
pub const WM_TRAY: u32 = WM_APP + 2;
/// 本程式只有一個系統匣圖示，識別碼任意。
const TRAY_ID: u32 = 1;

/// 右鍵選單的項目。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Resume = 1,
    PauseTenMinutes,
    PauseUntilResumed,
    Settings,
    About,
    OpenLogs,
    Quit,
}

const CHOICES: [Choice; 7] = [
    Choice::Resume,
    Choice::PauseTenMinutes,
    Choice::PauseUntilResumed,
    Choice::Settings,
    Choice::About,
    Choice::OpenLogs,
    Choice::Quit,
];

pub struct Tray {
    window: HWND,
    icons: Icons,
    added: bool,
    /// 圖示還沒加上時要求的通知（標題與內文），加上之後補發。
    pending_warning: Option<(String, String)>,
}

/// 把文字放進固定長度的欄位，太長就截斷，結尾一定留 0。
fn put(field: &mut [u16], text: &str) {
    let room = field.len().saturating_sub(1);
    for (slot, unit) in field.iter_mut().zip(text.encode_utf16().take(room)) {
        *slot = unit;
    }
}

impl Tray {
    pub fn new(window: HWND, icons: Icons) -> Tray {
        Tray { window, icons, added: false, pending_warning: None }
    }

    fn data(&self, paused: bool, tip: &str) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            // 結構的大小遠小於 u32 的上限。
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: TRAY_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            hIcon: if paused { self.icons.small_paused } else { self.icons.small },
            ..Default::default()
        };
        put(&mut data.szTip, tip);
        data
    }

    /// 加上圖示。工作列還沒準備好時會失敗，等系統通知工作列建立後再呼叫一次。
    pub fn add(&mut self, paused: bool, tip: &str) -> bool {
        let data = self.data(paused, tip);
        // SAFETY：`data` 在呼叫期間有效，大小欄位已經填好。
        let mut ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool();
        if !ok && self.added {
            // 圖示可能還在：主螢幕的縮放比例改變時，系統也會發「工作列重新建立」的通知，
            // 這時重複加入會失敗。更新得了就表示它還在，不能因此當成沒有圖示。
            // SAFETY：同上。
            ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool();
        }
        self.added = ok;
        if ok && let Some((title, text)) = self.pending_warning.take() {
            self.warn(paused, tip, &title, &text);
        }
        ok
    }

    /// 換圖示和提示文字（暫停或恢復時）。
    pub fn update(&self, paused: bool, tip: &str) {
        if !self.added {
            return;
        }
        let data = self.data(paused, tip);
        // SAFETY：`data` 在呼叫期間有效。
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    /// 丟掉還沒發出去的通知：它說的事情已經不成立了。
    pub fn forget_pending_warning(&mut self) {
        self.pending_warning = None;
    }

    /// 在系統匣跳出一則需要注意的通知。圖示還沒加上時（登入時工作列還沒準備好）先記著，加上之後補發。
    pub fn warn(&mut self, paused: bool, tip: &str, title: &str, text: &str) {
        if !self.added {
            self.pending_warning = Some((title.to_owned(), text.to_owned()));
            return;
        }
        let mut data = self.data(paused, tip);
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        put(&mut data.szInfoTitle, title);
        put(&mut data.szInfo, text);
        // SAFETY：`data` 在呼叫期間有效。
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn remove(&mut self) {
        if !self.added {
            return;
        }
        let data = self.data(false, "");
        // SAFETY：`data` 在呼叫期間有效。
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
        self.added = false;
    }

    /// 在滑鼠位置顯示選單，等使用者選完才返回。`paused` 是暫停中要顯示的說明，沒有暫停就給 `None`。
    pub fn menu(&self, paused: Option<&str>) -> Option<Choice> {
        // SAFETY：建立空的彈出式選單。
        let menu = unsafe { CreatePopupMenu() }.ok()?;
        let add = |flags: MENU_ITEM_FLAGS, choice: usize, text: &str| {
            let text = wide(text);
            // SAFETY：`menu` 是剛建立的選單；`text` 在呼叫期間有效，系統會複製一份。
            unsafe {
                let _ = AppendMenuW(menu, flags, choice, PCWSTR(text.as_ptr()));
            }
        };
        let item = |choice: Choice, text: &str| add(MF_STRING, choice as usize, text);
        let separator = || add(MF_SEPARATOR, 0, "");
        if let Some(status) = paused {
            add(MF_STRING | MF_GRAYED, 0, status);
            item(Choice::Resume, "繼續偵測");
            separator();
        }
        item(Choice::PauseTenMinutes, "暫停 10 分鐘");
        item(Choice::PauseUntilResumed, "暫停到我開啟為止");
        separator();
        item(Choice::Settings, "設定");
        item(Choice::About, "關於");
        item(Choice::OpenLogs, "開啟記錄資料夾");
        separator();
        item(Choice::Quit, "結束");

        let mut cursor = POINT::default();
        // SAFETY：`cursor` 是有效的可寫入位置。選單要求擁有它的視窗在前景，否則點別處時不會自動關閉；
        // 選完後投遞一個空訊息是 Windows 文件要求的做法，讓選單確實關閉。
        let picked = unsafe {
            let _ = GetCursorPos(&mut cursor);
            let _ = SetForegroundWindow(self.window);
            let picked = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                cursor.x,
                cursor.y,
                None,
                self.window,
                None,
            );
            let _ = PostMessageW(Some(self.window), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            picked.0
        };
        CHOICES.into_iter().find(|&choice| choice as i32 == picked)
    }
}
