//! 從 exe 的資源載入程式圖示。圖示檔怎麼來的見 [`crate::icon`]。

use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON,
};
use windows::core::PCWSTR;

use crate::icon;

/// 關於頁上顯示的圖示邊長（96 DPI 下）。
pub const ABOUT_ICON_SIZE: i32 = 48;
/// Windows 在 100% 縮放下的小圖示與標準圖示邊長。查不到系統的設定時用這兩個值。
const DEFAULT_SMALL_SIZE: i32 = 16;
const DEFAULT_STANDARD_SIZE: i32 = 32;

/// 程式用到的圖示。程式結束前都要用，所以不釋放。
#[derive(Clone, Copy)]
pub struct Icons {
    /// 系統匣與視窗標題列。
    pub small: HICON,
    /// 暫停時的系統匣圖示。
    pub small_paused: HICON,
    /// 工作列、Alt+Tab。
    pub large: HICON,
}

/// 載入邊長 `size` 像素的圖示。圖示檔裡沒有剛好這個大小時，由系統挑一張來縮放。
///
/// 失敗時回傳無效的代碼，顯示成空白，不影響其他功能。用完要自己釋放（`DestroyIcon`）。
pub fn load(resource: u16, size: i32) -> HICON {
    // SAFETY：傳入空指標取得本程式自己的模組代碼。
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else { return HICON::default() };
    // 用編號指定資源時，把編號放在字串指標的位置（Windows 的慣例，系統不會把它當成指標去讀）。
    let name = PCWSTR(usize::from(resource) as *const u16);
    // SAFETY：模組代碼有效；`name` 是資源編號。
    let loaded = unsafe { LoadImageW(Some(HINSTANCE(module.0)), name, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) };
    loaded.map(|handle| HICON(handle.0)).unwrap_or_default()
}

impl Icons {
    pub fn create() -> Icons {
        // SAFETY：GetSystemMetrics 接受任何索引。
        let small = unsafe { GetSystemMetrics(SM_CXSMICON) };
        // SAFETY：同上。
        let standard = unsafe { GetSystemMetrics(SM_CXICON) };
        // 查不到時回傳 0。
        let small = if small > 0 { small } else { DEFAULT_SMALL_SIZE };
        let standard = if standard > 0 { standard } else { DEFAULT_STANDARD_SIZE };
        Icons {
            small: load(icon::RESOURCE_NORMAL, small),
            small_paused: load(icon::RESOURCE_PAUSED, small),
            large: load(icon::RESOURCE_NORMAL, standard),
        }
    }
}
