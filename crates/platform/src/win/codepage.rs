//! 用 Windows 內建的字碼頁轉換 Big5，不另外帶對照表。

use windows::Win32::Globalization::{MB_ERR_INVALID_CHARS, MultiByteToWideChar};

/// 繁體中文 Big5 的 Windows 字碼頁編號
/// （<https://learn.microsoft.com/en-us/windows/win32/intl/code-page-identifiers>）。
const CODE_PAGE_BIG5: u32 = 950;

/// 把 Big5 位元組轉成字串。含有不合法的位元組時回傳 `None`，不猜。
pub fn decode_big5(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    // 長度超過 i32 的內容 Windows 不接受；造詞檔有大小上限，正常不會發生。
    i32::try_from(bytes.len()).ok()?;
    // SAFETY：`bytes` 是有效的切片；不給輸出緩衝區時只回傳需要的長度。
    let needed = unsafe { MultiByteToWideChar(CODE_PAGE_BIG5, MB_ERR_INVALID_CHARS, bytes, None) };
    let needed = usize::try_from(needed).ok().filter(|&needed| needed > 0)?;
    let mut wide = vec![0u16; needed];
    // SAFETY：輸出緩衝區的長度就是上一步回傳的長度。
    let written = unsafe { MultiByteToWideChar(CODE_PAGE_BIG5, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide)) };
    let written = usize::try_from(written).ok().filter(|&written| written > 0)?;
    String::from_utf16(wide.get(..written)?).ok()
}
