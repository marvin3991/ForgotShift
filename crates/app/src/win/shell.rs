//! 交給系統做的幾件事：開資料夾、開連結、複製到剪貼簿、選檔案、取得現在時間。

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, PWSTR, w};

use super::util::{from_wide, wide};

/// ShellExecuteW 的回傳值大於這個數才算成功（Windows 文件的定義）。
const SHELL_EXECUTE_OK_ABOVE: isize = 32;
/// 選檔案對話框的路徑緩衝區大小（UTF-16 字元數）。Windows 的長路徑上限是 32,767 個字元。
const PATH_CAPACITY: usize = 32_768;

/// 用系統預設的程式開啟資料夾或網址。本程式自己不連線。
pub fn open(target: &str) -> bool {
    let target = wide(target);
    // SAFETY：兩個字串都以 0 結尾，呼叫期間有效。
    let result = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(target.as_ptr()), None, None, SW_SHOWNORMAL) };
    result.0 as isize > SHELL_EXECUTE_OK_ABOVE
}

/// 用檔案總管開啟資料夾。資料夾還不存在時先建立。
pub fn open_folder(path: &Path) -> bool {
    if std::fs::create_dir_all(path).is_err() {
        return false;
    }
    path.to_str().is_some_and(open)
}

/// 把文字放進剪貼簿。
pub fn copy_text(owner: HWND, text: &str) -> bool {
    let units = wide(text);
    let bytes = units.len() * size_of::<u16>();
    // SAFETY：依剪貼簿的規定配置一塊可移動的記憶體，把字串（含結尾 0）複製進去。
    // 交給剪貼簿成功之後記憶體歸系統所有；失敗時自己釋放。每一步失敗都會關閉剪貼簿。
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let stored = (|| {
            EmptyClipboard().ok()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes).ok()?;
            let target = GlobalLock(memory);
            if target.is_null() {
                let _ = GlobalFree(Some(memory));
                return None;
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), target.cast::<u16>(), units.len());
            let _ = GlobalUnlock(memory);
            if SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))).is_err() {
                let _ = GlobalFree(Some(memory));
                return None;
            }
            Some(())
        })();
        let _ = CloseClipboard();
        stored.is_some()
    }
}

/// 讓使用者選一個造詞匯出檔。取消時回傳 `None`。
pub fn pick_text_file(owner: HWND) -> Option<PathBuf> {
    // 篩選條件的格式：說明、0、樣式、0，最後再多一個 0。
    let filter: Vec<u16> = "文字檔 (*.txt)\0*.txt\0所有檔案 (*.*)\0*.*\0\0".encode_utf16().collect();
    let title = wide("選擇造詞匯出檔");
    let mut path = vec![0u16; PATH_CAPACITY];
    let mut dialog = OPENFILENAMEW {
        // 結構的大小遠小於 u32 的上限。
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(path.as_mut_ptr()),
        // 緩衝區大小遠小於 u32 的上限。
        nMaxFile: path.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        // 只能選已經存在的檔案；不改變本程式的工作目錄。
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY：`dialog` 裡的指標都指向這個函式裡仍然有效的緩衝區。
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return None;
    }
    let chosen = from_wide(&path);
    (!chosen.is_empty()).then(|| PathBuf::from(chosen))
}

/// 現在的本地時間再過 `minutes` 分鐘是幾點幾分。
pub fn clock_after(minutes: u32) -> (u32, u32) {
    // SAFETY：沒有前提。
    let now = unsafe { GetLocalTime() };
    let total = u32::from(now.wHour) * 60 + u32::from(now.wMinute) + minutes;
    ((total / 60) % 24, total % 60)
}
