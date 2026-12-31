//! 提示框畫在上面的記憶體點陣圖。

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    HBITMAP, HDC, HGDIOBJ, SelectObject,
};

/// 每個像素的位元數：藍、綠、紅、不透明度各 8 位元。
const BITS_PER_PIXEL: u16 = 32;
/// 每個像素的位元組數。
const BYTES_PER_PIXEL: usize = 4;

/// 一張 32 位元的記憶體點陣圖，以及選用它的裝置內容。
pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl Surface {
    pub fn new(width: u32, height: u32) -> Option<Surface> {
        let signed_width = i32::try_from(width).ok().filter(|&width| width > 0)?;
        let signed_height = i32::try_from(height).ok().filter(|&height| height > 0)?;
        // SAFETY：傳入空值表示建立和螢幕相容的記憶體裝置內容。
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                // 結構的大小遠小於 u32 的上限。
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: signed_width,
                // 高度為負數表示第一列在最上面。
                biHeight: -signed_height,
                biPlanes: 1,
                biBitCount: BITS_PER_PIXEL,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY：`info` 描述一張完整的 32 位元點陣圖；`bits` 是有效的可寫入位置。
        let bitmap = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) };
        let bitmap = match bitmap {
            Ok(bitmap) if !bits.is_null() => bitmap,
            _ => {
                // SAFETY：`dc` 是上面建立、還沒刪除的裝置內容。
                let _ = unsafe { DeleteDC(dc) };
                return None;
            }
        };
        // SAFETY：`dc` 和 `bitmap` 都是上面建立的有效物件。
        let previous = unsafe { SelectObject(dc, bitmap.into()) };
        Some(Surface { dc, bitmap, previous, bits: bits.cast(), width, height })
    }

    pub fn dc(&self) -> HDC {
        self.dc
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// 點陣圖的內容，由上到下。
    pub fn pixels(&self) -> &[u8] {
        let len = self.width as usize * self.height as usize * BYTES_PER_PIXEL;
        // SAFETY：`bits` 指向 CreateDIBSection 配置的 width × height × 4 個位元組，
        // 在這個物件存在期間一直有效，而且只有擁有它的執行緒會寫入。
        unsafe { std::slice::from_raw_parts(self.bits, len) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY：依建立的相反順序釋放：先把原本的點陣圖選回去，再刪除自己建立的兩個物件。
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
