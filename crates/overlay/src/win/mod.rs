//! Windows 的實作：Direct2D 畫在記憶體點陣圖上，再交給分層視窗顯示。

mod font;
mod paint;
mod surface;
mod window;

pub use font::ui_font_face;
pub use window::Overlay;

use crate::Content;
use paint::{Painter, Scene};
use surface::Surface;

/// 一張畫好的圖：由上到下、每個像素 4 個位元組（藍、綠、紅、不透明度），顏色已經乘過不透明度。
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// 不開視窗，把提示框畫成一張圖。用來檢查外觀，也用來在沒有桌面的環境確認畫得出來。
///
/// `scale` 是螢幕縮放比例（1.0 等於 100%），`elapsed_ms` 是動畫進行到第幾毫秒。
pub fn render_offscreen(content: &Content, scale: f32, elapsed_ms: u64) -> Option<Bitmap> {
    let painter = Painter::new().ok()?;
    let scene = Scene::compose(&painter, content, scale).ok()?;
    let surface = Surface::new(scene.width, scene.height)?;
    painter.draw(&scene, &surface, Some(elapsed_ms)).ok()?;
    Some(Bitmap { width: scene.width, height: scene.height, pixels: surface.pixels().to_vec() })
}
