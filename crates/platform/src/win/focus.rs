//! 目前的前景視窗與輸入欄位，以及不需要協助工具介面就能查到的事。

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
    GetWindowThreadProcessId,
};
use windows::core::PWSTR;

use super::hwnd;

/// 執行檔完整路徑的緩衝區長度（UTF-16 單位）。
///
/// 傳統路徑上限是 260；啟用長路徑的系統可以更長，所以多留一些。裝不下時當作查不到。
const PROCESS_PATH_CAPACITY: usize = 1024;

/// 視窗類別名稱的緩衝區長度。Windows 規定類別名稱最長 256 個字元
/// （<https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-wndclassw>）。
const CLASS_NAME_CAPACITY: usize = 257;

/// 使用者正在打字的地方。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Focus {
    /// 前景視窗。
    pub window: isize,
    /// 有鍵盤焦點的子視窗；查不到時和 `window` 相同。
    pub control: isize,
    /// `control` 所屬的執行緒。
    pub thread: u32,
    /// `control` 所屬的程式。
    pub process: u32,
}

impl Focus {
    /// 查詢目前的前景視窗與輸入欄位。沒有前景視窗時回傳 `None`。
    pub fn current() -> Option<Focus> {
        // SAFETY：GetForegroundWindow 沒有前提。
        let window = unsafe { GetForegroundWindow() };
        if window.is_invalid() {
            return None;
        }
        // SAFETY：不需要程式代碼時可以傳入空值。
        let window_thread = unsafe { GetWindowThreadProcessId(window, None) };
        if window_thread == 0 {
            return None;
        }
        // 結構的大小遠小於 u32 的上限。
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        // SAFETY：`info` 是有效的可寫入位置，cbSize 已經填好。
        let control = match unsafe { GetGUIThreadInfo(window_thread, &mut info) } {
            Ok(()) if !info.hwndFocus.is_invalid() => info.hwndFocus,
            _ => window,
        };
        let mut process = 0;
        // SAFETY：`process` 是有效的可寫入位置。
        let thread = unsafe { GetWindowThreadProcessId(control, Some(&mut process)) };
        if thread == 0 {
            return None;
        }
        Some(Focus { window: window.0 as isize, control: control.0 as isize, thread, process })
    }

    /// 是否還在同一個視窗的同一個輸入欄位（以視窗代碼為準）。
    pub fn same_target(&self, other: &Focus) -> bool {
        self.window == other.window && self.control == other.control
    }

    /// 輸入欄位是不是標準的密碼輸入框。
    ///
    /// 只對 Windows 內建的文字方塊有效。瀏覽器等自己畫輸入欄位的程式要靠 [`super::probe`]。
    pub fn has_password_style(&self) -> bool {
        self.is_standard_edit() && {
            // SAFETY：讀取視窗樣式不需要其他前提；視窗已經不存在時回傳 0。
            let style = unsafe { GetWindowLongW(hwnd(self.control), GWL_STYLE) };
            style & ES_PASSWORD != 0
        }
    }

    /// 輸入欄位是不是 Windows 內建的文字方塊（Edit 或 RichEdit）。
    ///
    /// `ES_PASSWORD` 這個樣式位元只有在這些類別才代表密碼欄，其他類別的同一個位元另有意義。
    pub fn is_standard_edit(&self) -> bool {
        let mut name = [0u16; CLASS_NAME_CAPACITY];
        // SAFETY：`name` 是有效的可寫入緩衝區。
        let len = unsafe { GetClassNameW(hwnd(self.control), &mut name) };
        let Ok(len) = usize::try_from(len) else { return false };
        let name = String::from_utf16_lossy(&name[..len.min(name.len())]).to_ascii_lowercase();
        name == "edit" || name.starts_with("richedit")
    }
}

/// 程式的執行檔名稱，例如 `chrome.exe`。查不到時回傳 `None`。
pub fn process_file_name(process: u32) -> Option<String> {
    // SAFETY：只要求查詢基本資訊的權限；失敗會回傳錯誤。
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) }.ok()?;
    let mut path = [0u16; PROCESS_PATH_CAPACITY];
    // 緩衝區長度是常數，在 u32 範圍內。
    let mut len = path.len() as u32;
    // SAFETY：`path` 是有效的可寫入緩衝區，`len` 是它的長度；`handle` 是上面開啟的代碼。
    let queried = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len) };
    // SAFETY：`handle` 是上面開啟、還沒關閉的代碼。
    let _ = unsafe { CloseHandle(handle) };
    queried.ok()?;
    let path = String::from_utf16_lossy(path.get(..len as usize)?);
    let name = path.rsplit(['\\', '/']).next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// 是不是全螢幕遊戲或簡報模式。
///
/// 只認 Direct3D 獨佔全螢幕和 Windows 的簡報模式。瀏覽器按 F11、影片全螢幕這類
/// 「有程式佔滿螢幕」的狀態不算，否則在全螢幕的瀏覽器裡打字就偵測不到。
pub fn is_fullscreen() -> bool {
    // SAFETY：沒有參數。
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE,
        Err(_) => false,
    }
}
