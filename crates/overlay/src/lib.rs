//! 提示框。
//!
//! - [`design`]：色碼、動態效果的節奏、錐形漸層圖、擺放位置的計算。和作業系統無關，可以單獨測試。
//! - Windows 的部分用 Direct2D 畫在一個不取得焦點的分層視窗上。

pub mod design;

#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::{Bitmap, Overlay, render_offscreen, ui_font_face};

use forgotshift_state::OverlayTarget;

/// 提示框要顯示的內容，每一種對應一個狀態。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Content {
    /// 提示中：青綠框，顯示中文預覽。
    Hint { preview: String },
    /// 已擋下：琥珀框，顯示中文、原文和兩個按鈕。
    Blocked { preview: String, original: String },
    /// 已轉換：青綠框，顯示「已轉成中文」和還原鍵。`hotkey` 是還原快捷鍵的名稱，沒有就留空。
    Converted { hotkey: String },
    /// 一行短訊息，例如「請自己切到中文」。
    Notice { text: String },
}

/// 提示框上可以點的一塊區域（座標以提示框視窗左上角為原點，實體像素）。
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HitArea {
    pub target: OverlayTarget,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl HitArea {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}
