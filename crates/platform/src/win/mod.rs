//! Windows 的實作。

pub mod codepage;
pub mod focus;
pub mod ime;
pub mod inject;
pub mod probe;
pub mod watch;

use windows::Win32::Foundation::HWND;

/// 把存成整數的視窗代碼轉回 `HWND`。
///
/// 視窗代碼只是識別碼，不會被解參考；存成整數是為了能在執行緒之間傳遞。
fn hwnd(value: isize) -> HWND {
    HWND(value as *mut core::ffi::c_void)
}
