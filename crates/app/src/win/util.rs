//! 幾個到處用到的小工具：字串轉換、縮放比例的換算。

use windows::Win32::Foundation::{LPARAM, WPARAM};

/// 100% 縮放時的螢幕解析度（Windows 的定義）。
pub const BASE_DPI: i32 = 96;

/// 轉成 Windows 要的 UTF-16 字串，結尾補 0。
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 從 UTF-16 緩衝區取出字串，到第一個 0 為止。不合法的片段換成替代字元。
pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// 把 96 DPI 下的長度換成目前解析度的像素，四捨五入。
pub fn scale(length: i32, dpi: i32) -> i32 {
    (length * dpi + BASE_DPI / 2).div_euclid(BASE_DPI)
}

/// 訊息參數的低 16 位元。
pub fn low_word(value: usize) -> u16 {
    (value & 0xFFFF) as u16
}

/// 訊息參數的第 16 到 31 位元。
pub fn high_word(value: usize) -> u16 {
    ((value >> 16) & 0xFFFF) as u16
}

pub fn wparam(value: usize) -> Option<WPARAM> {
    Some(WPARAM(value))
}

pub fn lparam(value: isize) -> Option<LPARAM> {
    Some(LPARAM(value))
}
