//! 提示框的設計數值與計算。
//!
//! 色碼和動態效果的節奏是設計時定的；尺寸是實作時決定的，單位是 96 DPI 下的像素，
//! 實際繪製時乘上螢幕的縮放比例。

use forgotshift_hook::ScreenRect;

/// 一個不透明的顏色。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// 從 `0xRRGGBB` 建立。
    pub const fn hex(value: u32) -> Rgb {
        // 各取 8 位元，轉成 u8 不會失真。
        Rgb { r: (value >> 16) as u8, g: (value >> 8) as u8, b: value as u8 }
    }

    /// 兩個顏色之間的內插。`t` 為 0 是 `self`，1 是 `other`。
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let channel = |from: u8, to: u8| {
            // 結果一定落在 0 到 255 之間。
            (f32::from(from) + (f32::from(to) - f32::from(from)) * t).round() as u8
        };
        Rgb { r: channel(self.r, other.r), g: channel(self.g, other.g), b: channel(self.b, other.b) }
    }
}

// ── 色碼 ──

/// 提示底色。
pub const HINT_BACKGROUND: Rgb = Rgb::hex(0x0E1A24);
/// 提示漸層。
pub const HINT_GRADIENT: [Rgb; 4] = [Rgb::hex(0x2C6FD1), Rgb::hex(0x1C8FB5), Rgb::hex(0x35C7B5), Rgb::hex(0x9AF2CF)];
/// 警告底色。
pub const WARN_BACKGROUND: Rgb = Rgb::hex(0x1E1710);
/// 警告漸層。
pub const WARN_GRADIENT: [Rgb; 4] = [Rgb::hex(0xB83A2E), Rgb::hex(0xD9572B), Rgb::hex(0xF0A53A), Rgb::hex(0xFFE09A)];
/// 主按鈕漸層。
pub const PRIMARY_BUTTON_GRADIENT: [Rgb; 3] = [Rgb::hex(0x3FB6D6), Rgb::hex(0x35C7B5), Rgb::hex(0x9AF2CF)];
/// 主按鈕文字。
pub const PRIMARY_BUTTON_TEXT: Rgb = Rgb::hex(0x06231F);
/// 次按鈕底色。框線用警告漸層。
pub const SECONDARY_BUTTON_BACKGROUND: Rgb = Rgb::hex(0x2A2118);
/// 主要文字，也是次按鈕的文字。
pub const TEXT_PRIMARY: Rgb = Rgb::hex(0xF2F6F8);
/// 次要文字。
pub const TEXT_SECONDARY: Rgb = Rgb::hex(0x9FB4C0);
/// 提示的操作說明。
pub const HINT_INSTRUCTION: Rgb = Rgb::hex(0x5FDCC6);
/// 警告標題。
pub const WARN_TITLE: Rgb = Rgb::hex(0xF6B95C);

// ── 動態效果 ──

/// 框線漸層轉一圈的時間。
pub const BORDER_TURN_MS: u64 = 3_600;
/// 主按鈕的漸層流過一次的時間。
pub const BUTTON_FLOW_MS: u64 = 2_400;
/// 外圍微光每次明暗變化的時間。一明一暗是兩次變化。
pub const GLOW_CHANGE_MS: u64 = 1_800;
/// 微光最暗時的亮度，相對於最亮時。設計只要求「緩慢明暗」，這個比例是實作時決定的。
pub const GLOW_MIN_LEVEL: f32 = 0.45;
/// 兩個畫面的間隔。約每秒 30 個畫面：框線每個畫面轉 3.3 度，看起來連續，又不會一直佔用處理器。
pub const FRAME_INTERVAL_MS: u32 = 33;

/// 框線漸層目前轉到幾度（0 到 360）。
pub fn border_angle_degrees(elapsed_ms: u64) -> f32 {
    // 取餘數之後小於一圈的毫秒數，轉成 f32 不會失真。
    (elapsed_ms % BORDER_TURN_MS) as f32 / BORDER_TURN_MS as f32 * 360.0
}

/// 主按鈕的漸層目前流到哪裡（0 到 1，1 等於流過一個按鈕的寬度）。
pub fn button_flow_fraction(elapsed_ms: u64) -> f32 {
    (elapsed_ms % BUTTON_FLOW_MS) as f32 / BUTTON_FLOW_MS as f32
}

/// 外圍微光目前的亮度（[`GLOW_MIN_LEVEL`] 到 1）。從最亮開始，平滑地變暗再變亮。
pub fn glow_level(elapsed_ms: u64) -> f32 {
    let period = GLOW_CHANGE_MS * 2;
    let phase = (elapsed_ms % period) as f32 / period as f32;
    let wave = (phase * std::f32::consts::TAU).cos() * 0.5 + 0.5;
    GLOW_MIN_LEVEL + (1.0 - GLOW_MIN_LEVEL) * wave
}

// ── 字型 ──

/// 介面文字想用的字型：微軟正黑體 UI。Windows 10 與 11 都內建。設定視窗和提示框都用它。
pub const PREFERRED_FONT_FACE: &str = "Microsoft JhengHei UI";

/// 決定介面文字用哪個字型。
///
/// 想用的那個有安裝就用它。沒有的話用系統預設的介面字型（`system_default`）。
/// 連系統預設的都查不到、或是空的，就仍然回傳想用的那個，讓 Windows 自己找替代：
/// 這和加上這個判斷之前的行為相同。
pub fn choose_font_face(preferred_installed: bool, system_default: Option<&str>) -> &str {
    if preferred_installed {
        return PREFERRED_FONT_FACE;
    }
    match system_default.map(str::trim) {
        Some(face) if !face.is_empty() => face,
        _ => PREFERRED_FONT_FACE,
    }
}

// ── 淡入淡出 ──

/// 提示框從完全透明淡入到完全不透明的時間。
///
/// 取自微軟對 Windows 進場動畫建議的時間（167 毫秒）：
/// <https://learn.microsoft.com/windows/apps/design/signature-experiences/motion>
pub const FADE_IN_MS: u64 = 167;
/// 提示框從完全不透明淡出到完全透明的時間。出處同上（退場動畫也是 167 毫秒）。
pub const FADE_OUT_MS: u64 = 167;
/// 淡入淡出期間兩個畫面的間隔。約每秒 60 個畫面：167 毫秒裡有 10 個左右，每個畫面只變化一成，看不出階梯。
pub const FADE_FRAME_INTERVAL_MS: u32 = 16;

/// 把不透明度（0 到 1）換成視窗用的 0 到 255。超出範圍的值會被壓回範圍內。
pub fn opacity_byte(level: f32) -> u8 {
    // 壓到 0 到 1 之後乘 255、四捨五入，結果一定在 u8 的範圍內。
    (level.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// 提示框整體不透明度的一次變化：從 `from` 開始，等速變到完全不透明或完全透明。
///
/// 速度固定是「整段路程花 [`FADE_IN_MS`] 或 [`FADE_OUT_MS`]」，所以從半透明開始的只花一部分時間，
/// 淡出途中改成淡入也不會跳一下。`since_ms` 和查詢用的時間是同一個起點算起的毫秒數。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fade {
    In { from: f32, since_ms: u64 },
    Out { from: f32, since_ms: u64 },
}

impl Fade {
    /// 這個時間點的不透明度（0 到 1）。
    pub fn level(self, now_ms: u64) -> f32 {
        match self {
            Fade::In { from, since_ms } => (from + travelled(now_ms, since_ms, FADE_IN_MS)).min(1.0),
            Fade::Out { from, since_ms } => (from - travelled(now_ms, since_ms, FADE_OUT_MS)).max(0.0),
        }
    }

    /// 是不是已經變到終點了。
    fn finished(self, now_ms: u64) -> bool {
        match self {
            Fade::In { .. } => self.level(now_ms) >= 1.0,
            Fade::Out { .. } => self.level(now_ms) <= 0.0,
        }
    }
}

/// 從 `since_ms` 到 `now_ms` 走了整段路程的幾分之幾。整段路程（0 到 1）要花 `full_ms`。
fn travelled(now_ms: u64, since_ms: u64, full_ms: u64) -> f32 {
    // 時間比開始還早時當成還沒開始。毫秒數轉成 f32 會失去一點精確度，但結果反正會被壓在 0 到 1 之間。
    now_ms.saturating_sub(since_ms) as f32 / full_ms as f32
}

/// 要求隱藏之後該做什麼。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Leave {
    /// 本來就沒有顯示，或已經在淡出：什麼都不用做。
    Nothing,
    /// 開始淡出：畫面要繼續畫到淡完，但從這一刻起當成已經消失。
    FadingOut,
    /// 直接從畫面上拿掉。
    Gone,
}

/// 每個畫面該做什麼。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tick {
    /// 照常畫。
    Draw,
    /// 剛淡入完：照常畫，之後不用再趕淡入淡出的節奏。
    FadedIn,
    /// 剛淡出完：從畫面上拿掉。
    FadedOut,
}

/// 提示框在畫面上的狀態：在不在螢幕上、是不是正在淡入或淡出。
///
/// 只記狀態、不碰視窗，所以可以單獨測試。所有時間都是同一個起點算起的毫秒數。
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Visibility {
    on_screen: bool,
    fade: Option<Fade>,
}

impl Visibility {
    /// 要顯示（或更新內容）。回傳視窗是不是原本不在螢幕上、需要叫出來。
    ///
    /// `animated` 是現在要不要播放動畫；不播放時直接完整顯示。
    pub fn show(&mut self, now_ms: u64, animated: bool) -> bool {
        let first = !self.on_screen;
        self.fade = match self.fade {
            _ if !animated => None,
            // 全新的一次顯示：從完全透明淡入。
            _ if first => Some(Fade::In { from: 0.0, since_ms: now_ms }),
            // 淡出途中又要顯示：從當下的不透明度接著淡入。
            Some(leaving @ Fade::Out { .. }) => Some(Fade::In { from: leaving.level(now_ms), since_ms: now_ms }),
            // 淡入途中或已經完整顯示：只是更新內容，不動。
            unchanged => unchanged,
        };
        self.on_screen = true;
        first
    }

    /// 要隱藏。`animated` 是現在要不要播放動畫；不播放時直接拿掉。
    pub fn hide(&mut self, now_ms: u64, animated: bool) -> Leave {
        if !self.on_screen {
            return Leave::Nothing;
        }
        if !animated {
            *self = Visibility::default();
            return Leave::Gone;
        }
        if !self.interactive() {
            // 已經在淡出：讓它照原本的時間淡完。
            return Leave::Nothing;
        }
        self.fade = Some(Fade::Out { from: self.opacity(now_ms), since_ms: now_ms });
        Leave::FadingOut
    }

    /// 到了下一個畫面。
    pub fn tick(&mut self, now_ms: u64) -> Tick {
        match self.fade {
            Some(fade @ Fade::In { .. }) if fade.finished(now_ms) => {
                self.fade = None;
                Tick::FadedIn
            }
            Some(fade @ Fade::Out { .. }) if fade.finished(now_ms) => {
                *self = Visibility::default();
                Tick::FadedOut
            }
            _ => Tick::Draw,
        }
    }

    /// 不淡了，直接到終點：淡入中的變成完整顯示，淡出中的當成已經拿掉。回傳之後還在不在螢幕上。
    ///
    /// 計時器建不起來時用：沒有計時器就沒有下一個畫面，不能讓提示框停在半透明。
    pub fn skip_fade(&mut self) -> bool {
        if self.interactive() {
            self.fade = None;
        } else {
            *self = Visibility::default();
        }
        self.on_screen
    }

    /// 這個時間點的不透明度（0 到 1）。
    pub fn opacity(&self, now_ms: u64) -> f32 {
        self.fade.map_or(1.0, |fade| fade.level(now_ms))
    }

    /// 視窗在不在螢幕上（淡出途中也算）。
    pub fn on_screen(&self) -> bool {
        self.on_screen
    }

    /// 使用者能不能操作：在螢幕上，而且不是正在淡出。
    pub fn interactive(&self) -> bool {
        self.on_screen && !matches!(self.fade, Some(Fade::Out { .. }))
    }

    /// 是不是正在淡入或淡出。
    pub fn fading(&self) -> bool {
        self.fade.is_some()
    }
}

/// 繞一圈的顏色：依序經過 `colors`，再原路走回第一個顏色，所以頭尾相接沒有斷點。
///
/// `fraction` 是繞了幾圈，只看小數部分。
pub fn cyclic_color(colors: &[Rgb], fraction: f32) -> Rgb {
    let Some((&first, rest)) = colors.split_first() else { return Rgb::hex(0) };
    if rest.is_empty() {
        return first;
    }
    let fraction = fraction.rem_euclid(1.0);
    // 前半圈從第一個走到最後一個，後半圈走回來。
    let along = if fraction <= 0.5 { fraction * 2.0 } else { (1.0 - fraction) * 2.0 };
    let segments = rest.len() as f32;
    let position = along * segments;
    // position 介於 0 和段數之間。
    let index = (position.floor() as usize).min(rest.len() - 1);
    colors[index].mix(colors[index + 1], position - index as f32)
}

/// 預先畫好的錐形漸層圖：正方形，顏色隨著繞中心的角度變化。
///
/// Direct2D 沒有錐形漸層筆刷，所以先算好這張圖，繪製時只旋轉它。
/// 回傳 `size × size` 個像素，每個像素是不透明的 `0xAARRGGBB`。
pub fn conic_pixels(size: u32, colors: &[Rgb]) -> Vec<u32> {
    let center = (size as f32 - 1.0) / 2.0;
    let mut pixels = Vec::with_capacity((size as usize).pow(2));
    for y in 0..size {
        for x in 0..size {
            let angle = (y as f32 - center).atan2(x as f32 - center);
            let color = cyclic_color(colors, angle / std::f32::consts::TAU);
            pixels.push(0xFF00_0000 | u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b));
        }
    }
    pixels
}

// ── 尺寸（96 DPI 下的像素） ──

/// 錐形漸層圖的邊長。旋轉後會放大到蓋住整個提示框，漸層很平滑，不需要更大。
pub const CONIC_BITMAP_SIZE: u32 = 256;
/// 提示框四周留給微光的空間。
pub const GLOW_MARGIN: f32 = 12.0;
/// 漸層框線的粗細。參考圖大約 3 像素。
pub const BORDER_WIDTH: f32 = 2.5;
/// 外框的圓角半徑。
pub const CORNER_RADIUS: f32 = 14.0;
/// 內容和框線之間的左右、上下留白。
pub const PADDING_X: f32 = 18.0;
pub const PADDING_Y: f32 = 12.0;
/// 兩行文字之間的距離。
pub const LINE_GAP: f32 = 5.0;
/// 文字和按鈕之間的距離。
pub const BUTTON_ROW_GAP: f32 = 11.0;
/// 兩個按鈕之間的距離。
pub const BUTTON_GAP: f32 = 10.0;
/// 按鈕內部的左右、上下留白。
pub const BUTTON_PADDING_X: f32 = 14.0;
pub const BUTTON_PADDING_Y: f32 = 6.0;
/// 按鈕的圓角半徑。
pub const BUTTON_RADIUS: f32 = 8.0;
/// 次按鈕框線的粗細。
pub const BUTTON_BORDER_WIDTH: f32 = 1.5;
/// 中文預覽的字級。
pub const PREVIEW_FONT_SIZE: f32 = 19.0;
/// 說明、標題、原文、按鈕的字級。
pub const SMALL_FONT_SIZE: f32 = 13.0;
/// 提示框和輸入行之間的距離。
pub const ANCHOR_GAP: f32 = 8.0;
/// 微光由幾圈逐漸變淡的線疊成。
pub const GLOW_RINGS: u32 = 6;
/// 最靠近框線那一圈微光的不透明度。
pub const GLOW_OPACITY: f32 = 0.22;

/// 預覽和原文最多顯示幾個字。更長時只顯示結尾，因為使用者正在打的是結尾。
pub const MAX_VISIBLE_CHARS: usize = 28;

/// 只保留結尾的 `max_chars` 個字，前面被省略時以「…」開頭。
pub fn tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars || max_chars == 0 {
        return text.to_owned();
    }
    let keep = max_chars - 1;
    let skipped = count - keep;
    std::iter::once('…').chain(text.chars().skip(skipped)).collect()
}

/// 決定提示框視窗的左上角。
///
/// 預設放在輸入行上方，和輸入行的左邊對齊；上方放不下就放下方；
/// 最後一律推回工作區裡面。`gap` 是視窗和輸入行之間要留的距離。
pub fn place(anchor: ScreenRect, width: i32, height: i32, work: ScreenRect, gap: i32) -> (i32, i32) {
    let above = anchor.top - gap - height;
    let below = anchor.bottom + gap;
    let y = if above >= work.top { above } else { below };
    // 工作區比視窗小時，寧可對齊左上角，讓內容的開頭看得到。
    let x = anchor.left.min(work.right - width).max(work.left);
    let y = y.min(work.bottom - height).max(work.top);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: ScreenRect = ScreenRect { left: 0, top: 0, right: 1920, bottom: 1040 };

    fn caret(left: i32, top: i32) -> ScreenRect {
        ScreenRect { left, top, right: left + 1, bottom: top + 20 }
    }

    #[test]
    fn hex_colors_split_into_channels() {
        assert_eq!(Rgb::hex(0x2C6FD1), Rgb { r: 0x2C, g: 0x6F, b: 0xD1 });
        assert_eq!(HINT_BACKGROUND, Rgb { r: 0x0E, g: 0x1A, b: 0x24 });
    }

    #[test]
    fn mixing_reaches_both_ends_and_the_middle() {
        let black = Rgb::hex(0x000000);
        let white = Rgb::hex(0xFFFFFF);
        assert_eq!(black.mix(white, 0.0), black);
        assert_eq!(black.mix(white, 1.0), white);
        assert_eq!(black.mix(white, 0.5), Rgb::hex(0x808080));
        // 超出範圍的比例不會算出奇怪的顏色。
        assert_eq!(black.mix(white, 7.0), white);
        assert_eq!(black.mix(white, -1.0), black);
    }

    #[test]
    fn the_border_turns_once_every_3600_ms() {
        assert_eq!(border_angle_degrees(0), 0.0);
        assert_eq!(border_angle_degrees(900), 90.0);
        assert_eq!(border_angle_degrees(1_800), 180.0);
        assert_eq!(border_angle_degrees(3_600), 0.0);
        assert_eq!(border_angle_degrees(3_600 * 1_000 + 900), 90.0);
    }

    #[test]
    fn the_button_gradient_flows_once_every_2400_ms() {
        assert_eq!(button_flow_fraction(0), 0.0);
        assert_eq!(button_flow_fraction(1_200), 0.5);
        assert_eq!(button_flow_fraction(2_400), 0.0);
    }

    #[test]
    fn the_glow_changes_every_1800_ms_and_never_goes_dark() {
        assert!((glow_level(0) - 1.0).abs() < 1e-5);
        assert!((glow_level(1_800) - GLOW_MIN_LEVEL).abs() < 1e-5);
        assert!((glow_level(3_600) - 1.0).abs() < 1e-5);
        for ms in (0..7_200).step_by(50) {
            let level = glow_level(ms);
            assert!((GLOW_MIN_LEVEL - 1e-5..=1.0 + 1e-5).contains(&level), "{ms} 毫秒時是 {level}");
        }
        // 相鄰兩個畫面的變化很小：不會閃爍。
        let step = (glow_level(900) - glow_level(900 + u64::from(FRAME_INTERVAL_MS))).abs();
        assert!(step < 0.05, "一個畫面變化了 {step}");
    }

    #[test]
    fn the_cyclic_gradient_visits_every_color_and_closes_seamlessly() {
        let colors = HINT_GRADIENT;
        assert_eq!(cyclic_color(&colors, 0.0), colors[0]);
        assert_eq!(cyclic_color(&colors, 0.5), colors[3]);
        // 前半圈依序經過中間的顏色。
        assert_eq!(cyclic_color(&colors, 1.0 / 6.0), colors[1]);
        assert_eq!(cyclic_color(&colors, 2.0 / 6.0), colors[2]);
        // 後半圈原路走回來，所以對稱。
        assert_eq!(cyclic_color(&colors, 5.0 / 6.0), colors[1]);
        // 繞完一圈回到起點，沒有斷點。
        assert_eq!(cyclic_color(&colors, 1.0), colors[0]);
        assert_eq!(cyclic_color(&colors, 0.999_99), colors[0]);
        assert_eq!(cyclic_color(&colors, -0.5), colors[3]);
        // 邊界情況：沒有顏色、只有一個顏色。
        assert_eq!(cyclic_color(&[], 0.3), Rgb::hex(0));
        assert_eq!(cyclic_color(&[colors[2]], 0.3), colors[2]);
    }

    #[test]
    fn the_conic_bitmap_is_opaque_and_follows_the_angle() {
        let size = 64;
        let pixels = conic_pixels(size, &WARN_GRADIENT);
        assert_eq!(pixels.len(), 64 * 64);
        assert!(pixels.iter().all(|pixel| pixel >> 24 == 0xFF));
        let at = |x: u32, y: u32| pixels[(y * size + x) as usize] & 0x00FF_FFFF;
        let rgb = |color: Rgb| u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b);
        let close =
            |a: u32, b: u32| (0..3).all(|shift| ((a >> (shift * 8)) & 0xFF).abs_diff((b >> (shift * 8)) & 0xFF) <= 12);
        // 正右方是角度 0：第一個顏色。正左方是半圈：最後一個顏色。
        assert!(close(at(size - 1, size / 2), rgb(WARN_GRADIENT[0])));
        assert!(close(at(0, size / 2), rgb(WARN_GRADIENT[3])));
        // 上下對稱（後半圈原路走回）。
        assert!(close(at(size / 2, 0), at(size / 2, size - 1)));
    }

    #[test]
    fn long_text_keeps_its_tail() {
        assert_eq!(tail("你好", 5), "你好");
        assert_eq!(tail("一二三四五", 5), "一二三四五");
        assert_eq!(tail("一二三四五六", 5), "…三四五六");
        assert_eq!(tail("", 5), "");
        assert_eq!(tail("abc", 0), "abc");
        assert_eq!(tail("abcdef", 1), "…");
    }

    #[test]
    fn the_overlay_sits_above_the_line_by_default() {
        assert_eq!(place(caret(500, 600), 300, 80, WORK, 8), (500, 512));
    }

    #[test]
    fn it_moves_below_when_there_is_no_room_above() {
        // 上方只剩 50 像素，放不下 80 像素高的提示框。
        assert_eq!(place(caret(500, 50), 300, 80, WORK, 8), (500, 78));
        // 剛好放得下時仍然在上方。
        assert_eq!(place(caret(500, 88), 300, 80, WORK, 8), (500, 0));
    }

    #[test]
    fn it_never_leaves_the_work_area() {
        // 太靠右：往左推。
        assert_eq!(place(caret(1_900, 600), 300, 80, WORK, 8).0, 1_620);
        // 游標在另一側外面：推回左邊界。
        assert_eq!(place(caret(-50, 600), 300, 80, WORK, 8).0, 0);
        // 上方放不下、下方也超出：貼齊工作區底部。
        let small = ScreenRect { left: 0, top: 0, right: 400, bottom: 100 };
        assert_eq!(place(caret(10, 40), 300, 80, small, 8), (10, 20));
        // 第二個螢幕在左邊，座標是負的。
        let left_monitor = ScreenRect { left: -1_920, top: 0, right: 0, bottom: 1_040 };
        assert_eq!(place(caret(-200, 600), 300, 80, left_monitor, 8), (-300, 512));
        // 工作區比提示框還小：對齊左上角。
        let tiny = ScreenRect { left: 100, top: 100, right: 200, bottom: 150 };
        assert_eq!(place(caret(120, 120), 300, 80, tiny, 8), (100, 100));
    }

    #[test]
    fn the_preferred_font_is_used_when_it_is_installed() {
        assert_eq!(PREFERRED_FONT_FACE, "Microsoft JhengHei UI");
        assert_eq!(choose_font_face(true, Some("Segoe UI")), PREFERRED_FONT_FACE);
        assert_eq!(choose_font_face(true, None), PREFERRED_FONT_FACE);
    }

    #[test]
    fn without_the_preferred_font_the_system_default_is_used() {
        assert_eq!(choose_font_face(false, Some("Segoe UI")), "Segoe UI");
        // 名稱前後的空白不算在內。
        assert_eq!(choose_font_face(false, Some(" Segoe UI ")), "Segoe UI");
    }

    #[test]
    fn with_no_usable_system_default_the_preferred_name_is_kept() {
        assert_eq!(choose_font_face(false, None), PREFERRED_FONT_FACE);
        assert_eq!(choose_font_face(false, Some("")), PREFERRED_FONT_FACE);
        assert_eq!(choose_font_face(false, Some("   ")), PREFERRED_FONT_FACE);
    }

    /// 兩個不透明度差不到 1%。
    fn near(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.01
    }

    /// 已經淡入完、完整顯示中的提示框。
    fn fully_shown() -> Visibility {
        let mut visibility = Visibility::default();
        visibility.show(0, true);
        assert_eq!(visibility.tick(FADE_IN_MS), Tick::FadedIn);
        visibility
    }

    #[test]
    fn opacity_becomes_a_byte() {
        assert_eq!(opacity_byte(0.0), 0);
        assert_eq!(opacity_byte(1.0), 255);
        assert_eq!(opacity_byte(0.5), 128);
        // 超出範圍的值不會繞回去變成另一頭。
        assert_eq!(opacity_byte(1.5), 255);
        assert_eq!(opacity_byte(-0.5), 0);
    }

    #[test]
    fn fading_in_takes_167_ms_at_a_steady_pace() {
        let fade = Fade::In { from: 0.0, since_ms: 1_000 };
        assert_eq!(fade.level(1_000), 0.0);
        assert!(near(fade.level(1_000 + FADE_IN_MS / 2), 0.5));
        assert_eq!(fade.level(1_000 + FADE_IN_MS), 1.0);
        // 淡完之後停在完全不透明。
        assert_eq!(fade.level(1_000 + FADE_IN_MS * 10), 1.0);
        // 時間比開始還早（不該發生）：當成還沒開始。
        assert_eq!(fade.level(900), 0.0);
        assert_eq!(FADE_IN_MS, 167);
    }

    #[test]
    fn fading_out_takes_167_ms_and_ends_fully_transparent() {
        let fade = Fade::Out { from: 1.0, since_ms: 1_000 };
        assert_eq!(fade.level(1_000), 1.0);
        assert!(near(fade.level(1_000 + FADE_OUT_MS / 2), 0.5));
        assert_eq!(fade.level(1_000 + FADE_OUT_MS), 0.0);
        assert_eq!(fade.level(1_000 + FADE_OUT_MS * 10), 0.0);
        assert_eq!(FADE_OUT_MS, 167);
    }

    #[test]
    fn a_fade_that_starts_partway_keeps_the_same_pace() {
        // 從四成開始淡入：剩下六成的路，只花六成的時間（約 100 毫秒）。
        let fade = Fade::In { from: 0.4, since_ms: 500 };
        assert!(near(fade.level(500), 0.4));
        assert!(near(fade.level(550), 0.4 + 50.0 / FADE_IN_MS as f32));
        assert_eq!(fade.level(500 + FADE_IN_MS * 6 / 10 + 1), 1.0);
        let fade = Fade::Out { from: 0.4, since_ms: 500 };
        assert!(near(fade.level(500), 0.4));
        assert_eq!(fade.level(500 + FADE_OUT_MS * 4 / 10 + 1), 0.0);
    }

    #[test]
    fn one_fade_frame_is_a_small_step() {
        let fade = Fade::In { from: 0.0, since_ms: 0 };
        let step = fade.level(u64::from(FADE_FRAME_INTERVAL_MS)) - fade.level(0);
        assert!(step > 0.0 && step < 0.12, "一個畫面變化了 {step}");
    }

    #[test]
    fn a_hidden_overlay_fades_in_when_shown() {
        let mut visibility = Visibility::default();
        assert!(!visibility.on_screen());
        assert!(!visibility.interactive());
        assert!(!visibility.fading());

        // 原本不在螢幕上：要把視窗叫出來。
        assert!(visibility.show(1_000, true));
        assert!(visibility.on_screen());
        // 淡入途中就可以操作。
        assert!(visibility.interactive());
        assert!(visibility.fading());
        assert_eq!(visibility.opacity(1_000), 0.0);
        assert!(near(visibility.opacity(1_000 + FADE_IN_MS / 2), 0.5));

        assert_eq!(visibility.tick(1_000 + FADE_IN_MS / 2), Tick::Draw);
        assert_eq!(visibility.tick(1_000 + FADE_IN_MS), Tick::FadedIn);
        assert!(!visibility.fading());
        assert_eq!(visibility.opacity(1_000 + FADE_IN_MS), 1.0);
        // 淡入完之後每個畫面照常畫，不會再回報一次。
        assert_eq!(visibility.tick(5_000), Tick::Draw);
        assert_eq!(visibility.opacity(5_000), 1.0);
    }

    #[test]
    fn updating_a_visible_overlay_does_not_restart_the_fade() {
        let mut visibility = Visibility::default();
        assert!(visibility.show(0, true));
        // 淡入途中內容更新（使用者又打了一個鍵）：視窗已經在螢幕上，淡入接著跑。
        assert!(!visibility.show(50, true));
        assert!(near(visibility.opacity(50), 50.0 / FADE_IN_MS as f32));
        // 完整顯示之後更新內容：不會又從透明開始。
        let mut visibility = fully_shown();
        assert!(!visibility.show(3_000, true));
        assert!(!visibility.fading());
        assert_eq!(visibility.opacity(3_000), 1.0);
    }

    #[test]
    fn hiding_fades_out_and_stops_being_interactive_at_once() {
        let mut visibility = fully_shown();
        assert_eq!(visibility.hide(1_000, true), Leave::FadingOut);
        // 一開始淡出就當成已經消失，但視窗還在螢幕上、還要繼續畫。
        assert!(!visibility.interactive());
        assert!(visibility.on_screen());
        assert!(visibility.fading());
        assert_eq!(visibility.opacity(1_000), 1.0);
        assert!(near(visibility.opacity(1_000 + FADE_OUT_MS / 2), 0.5));
        assert_eq!(visibility.tick(1_000 + FADE_OUT_MS / 2), Tick::Draw);

        assert_eq!(visibility.tick(1_000 + FADE_OUT_MS), Tick::FadedOut);
        assert!(!visibility.on_screen());
        assert!(!visibility.fading());
        // 淡完之後再顯示，是全新的一次：要把視窗叫出來，從透明開始。
        assert!(visibility.show(2_000, true));
        assert_eq!(visibility.opacity(2_000), 0.0);
    }

    #[test]
    fn hiding_twice_does_not_restart_the_fade_out() {
        let mut visibility = fully_shown();
        assert_eq!(visibility.hide(1_000, true), Leave::FadingOut);
        assert_eq!(visibility.hide(1_100, true), Leave::Nothing);
        // 仍然照第一次的時間淡：沒有被第二次拉回完全不透明。
        assert!(near(visibility.opacity(1_100), 1.0 - 100.0 / FADE_OUT_MS as f32));
        assert_eq!(visibility.tick(1_000 + FADE_OUT_MS), Tick::FadedOut);
    }

    #[test]
    fn showing_during_a_fade_out_continues_from_the_current_opacity() {
        let mut visibility = fully_shown();
        assert_eq!(visibility.hide(1_000, true), Leave::FadingOut);
        let before = visibility.opacity(1_050);
        assert!(near(before, 1.0 - 50.0 / FADE_OUT_MS as f32));

        // 視窗還在螢幕上，不用再叫出來；可以操作了。
        assert!(!visibility.show(1_050, true));
        assert!(visibility.interactive());
        // 從當下的不透明度接著淡入，沒有跳一下。
        assert!(near(visibility.opacity(1_050), before));
        assert!(visibility.opacity(1_070) > before);
        // 只剩三成的路，約 50 毫秒就走完；先前的淡出不會再把它拿掉。
        assert_eq!(visibility.tick(1_050 + FADE_IN_MS), Tick::FadedIn);
        assert!(visibility.on_screen());
        assert_eq!(visibility.opacity(9_000), 1.0);
    }

    #[test]
    fn hiding_during_a_fade_in_starts_from_the_current_opacity() {
        let mut visibility = Visibility::default();
        visibility.show(0, true);
        let before = visibility.opacity(50);
        assert_eq!(visibility.hide(50, true), Leave::FadingOut);
        assert!(near(visibility.opacity(50), before));
        assert!(visibility.opacity(70) < before);
        // 只淡入到三成，淡出也只要三成的時間（約 50 毫秒）。
        assert_eq!(visibility.tick(50 + 40), Tick::Draw);
        assert_eq!(visibility.tick(50 + 52), Tick::FadedOut);
        assert!(!visibility.on_screen());
    }

    #[test]
    fn without_animations_it_appears_and_disappears_at_once() {
        let mut visibility = Visibility::default();
        assert!(visibility.show(0, false));
        assert!(visibility.on_screen());
        assert!(!visibility.fading());
        assert_eq!(visibility.opacity(0), 1.0);
        assert_eq!(visibility.tick(10), Tick::Draw);

        assert_eq!(visibility.hide(20, false), Leave::Gone);
        assert!(!visibility.on_screen());
        assert!(!visibility.interactive());
    }

    #[test]
    fn turning_animations_off_midway_ends_the_fade() {
        // 淡入途中動畫被關掉：下一次更新就完整顯示。
        let mut visibility = Visibility::default();
        visibility.show(0, true);
        assert!(!visibility.show(20, false));
        assert!(!visibility.fading());
        assert_eq!(visibility.opacity(20), 1.0);

        // 淡出途中又要隱藏、而動畫已經關掉：直接拿掉。
        let mut visibility = fully_shown();
        assert_eq!(visibility.hide(1_000, true), Leave::FadingOut);
        assert_eq!(visibility.hide(1_020, false), Leave::Gone);
        assert!(!visibility.on_screen());

        // 淡出途中又要顯示、而動畫已經關掉：直接完整顯示。
        let mut visibility = fully_shown();
        assert_eq!(visibility.hide(1_000, true), Leave::FadingOut);
        assert!(!visibility.show(1_020, false));
        assert!(visibility.interactive());
        assert_eq!(visibility.opacity(1_020), 1.0);
    }

    #[test]
    fn hiding_something_that_is_not_shown_does_nothing() {
        let mut visibility = Visibility::default();
        assert_eq!(visibility.hide(0, true), Leave::Nothing);
        assert_eq!(visibility.hide(0, false), Leave::Nothing);
        assert!(!visibility.on_screen());
        // 不在螢幕上時問下一個畫面：沒有東西要拿掉。
        assert_eq!(visibility.tick(100), Tick::Draw);
    }

    #[test]
    fn skipping_the_fade_goes_straight_to_the_end() {
        // 淡入中：變成完整顯示。
        let mut visibility = Visibility::default();
        visibility.show(0, true);
        assert!(visibility.skip_fade());
        assert!(visibility.on_screen());
        assert!(!visibility.fading());
        assert_eq!(visibility.opacity(1), 1.0);

        // 淡出中：當成已經拿掉。
        assert_eq!(visibility.hide(1_000, true), Leave::FadingOut);
        assert!(!visibility.skip_fade());
        assert!(!visibility.on_screen());
        assert!(!visibility.fading());

        // 沒有在淡：什麼都不變。
        let mut visibility = fully_shown();
        assert!(visibility.skip_fade());
        assert!(visibility.interactive());
    }
}
