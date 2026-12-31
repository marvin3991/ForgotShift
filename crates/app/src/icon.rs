//! 程式圖示。
//!
//! 圖示檔放在 `assets/icon/`，由 `assets/icon/build_icons.py` 從向量圖 `forgotshift.svg` 做出來。
//! 建置時 `build.rs` 把兩個檔案放進 exe 的資源，執行時 `win/icons.rs` 依需要的大小載入。
//!
//! `build.rs` 也直接引用這個檔案（資源編號和檔案位置兩邊要一致），所以這裡不能用到其他模組或套件。

/// 正常狀態的圖示在 exe 裡的資源編號。檔案總管拿編號最小的圖示當作 exe 的圖示，所以它是 1。
pub const RESOURCE_NORMAL: u16 = 1;
/// 暫停狀態的圖示在 exe 裡的資源編號。
pub const RESOURCE_PAUSED: u16 = 2;

/// 正常狀態的圖示檔，位置相對於這個套件的資料夾（`crates/app`）。
pub const FILE_NORMAL: &str = "../../assets/icon/forgotshift.ico";
/// 暫停狀態的圖示檔，位置相對於這個套件的資料夾。
pub const FILE_PAUSED: &str = "../../assets/icon/forgotshift-paused.ico";

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// 圖示檔要包含的邊長（像素）。
    const REQUIRED_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
    /// 照原圖重畫簡化版的邊長：框線和箭頭對齊像素，形狀左右對稱。
    const REDRAWN_SIZES: [u32; 4] = [16, 20, 24, 32];
    /// 圖示檔的檔頭長度，以及每張圖在目錄裡佔的長度（位元組）。
    const HEADER_LENGTH: usize = 6;
    const ENTRY_LENGTH: usize = 16;
    /// 點陣圖資訊標頭（BITMAPINFOHEADER）的長度。
    const BITMAP_HEADER_LENGTH: usize = 40;
    /// PNG 檔開頭固定的 8 個位元組。
    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    /// 紅、綠、藍相差不到這個值就算灰色。暫停圖示用的灰相差最多 0x15，正常圖示的藍綠色相差超過 0x80。
    const GREY_SPREAD: u8 = 0x28;

    /// 圖示檔裡的一張圖。
    struct Picture {
        size: u32,
        bits_per_pixel: u16,
        data: Vec<u8>,
    }

    /// 一個像素：紅、綠、藍、不透明度。
    type Pixel = [u8; 4];

    fn number(bytes: &[u8], at: usize, length: usize) -> usize {
        bytes[at..at + length].iter().rev().fold(0, |value, &byte| (value << 8) | usize::from(byte))
    }

    fn pictures(file: &str) -> Vec<Picture> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("讀不到 {}：{error}", path.display()));
        assert_eq!(number(&bytes, 0, 2), 0, "檔頭的保留欄位要是 0");
        assert_eq!(number(&bytes, 2, 2), 1, "類型 1 是圖示");
        (0..number(&bytes, 4, 2))
            .map(|index| {
                let entry = HEADER_LENGTH + index * ENTRY_LENGTH;
                let (width, height) = (bytes[entry], bytes[entry + 1]);
                assert_eq!(width, height, "每張圖都是正方形");
                let (length, offset) = (number(&bytes, entry + 8, 4), number(&bytes, entry + 12, 4));
                Picture {
                    // 邊長只有一個位元組，256 寫成 0。
                    size: if width == 0 { 256 } else { u32::from(width) },
                    // 這個欄位只有兩個位元組。
                    bits_per_pixel: number(&bytes, entry + 6, 2) as u16,
                    data: bytes[offset..offset + length].to_vec(),
                }
            })
            .collect()
    }

    /// 點陣圖格式的圖：由上到下、由左到右的像素。PNG 格式的圖回傳 `None`。
    fn pixels(picture: &Picture) -> Option<Vec<Pixel>> {
        if picture.data.starts_with(&PNG_SIGNATURE) {
            return None;
        }
        let side = picture.size as usize;
        assert_eq!(number(&picture.data, 0, 4), BITMAP_HEADER_LENGTH);
        assert_eq!(number(&picture.data, 4, 4), side);
        assert_eq!(number(&picture.data, 8, 4), side * 2, "高度是兩倍，因為後面還接著一張遮罩");
        assert_eq!(number(&picture.data, 14, 2), 32);
        let rows = picture.data[BITMAP_HEADER_LENGTH..BITMAP_HEADER_LENGTH + side * side * 4].chunks(side * 4);
        // 檔案裡第一列是最下面那一列；每個像素的順序是藍、綠、紅、不透明度。
        Some(rows.rev().flat_map(|row| row.chunks(4).map(|p| [p[2], p[1], p[0], p[3]])).collect())
    }

    fn spread(pixel: Pixel) -> u8 {
        let colours = &pixel[..3];
        colours.iter().max().unwrap() - colours.iter().min().unwrap()
    }

    #[test]
    fn both_files_hold_every_size_the_specification_lists() {
        for file in [FILE_NORMAL, FILE_PAUSED] {
            let found = pictures(file);
            assert_eq!(found.iter().map(|picture| picture.size).collect::<Vec<_>>(), REQUIRED_SIZES, "{file}");
            for picture in &found {
                assert_eq!(picture.bits_per_pixel, 32, "{file} 的 {} 像素", picture.size);
                assert!(!picture.data.is_empty());
            }
        }
    }

    #[test]
    fn corners_are_clear_and_the_middle_is_solid() {
        for file in [FILE_NORMAL, FILE_PAUSED] {
            for picture in pictures(file) {
                let Some(pixels) = pixels(&picture) else { continue };
                let side = picture.size as usize;
                let alpha = |x: usize, y: usize| pixels[y * side + x][3];
                for (x, y) in [(0, 0), (side - 1, 0), (0, side - 1), (side - 1, side - 1)] {
                    assert!(alpha(x, y) < 128, "{file} 的 {side} 像素：角落要是圓角，大半透明");
                }
                assert_eq!(alpha(side / 2, side / 2), 255, "{file} 的 {side} 像素：中間要不透明");
                assert_eq!(alpha(side / 2, side / 8), 255, "{file} 的 {side} 像素：上方中間在鍵帽裡");
            }
        }
    }

    #[test]
    fn the_paused_pictures_are_grey_and_the_normal_ones_are_not() {
        for (normal, paused) in pictures(FILE_NORMAL).iter().zip(&pictures(FILE_PAUSED)) {
            let (Some(normal), Some(paused)) = (pixels(normal), pixels(paused)) else { continue };
            let solid = |pixels: &[Pixel]| pixels.iter().copied().filter(|pixel| pixel[3] == 255).collect::<Vec<_>>();
            let (normal_solid, paused_solid) = (solid(&normal), solid(&paused));
            assert!(paused_solid.iter().all(|&pixel| spread(pixel) < GREY_SPREAD), "暫停的圖示只有灰階");
            assert!(normal_solid.iter().any(|&pixel| spread(pixel) > GREY_SPREAD * 2), "正常的圖示有藍綠色");
            let differing = normal.iter().zip(&paused).filter(|(a, b)| a != b).count();
            assert!(differing > normal.len() / 2, "只有 {differing} 個像素不同，暫停時看不出差別");
        }
    }

    #[test]
    fn the_redrawn_sizes_are_symmetric_left_to_right() {
        for file in [FILE_NORMAL, FILE_PAUSED] {
            for picture in pictures(file).iter().filter(|picture| REDRAWN_SIZES.contains(&picture.size)) {
                let pixels = pixels(picture).expect("重畫的尺寸都是點陣圖格式");
                let side = picture.size as usize;
                for y in 0..side {
                    for x in 0..side / 2 {
                        let (left, right) = (pixels[y * side + x][3], pixels[y * side + side - 1 - x][3]);
                        assert_eq!(left, right, "{file} 的 {side} 像素：第 {y} 列第 {x} 個像素左右不對稱");
                    }
                }
            }
        }
    }

    #[test]
    fn the_largest_picture_is_stored_as_png() {
        for file in [FILE_NORMAL, FILE_PAUSED] {
            let largest = pictures(file).pop().expect("圖示檔不是空的");
            assert_eq!(largest.size, 256);
            assert!(largest.data.starts_with(&PNG_SIGNATURE), "{file}：256 像素那張用 PNG 存，檔案才不會太大");
        }
    }
}
