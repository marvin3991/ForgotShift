//! 幾個常用的繪圖動作。

use forgotshift_overlay::design::Rgb;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    DC_BRUSH, DRAW_TEXT_FORMAT, DrawTextW, FillRect, FrameRect, GRADIENT_FILL_RECT_H, GRADIENT_RECT, GetStockObject,
    GradientFill, HBRUSH, HDC, HFONT, SelectObject, SetBkMode, SetDCBrushColor, SetTextColor, TRANSPARENT, TRIVERTEX,
};

pub fn color(rgb: Rgb) -> COLORREF {
    COLORREF(u32::from(rgb.r) | (u32::from(rgb.g) << 8) | (u32::from(rgb.b) << 16))
}

/// 把裝置內容自帶的筆刷設成指定顏色並取得它。不需要另外建立和釋放筆刷。
pub fn dc_brush(hdc: HDC, rgb: Rgb) -> HBRUSH {
    // SAFETY：`hdc` 是呼叫端正在使用的裝置內容；DC_BRUSH 是系統內建物件，不需要釋放。
    unsafe {
        SetDCBrushColor(hdc, color(rgb));
        HBRUSH(GetStockObject(DC_BRUSH).0)
    }
}

pub fn fill(hdc: HDC, rect: &RECT, rgb: Rgb) {
    let brush = dc_brush(hdc, rgb);
    // SAFETY：`hdc` 與 `rect` 在呼叫期間有效。
    unsafe { FillRect(hdc, rect, brush) };
}

/// 畫 1 像素寬的框線。
pub fn frame(hdc: HDC, rect: &RECT, rgb: Rgb) {
    let brush = dc_brush(hdc, rgb);
    // SAFETY：`hdc` 與 `rect` 在呼叫期間有效。
    unsafe { FrameRect(hdc, rect, brush) };
}

/// 由左到右的多段漸層。顏色少於兩個時只填第一個顏色。
pub fn gradient(hdc: HDC, rect: &RECT, colors: &[Rgb]) {
    let Some((&first, rest)) = colors.split_first() else { return };
    if rest.is_empty() || rect.right <= rect.left {
        fill(hdc, rect, first);
        return;
    }
    // TRIVERTEX 的顏色是 16 位元，高 8 位元放實際的顏色值。
    let vertex = |x: i32, y: i32, rgb: Rgb| TRIVERTEX {
        x,
        y,
        Red: u16::from(rgb.r) << 8,
        Green: u16::from(rgb.g) << 8,
        Blue: u16::from(rgb.b) << 8,
        Alpha: 0,
    };
    // 顏色的數量是個位數，轉成 i32 不會失真。
    let segments = rest.len() as i32;
    let width = rect.right - rect.left;
    let mut vertices = Vec::with_capacity(rest.len() * 2);
    let mut meshes = Vec::with_capacity(rest.len());
    for (index, pair) in colors.windows(2).enumerate() {
        let index = index as i32;
        let left = rect.left + width * index / segments;
        let right = rect.left + width * (index + 1) / segments;
        // 頂點的數量是個位數，轉成 u32 不會失真。
        let base = vertices.len() as u32;
        vertices.push(vertex(left, rect.top, pair[0]));
        vertices.push(vertex(right, rect.bottom, pair[1]));
        meshes.push(GRADIENT_RECT { UpperLeft: base, LowerRight: base + 1 });
    }
    // SAFETY：`meshes` 的每一項都指向 `vertices` 裡存在的頂點，兩個陣列在呼叫期間有效。
    unsafe {
        let _ = GradientFill(hdc, &vertices, meshes.as_ptr().cast(), meshes.len() as u32, GRADIENT_FILL_RECT_H);
    }
}

/// 用指定的字型和顏色畫文字，背景透明。
pub fn text(hdc: HDC, content: &str, rect: &RECT, rgb: Rgb, font: HFONT, format: DRAW_TEXT_FORMAT) {
    let mut units: Vec<u16> = content.encode_utf16().collect();
    if units.is_empty() {
        return;
    }
    let mut rect = *rect;
    // SAFETY：`hdc` 有效；`units` 與 `rect` 在呼叫期間有效；換回原本的字型後才離開。
    unsafe {
        let previous = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, color(rgb));
        DrawTextW(hdc, &mut units, &mut rect, format);
        SelectObject(hdc, previous);
    }
}
