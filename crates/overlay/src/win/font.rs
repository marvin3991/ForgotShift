//! 介面文字用哪個字型：問 Windows 想用的那個有沒有安裝，沒有就改用系統預設的介面字型。

use std::sync::OnceLock;

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Graphics::Gdi::{
    DEFAULT_CHARSET, EnumFontFamiliesExW, GetDC, LF_FACESIZE, LOGFONTW, ReleaseDC, TEXTMETRICW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

use crate::design::{PREFERRED_FONT_FACE, choose_font_face};

/// 字型名稱最多幾個字元。Windows 存名稱的欄位有 [`LF_FACESIZE`] 格，最後一格留給結尾的 0。
const MAX_FACE_CHARS: usize = LF_FACESIZE as usize - 1;

/// 這個名稱的字型有沒有安裝在這台電腦上。
pub fn is_installed(face: &str) -> bool {
    let face = face.trim();
    let units: Vec<u16> = face.encode_utf16().collect();
    // 空的名稱在 Windows 的意思是「列出全部字型」，不能拿去問；太長的名稱不可能存在。
    if units.is_empty() || units.len() > MAX_FACE_CHARS {
        return false;
    }
    let mut query = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
    query.lfFaceName[..units.len()].copy_from_slice(&units);
    let mut found = false;
    // SAFETY：螢幕的裝置內容用完就還回去。`query` 與 `found` 在列舉期間都有效，
    // 回呼只在這次呼叫期間、這條執行緒上被叫到。
    unsafe {
        let screen = GetDC(None);
        EnumFontFamiliesExW(screen, &query, Some(mark_found), LPARAM(std::ptr::from_mut(&mut found) as isize), 0);
        ReleaseDC(None, screen);
    }
    found
}

/// 列舉字型時的回呼：只要被叫到一次，就表示有這個名稱的字型。
unsafe extern "system" fn mark_found(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, found: LPARAM) -> i32 {
    // SAFETY：`found` 是 `is_installed` 傳進來的、指向它區域變數的指標，列舉期間有效。
    unsafe { *(found.0 as *mut bool) = true };
    // 回傳 0 表示不用再列下去。
    0
}

/// 系統預設的介面字型：訊息方塊用的那一個。查不到時是 `None`。
pub fn system_default_face() -> Option<String> {
    // 結構的大小遠小於 u32 的上限。
    let size = size_of::<NONCLIENTMETRICSW>() as u32;
    let mut metrics = NONCLIENTMETRICSW { cbSize: size, ..Default::default() };
    // SAFETY：`metrics` 是有效的可寫入位置，大小已經填在 cbSize。
    unsafe {
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            size,
            Some(std::ptr::from_mut(&mut metrics).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    let name = &metrics.lfMessageFont.lfFaceName;
    let length = name.iter().position(|&unit| unit == 0).unwrap_or(name.len());
    let face = String::from_utf16_lossy(&name[..length]);
    (!face.trim().is_empty()).then_some(face)
}

/// 介面文字要用的字型名稱。第一次呼叫時決定，之後都回傳同一個：
/// 程式執行到一半才裝上或移除字型的話，要重新啟動才會跟著變。
pub fn ui_font_face() -> &'static str {
    static FACE: OnceLock<String> = OnceLock::new();
    FACE.get_or_init(|| {
        let installed = is_installed(PREFERRED_FONT_FACE);
        // 想用的有安裝時不用問系統預設的是哪一個。
        let fallback = if installed { None } else { system_default_face() };
        choose_font_face(installed, fallback.as_deref()).to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一個不會有人取的字型名稱。
    const MADE_UP: &str = "ForgotShift No Such Font 0123";

    #[test]
    fn a_font_that_ships_with_windows_is_found() {
        assert!(is_installed("Segoe UI"));
        // 名稱不分大小寫。
        assert!(is_installed("segoe ui"));
    }

    #[test]
    fn a_made_up_font_name_is_not_found() {
        assert!(!is_installed(MADE_UP));
    }

    #[test]
    fn an_empty_or_overlong_name_is_not_found() {
        // 空的名稱在 Windows 的意思是「列出全部字型」，不能當成有安裝。
        assert!(!is_installed(""));
        assert!(!is_installed("   "));
        // 字型名稱最長 31 個字元，更長的不可能存在。
        assert!(!is_installed(&"A".repeat(32)));
        assert!(!is_installed(&"字".repeat(40)));
    }

    #[test]
    fn the_system_default_face_is_a_real_font() {
        let face = system_default_face().expect("查得到系統預設的介面字型");
        assert!(!face.trim().is_empty());
        assert!(is_installed(&face), "系統預設的介面字型「{face}」應該有安裝");
    }

    #[test]
    fn the_chosen_face_is_installed_and_does_not_change() {
        let face = ui_font_face();
        assert!(is_installed(face), "選到的字型「{face}」應該有安裝");
        assert_eq!(ui_font_face(), face);
        // 想用的那個有安裝時一定選它。
        if is_installed(PREFERRED_FONT_FACE) {
            assert_eq!(face, PREFERRED_FONT_FACE);
        }
    }
}
