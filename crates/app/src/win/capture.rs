//! 把本程式自己的表單畫成圖檔，用來檢查版面。只有開發時用的 `--render` 會用到。
//!
//! 視窗不需要顯示在螢幕上：直接要求表單和每個控制項把自己畫到記憶體裡的點陣圖。
//! 只處理本程式建立的視窗，不會擷取螢幕或其他程式的畫面。

use std::io::{self, Write};
use std::path::Path;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GdiFlush, MapWindowPoints, SelectObject, SetViewportOrgEx,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_CHILD, GW_HWNDNEXT, GWL_STYLE, GetClientRect, GetWindow, GetWindowLongW, GetWindowRect, PRF_CLIENT,
    PRF_ERASEBKGND, PRF_NONCLIENT, SendMessageW, WM_PRINT, WM_PRINTCLIENT, WS_VISIBLE,
};

use super::util::{lparam, wparam};

/// BMP 檔頭的長度：檔案檔頭 14 位元組加上資訊檔頭 40 位元組（BMP 格式的定義）。
const BMP_HEADER_BYTES: u32 = 14 + 40;
/// 每個像素存 3 個位元組（藍、綠、紅）。
const BYTES_PER_PIXEL: usize = 3;

fn io_error(text: &str) -> io::Error {
    io::Error::other(text.to_owned())
}

/// 把表單的內容區畫出來，回傳寬、高和由上到下的 `0x00RRGGBB` 像素。
fn render(form: HWND) -> io::Result<(usize, usize, Vec<u32>)> {
    let mut client = RECT::default();
    // SAFETY：`client` 是有效的可寫入位置。
    unsafe { GetClientRect(form, &mut client) }.map_err(|_| io_error("讀不到視窗大小"))?;
    let (width, height) = (client.right, client.bottom);
    if width <= 0 || height <= 0 {
        return Err(io_error("視窗沒有內容區"));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            // 結構的大小遠小於 u32 的上限。
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // 高度給負值表示第一列在最上面。
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // 寬高已經確認是正數。
    let count = width.unsigned_abs() as usize * height.unsigned_abs() as usize;
    // SAFETY：建立記憶體裡的裝置內容和點陣圖，畫完後讀出像素，最後全部釋放。
    // `bits` 指向系統配置的 `count` 個 32 位元像素，在點陣圖刪除前有效。
    unsafe {
        let hdc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(hdc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(hdc);
            return Err(io_error("無法建立點陣圖"));
        };
        let previous = SelectObject(hdc, bitmap.into());
        // PRF_ 開頭的常數都是小的正數，轉成 isize 不會失真。
        SendMessageW(form, WM_PRINTCLIENT, wparam(hdc.0 as usize), lparam(PRF_CLIENT as isize));
        let child_flags = (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize;
        let mut child = GetWindow(form, GW_CHILD).unwrap_or_default();
        while !child.is_invalid() {
            // 樣式是位元旗標，照位元轉成 u32。
            if GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 {
                let mut rect = RECT::default();
                if GetWindowRect(child, &mut rect).is_ok() {
                    let mut corner = [POINT { x: rect.left, y: rect.top }];
                    MapWindowPoints(None, Some(form), &mut corner);
                    let _ = SetViewportOrgEx(hdc, corner[0].x, corner[0].y, None);
                    SendMessageW(child, WM_PRINT, wparam(hdc.0 as usize), lparam(child_flags));
                    let _ = SetViewportOrgEx(hdc, 0, 0, None);
                }
            }
            child = GetWindow(child, GW_HWNDNEXT).unwrap_or_default();
        }
        let _ = GdiFlush();
        let pixels =
            if bits.is_null() { Vec::new() } else { std::slice::from_raw_parts(bits.cast::<u32>(), count).to_vec() };
        SelectObject(hdc, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(hdc);
        if pixels.is_empty() {
            return Err(io_error("點陣圖沒有內容"));
        }
        Ok((width.unsigned_abs() as usize, height.unsigned_abs() as usize, pixels))
    }
}

/// 把表單畫成 24 位元的 BMP 檔。
pub fn save(form: HWND, path: &Path) -> io::Result<()> {
    let (width, height, pixels) = render(form)?;
    // BMP 的每一列要補到 4 位元組的倍數。
    let row_bytes = (width * BYTES_PER_PIXEL).div_ceil(4) * 4;
    let image_bytes = u32::try_from(row_bytes * height).map_err(|_| io_error("圖太大"))?;
    let mut file = Vec::with_capacity(BMP_HEADER_BYTES as usize + image_bytes as usize);
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&(BMP_HEADER_BYTES + image_bytes).to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(&BMP_HEADER_BYTES.to_le_bytes());
    // 資訊檔頭：長度 40、寬、高（正數表示由下到上）、1 個色板、每像素 24 位元、不壓縮。
    file.extend_from_slice(&40u32.to_le_bytes());
    file.extend_from_slice(&(width as u32).to_le_bytes());
    file.extend_from_slice(&(height as u32).to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&24u16.to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(&image_bytes.to_le_bytes());
    file.extend_from_slice(&[0; 16]);
    for row in pixels.chunks_exact(width).rev() {
        let start = file.len();
        for pixel in row {
            file.extend_from_slice(&pixel.to_le_bytes()[..BYTES_PER_PIXEL]);
        }
        file.resize(start + row_bytes, 0);
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::File::create(path)?.write_all(&file)
}
