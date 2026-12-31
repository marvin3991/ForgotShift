//! 設定視窗的顏色與尺寸。
//!
//! 設計時只定了提示框的色碼。設定視窗沿用同一組底色、文字色與強調色，
//! 其餘幾個（側欄、輸入框、框線、選取列）是實作時依同一色系決定的。
//! 尺寸的單位是 96 DPI 下的像素，實際使用時乘上螢幕的縮放比例。

use forgotshift_overlay::design::{self, Rgb};

/// 視窗底色，和提示框相同。
pub const BACKGROUND: Rgb = design::HINT_BACKGROUND;
/// 左側分頁欄的底色，比視窗底色再暗一點。
pub const PANEL: Rgb = Rgb::hex(0x0A141C);
/// 輸入框、清單、次要按鈕的底色。
pub const FIELD: Rgb = Rgb::hex(0x152733);
/// 輸入框與按鈕的框線。
pub const BORDER: Rgb = Rgb::hex(0x2B4352);
/// 清單裡被選取的那一列，以及按下去的次要按鈕。
pub const SELECTED: Rgb = Rgb::hex(0x1D4A55);
/// 主要文字。
pub const TEXT: Rgb = design::TEXT_PRIMARY;
/// 說明用的次要文字。
pub const TEXT_DIM: Rgb = design::TEXT_SECONDARY;
/// 強調色：連結、勾選框、目前的分頁。
pub const ACCENT: Rgb = design::HINT_INSTRUCTION;
/// 需要使用者注意的訊息。
pub const WARN: Rgb = design::WARN_TITLE;
/// 不能操作的控制項的文字。
pub const DISABLED_TEXT: Rgb = Rgb::hex(0x5C6F7A);
/// 主按鈕的漸層與文字，和提示框的主按鈕相同。
pub const PRIMARY_GRADIENT: [Rgb; 3] = design::PRIMARY_BUTTON_GRADIENT;
pub const PRIMARY_TEXT: Rgb = design::PRIMARY_BUTTON_TEXT;
/// 視窗頂端的漸層色條，和提示框的框線同一組顏色。
pub const STRIP_GRADIENT: [Rgb; 4] = design::HINT_GRADIENT;

/// 視窗頂端漸層色條的高度。
pub const STRIP_HEIGHT: i32 = 3;
/// 一般文字的字高。
pub const BODY_FONT_SIZE: i32 = 15;
/// 說明文字的字高。
pub const SMALL_FONT_SIZE: i32 = 13;
/// 每一頁標題的字高。
pub const TITLE_FONT_SIZE: i32 = 21;
/// 等寬字的字高（第三方授權的內文）。元件表每列 120 個字，用 13 才能在視窗裡排成一行不折行。
pub const MONO_FONT_SIZE: i32 = 13;
/// 清單每一列的高度。
pub const LIST_ROW_HEIGHT: i32 = 24;
/// 勾選框方塊的邊長。
pub const CHECK_BOX_SIZE: i32 = 18;
/// 勾選框方塊和文字之間的距離。
pub const CHECK_GAP: i32 = 10;
/// 輸入框的文字和框線之間的距離（左右、上下）。
pub const FIELD_PADDING: (i32, i32) = (7, 5);
/// 清單與分頁按鈕的文字左邊留白。
pub const ROW_PADDING: i32 = 8;
/// 分頁按鈕的文字左邊留白。
pub const NAV_PADDING: i32 = 20;
/// 目前分頁左側強調色條的寬度。
pub const NAV_BAR_WIDTH: i32 = 3;

/// 介面文字的字型。Windows 10 與 11 的繁體中文版都內建。
pub const FONT_FACE: &str = "Microsoft JhengHei UI";
/// 等寬字型，用在全英文的第三方授權內文。
pub const MONO_FONT_FACE: &str = "Consolas";
/// 勾選記號用的字型。
pub const SYMBOL_FONT_FACE: &str = "Segoe UI Symbol";
/// 勾選記號（U+2713）。
pub const CHECK_MARK: &str = "\u{2713}";
