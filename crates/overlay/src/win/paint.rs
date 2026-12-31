//! 版面計算與繪製。
//!
//! 所有座標都是實體像素：繪圖目標固定在 96 DPI，尺寸由這裡自己乘上螢幕的縮放比例，
//! 這樣提示框在縮放比例不同的螢幕之間移動時不會模糊。

use forgotshift_state::OverlayTarget;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_EXTEND_MODE_CLAMP, D2D1_EXTEND_MODE_WRAP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1BitmapBrush, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1LinearGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use super::surface::Surface;
use crate::design::{
    BORDER_WIDTH, BUTTON_BORDER_WIDTH, BUTTON_GAP, BUTTON_PADDING_X, BUTTON_PADDING_Y, BUTTON_RADIUS, BUTTON_ROW_GAP,
    CONIC_BITMAP_SIZE, CORNER_RADIUS, GLOW_MARGIN, GLOW_OPACITY, GLOW_RINGS, HINT_BACKGROUND, HINT_GRADIENT,
    HINT_INSTRUCTION, LINE_GAP, MAX_VISIBLE_CHARS, PADDING_X, PADDING_Y, PREVIEW_FONT_SIZE, PRIMARY_BUTTON_GRADIENT,
    PRIMARY_BUTTON_TEXT, Rgb, SECONDARY_BUTTON_BACKGROUND, SMALL_FONT_SIZE, TEXT_PRIMARY, TEXT_SECONDARY,
    WARN_BACKGROUND, WARN_GRADIENT, WARN_TITLE, border_angle_degrees, button_flow_fraction, conic_pixels, glow_level,
    tail,
};
use crate::{Content, HitArea};

/// 繪圖目標的解析度。固定 96，讓一個單位等於一個實體像素。
const TARGET_DPI: f32 = 96.0;
/// 測量文字時給的版面上限。文字不換行，這個數值只要夠大即可。
const MEASURE_LIMIT: f32 = 8_192.0;
/// 提示框本體的最小寬度（96 DPI 下的像素），避免預覽只有兩個字時框太窄。
const MIN_BODY_WIDTH: f32 = 220.0;
/// 動畫關閉時框線漸層停在的角度。選一個讓最亮的顏色落在右上方的角度。
const STATIC_BORDER_ANGLE: f32 = 315.0;
/// 錐形漸層圖旋轉後仍要蓋住整個提示框：正方形轉 45 度時寬度只剩 1/√2，所以放大超過 √2 倍。
const CONIC_COVERAGE: f32 = 1.5;
/// 主按鈕的漸層一個循環有多寬，以按鈕寬度為單位。
const BUTTON_FLOW_SPAN: f32 = 1.5;
/// 「已轉成中文」的字級。比預覽小，比說明大。
const NOTICE_FONT_SIZE: f32 = 15.0;
/// 青綠框裡的次按鈕（還原）底色。設計只定了琥珀框的次按鈕，這個是照同樣的明暗關係配的。
const HINT_BUTTON_BACKGROUND: Rgb = Rgb::hex(0x16_2B_3A);
/// 框線內側那一圈淡淡的光，由幾圈線疊成、每圈多寬、最亮的不透明度。參考圖的框線內側有這層光。
const INNER_GLOW_RINGS: u32 = 3;
const INNER_GLOW_STEP: f32 = 1.5;
const INNER_GLOW_OPACITY: f32 = 0.14;

const TRANSPARENT: D2D1_COLOR_F = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

fn color(rgb: Rgb) -> D2D1_COLOR_F {
    let channel = |value: u8| f32::from(value) / 255.0;
    D2D1_COLOR_F { r: channel(rgb.r), g: channel(rgb.g), b: channel(rgb.b), a: 1.0 }
}

const PIXEL_FORMAT: D2D1_PIXEL_FORMAT =
    D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

/// 繪圖用的資源。建立一次，重複使用。
pub struct Painter {
    /// 文字用的字型名稱，以 0 結尾。
    font_face: Vec<u16>,
    dwrite: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    solid: ID2D1SolidColorBrush,
    hint_conic: ID2D1BitmapBrush,
    warn_conic: ID2D1BitmapBrush,
    button_flow: ID2D1LinearGradientBrush,
}

impl Painter {
    pub fn new() -> Result<Painter> {
        Painter::with_font_face(super::font::ui_font_face())
    }

    /// 和 [`Painter::new`] 相同，但文字用指定名稱的字型。
    pub fn with_font_face(face: &str) -> Result<Painter> {
        let font_face: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY：以下都是建立 COM 物件的呼叫，傳入的結構在呼叫期間有效。
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            // 提示框很小，用處理器畫比用顯示卡畫再讀回來快，也不會遇到顯示卡重設。
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: PIXEL_FORMAT,
                dpiX: TARGET_DPI,
                dpiY: TARGET_DPI,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = d2d.CreateDCRenderTarget(&properties)?;
            // 畫在帶透明度的圖上時，次像素（ClearType）的文字邊緣會出現色邊，所以用灰階。
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let solid = target.CreateSolidColorBrush(&color(TEXT_PRIMARY), None)?;
            let hint_conic = conic_brush(&target, &HINT_GRADIENT)?;
            let warn_conic = conic_brush(&target, &WARN_GRADIENT)?;
            let button_flow = flow_brush(&target)?;
            Ok(Painter { font_face, dwrite, target, solid, hint_conic, warn_conic, button_flow })
        }
    }

    fn layout(&self, text: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> Result<(IDWriteTextLayout, f32, f32)> {
        let units: Vec<u16> = text.encode_utf16().collect();
        // SAFETY：字型名稱與字串常數都以 0 結尾；`units` 和 `metrics` 在呼叫期間有效。
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                PCWSTR(self.font_face.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-TW"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout = self.dwrite.CreateTextLayout(&units, &format, MEASURE_LIMIT, MEASURE_LIMIT)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok((layout, metrics.widthIncludingTrailingWhitespace.ceil(), metrics.height.ceil()))
        }
    }

    /// 把 `scene` 畫到 `surface` 上。`elapsed_ms` 是動畫進行到第幾毫秒；`None` 畫靜止的漸層。
    pub fn draw(&self, scene: &Scene, surface: &Surface, elapsed_ms: Option<u64>) -> Result<()> {
        let bounds = RECT {
            left: 0,
            top: 0,
            // 提示框的尺寸遠小於 i32 的上限。
            right: surface.width() as i32,
            bottom: surface.height() as i32,
        };
        let angle = elapsed_ms.map_or(STATIC_BORDER_ANGLE, border_angle_degrees);
        let glow = elapsed_ms.map_or(1.0, glow_level);
        let flow = elapsed_ms.map_or(0.0, button_flow_fraction);
        let scale = scene.scale;
        let target: &ID2D1RenderTarget = &self.target;
        let conic = if scene.warn { &self.warn_conic } else { &self.hint_conic };
        let background = if scene.warn { WARN_BACKGROUND } else { HINT_BACKGROUND };
        let body = scene.body;

        // SAFETY：`surface` 的裝置內容在這次呼叫期間有效；所有傳入的結構都在堆疊上，呼叫期間有效。
        unsafe {
            self.target.BindDC(surface.dc(), &bounds)?;
            target.BeginDraw();
            target.Clear(Some(&TRANSPARENT));

            // 錐形漸層圖：先繞自己的中心旋轉，再拉成提示框的長寬比，最後移到提示框中心。
            // 先轉再拉，顏色沿著框線前進的速度在長邊和短邊才會一致。
            let half = CONIC_BITMAP_SIZE as f32 / 2.0;
            let stretch_x = (body.right - body.left) / 2.0 / half * CONIC_COVERAGE;
            let stretch_y = (body.bottom - body.top) / 2.0 / half * CONIC_COVERAGE;
            let transform = Matrix3x2::translation(-half, -half)
                * Matrix3x2::rotation(angle)
                * Matrix3x2::scale(stretch_x, stretch_y)
                * Matrix3x2::translation((body.left + body.right) / 2.0, (body.top + body.bottom) / 2.0);
            conic.SetTransform(&transform);

            // 外圍微光：由內而外一圈比一圈淡。
            let ring = GLOW_MARGIN * scale / GLOW_RINGS as f32;
            for index in 0..GLOW_RINGS {
                let outset = (index as f32 + 0.5) * ring;
                let falloff = (1.0 - index as f32 / GLOW_RINGS as f32).powi(2);
                conic.SetOpacity(GLOW_OPACITY * glow * falloff);
                let shape = rounded(inflate(body, outset), CORNER_RADIUS * scale + outset);
                // 線寬多半個像素，相鄰兩圈之間才不會露出縫。
                target.DrawRoundedRectangle(&shape, conic, ring + 0.5, None);
            }

            // 漸層框線：先用漸層填滿整個圓角矩形，再蓋上小一圈的底色。
            conic.SetOpacity(1.0);
            target.FillRoundedRectangle(&rounded(body, CORNER_RADIUS * scale), conic);
            let border = BORDER_WIDTH * scale;
            self.solid.SetColor(&color(background));
            let inner = inflate(body, -border);
            target.FillRoundedRectangle(&rounded(inner, (CORNER_RADIUS * scale - border).max(0.0)), &self.solid);

            // 框線內側的淡光。
            let inner_ring = INNER_GLOW_STEP * scale;
            for index in 0..INNER_GLOW_RINGS {
                let inset = border + (index as f32 + 0.5) * inner_ring;
                let falloff = (1.0 - index as f32 / INNER_GLOW_RINGS as f32).powi(2);
                conic.SetOpacity(INNER_GLOW_OPACITY * glow * falloff);
                let shape = rounded(inflate(body, -inset), (CORNER_RADIUS * scale - inset).max(0.0));
                target.DrawRoundedRectangle(&shape, conic, inner_ring, None);
            }
            conic.SetOpacity(1.0);

            for text in &scene.texts {
                self.draw_text(text);
            }
            for button in &scene.buttons {
                let shape = rounded(button.rect, BUTTON_RADIUS * scale);
                if button.primary {
                    let span = (button.rect.right - button.rect.left) * BUTTON_FLOW_SPAN;
                    let start = button.rect.left + flow * span;
                    self.button_flow.SetStartPoint(Vector2::new(start, 0.0));
                    self.button_flow.SetEndPoint(Vector2::new(start + span, 0.0));
                    target.FillRoundedRectangle(&shape, &self.button_flow);
                } else {
                    let fill = if scene.warn { SECONDARY_BUTTON_BACKGROUND } else { HINT_BUTTON_BACKGROUND };
                    self.solid.SetColor(&color(fill));
                    target.FillRoundedRectangle(&shape, &self.solid);
                    // 次按鈕的框線和外框用同一張漸層圖，所以同步流動。
                    target.DrawRoundedRectangle(&shape, conic, BUTTON_BORDER_WIDTH * scale, None);
                }
                self.draw_text(&button.label);
            }
            target.EndDraw(None, None)
        }
    }

    /// 只能在 BeginDraw 和 EndDraw 之間呼叫。
    unsafe fn draw_text(&self, text: &Text) {
        // SAFETY：呼叫端保證正在繪製中；筆刷和文字版面都是這個繪圖目標建立的有效物件。
        unsafe {
            self.solid.SetColor(&color(text.color));
            self.target.DrawTextLayout(
                Vector2::new(text.x, text.y),
                &text.layout,
                &self.solid,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }
}

fn inflate(rect: D2D_RECT_F, amount: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left - amount,
        top: rect.top - amount,
        right: rect.right + amount,
        bottom: rect.bottom + amount,
    }
}

fn rounded(rect: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius }
}

/// 建立錐形漸層的點陣圖筆刷（先畫好一張錐形漸層圖，再旋轉點陣圖筆刷）。
unsafe fn conic_brush(target: &ID2D1DCRenderTarget, colors: &[Rgb]) -> Result<ID2D1BitmapBrush> {
    let pixels = conic_pixels(CONIC_BITMAP_SIZE, colors);
    let size = D2D_SIZE_U { width: CONIC_BITMAP_SIZE, height: CONIC_BITMAP_SIZE };
    let properties = D2D1_BITMAP_PROPERTIES { pixelFormat: PIXEL_FORMAT, dpiX: TARGET_DPI, dpiY: TARGET_DPI };
    // 每個像素 4 個位元組。
    let pitch = CONIC_BITMAP_SIZE * 4;
    let brush_properties = D2D1_BITMAP_BRUSH_PROPERTIES {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    };
    // SAFETY：`pixels` 有 size × size 個 32 位元像素，和 `pitch`、`size` 一致；建立時內容會被複製。
    unsafe {
        let bitmap = target.CreateBitmap(size, Some(pixels.as_ptr().cast()), pitch, &properties)?;
        target.CreateBitmapBrush(&bitmap, Some(&brush_properties), None)
    }
}

/// 建立主按鈕的流動漸層筆刷：頭尾同色、重複鋪排，所以移動時沒有接縫。
unsafe fn flow_brush(target: &ID2D1DCRenderTarget) -> Result<ID2D1LinearGradientBrush> {
    let [first, second, third] = PRIMARY_BUTTON_GRADIENT;
    let stop = |position: f32, rgb: Rgb| D2D1_GRADIENT_STOP { position, color: color(rgb) };
    let stops = [stop(0.0, first), stop(0.25, second), stop(0.5, third), stop(0.75, second), stop(1.0, first)];
    let properties =
        D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2::zero(), endPoint: Vector2::new(1.0, 0.0) };
    // SAFETY：`stops` 和 `properties` 在呼叫期間有效。
    unsafe {
        let collection = target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_WRAP)?;
        target.CreateLinearGradientBrush(&properties, None, &collection)
    }
}

struct Text {
    layout: IDWriteTextLayout,
    x: f32,
    y: f32,
    color: Rgb,
}

struct Button {
    rect: D2D_RECT_F,
    label: Text,
    primary: bool,
}

/// 一行文字的規格。
struct Line {
    text: String,
    size: f32,
    bold: bool,
    color: Rgb,
    /// 點這一行等於按了什麼。
    target: Option<OverlayTarget>,
}

struct ButtonSpec {
    text: String,
    primary: bool,
    target: OverlayTarget,
}

/// 排好版、可以直接畫的提示框。
pub struct Scene {
    /// 整個視窗的大小，包含四周的微光。
    pub width: u32,
    pub height: u32,
    /// 提示框本體（漸層框線的外緣）在視窗裡的位置。
    pub body: D2D_RECT_F,
    /// 可以點的區域。
    pub hits: Vec<HitArea>,
    warn: bool,
    scale: f32,
    texts: Vec<Text>,
    buttons: Vec<Button>,
}

impl Scene {
    pub fn compose(painter: &Painter, content: &Content, scale: f32) -> Result<Scene> {
        let line = |text: String, size: f32, bold: bool, color: Rgb, target: Option<OverlayTarget>| Line {
            text,
            size,
            bold,
            color,
            target,
        };
        let (warn, lines, buttons, inline, whole_body) = match content {
            Content::Hint { preview } => (
                false,
                vec![
                    line(tail(preview, MAX_VISIBLE_CHARS), PREVIEW_FONT_SIZE, true, TEXT_PRIMARY, None),
                    line(
                        "連按兩下 Shift 轉成中文　·　Esc 保留原文".to_owned(),
                        SMALL_FONT_SIZE,
                        false,
                        HINT_INSTRUCTION,
                        None,
                    ),
                ],
                Vec::new(),
                false,
                // 點提示的任何地方都等於點預覽。
                Some(OverlayTarget::Preview),
            ),
            Content::Blocked { preview, original } => (
                true,
                vec![
                    line("Enter 已擋下，這段像是忘了切中文".to_owned(), SMALL_FONT_SIZE, true, WARN_TITLE, None),
                    line(
                        tail(preview, MAX_VISIBLE_CHARS),
                        PREVIEW_FONT_SIZE,
                        true,
                        TEXT_PRIMARY,
                        Some(OverlayTarget::Preview),
                    ),
                    line(
                        format!("原文　{}", tail(original, MAX_VISIBLE_CHARS)),
                        SMALL_FONT_SIZE,
                        false,
                        TEXT_SECONDARY,
                        None,
                    ),
                ],
                vec![
                    ButtonSpec {
                        text: "轉換　Enter".to_owned(), primary: true, target: OverlayTarget::ConvertButton
                    },
                    ButtonSpec {
                        text: "保留原文　Esc".to_owned(), primary: false, target: OverlayTarget::KeepButton
                    },
                ],
                false,
                None,
            ),
            Content::Converted { hotkey } => (
                false,
                vec![line("已轉成中文".to_owned(), NOTICE_FONT_SIZE, true, TEXT_PRIMARY, None)],
                vec![ButtonSpec {
                    text: if hotkey.is_empty() { "還原".to_owned() } else { format!("還原　{hotkey}") },
                    primary: false,
                    target: OverlayTarget::UndoButton,
                }],
                true,
                None,
            ),
            Content::Notice { text } => {
                (true, vec![line(text.clone(), NOTICE_FONT_SIZE, true, WARN_TITLE, None)], Vec::new(), false, None)
            }
        };

        let margin = (GLOW_MARGIN * scale).ceil();
        let left = margin + (BORDER_WIDTH + PADDING_X) * scale;
        let top = margin + (BORDER_WIDTH + PADDING_Y) * scale;
        let weight = |bold: bool| if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };

        // 先量每一行和每個按鈕的大小。
        let mut measured_lines = Vec::with_capacity(lines.len());
        for spec in &lines {
            let (layout, width, height) = painter.layout(&spec.text, spec.size * scale, weight(spec.bold))?;
            measured_lines.push((layout, width, height));
        }
        let mut measured_buttons = Vec::with_capacity(buttons.len());
        for spec in &buttons {
            let (layout, width, height) = painter.layout(&spec.text, SMALL_FONT_SIZE * scale, weight(true))?;
            let button_width = width + BUTTON_PADDING_X * scale * 2.0;
            let button_height = height + BUTTON_PADDING_Y * scale * 2.0;
            measured_buttons.push((layout, width, height, button_width, button_height));
        }
        let buttons_width = measured_buttons.iter().map(|button| button.3).sum::<f32>()
            + BUTTON_GAP * scale * measured_buttons.len().saturating_sub(1) as f32;
        let buttons_height = measured_buttons.iter().map(|button| button.4).fold(0.0, f32::max);
        let lines_width = measured_lines.iter().map(|line| line.1).fold(0.0, f32::max);
        let lines_height = measured_lines.iter().map(|line| line.2).sum::<f32>()
            + LINE_GAP * scale * measured_lines.len().saturating_sub(1) as f32;

        // inline：文字和按鈕排在同一列；否則按鈕另起一列。
        let inline_gap = BUTTON_GAP * scale * 2.0;
        let (content_width, content_height) = if inline {
            (lines_width + inline_gap + buttons_width, lines_height.max(buttons_height))
        } else if measured_buttons.is_empty() {
            (lines_width, lines_height)
        } else {
            (lines_width.max(buttons_width), lines_height + BUTTON_ROW_GAP * scale + buttons_height)
        };
        let content_width = content_width.max(MIN_BODY_WIDTH * scale - (BORDER_WIDTH + PADDING_X) * scale * 2.0);
        let body = D2D_RECT_F {
            left: margin,
            top: margin,
            right: (left + content_width + (BORDER_WIDTH + PADDING_X) * scale).ceil(),
            bottom: (top + content_height + (BORDER_WIDTH + PADDING_Y) * scale).ceil(),
        };

        let mut hits = Vec::new();
        if let Some(target) = whole_body {
            hits.push(HitArea { target, left: body.left, top: body.top, right: body.right, bottom: body.bottom });
        }

        let mut texts = Vec::with_capacity(lines.len());
        let lines_top = if inline { top + (content_height - lines_height) / 2.0 } else { top };
        let mut y = lines_top;
        for (spec, (layout, _, height)) in lines.iter().zip(measured_lines) {
            if let Some(target) = spec.target {
                // 整列都可以點，不只是有字的地方。
                hits.push(HitArea { target, left, top: y, right: left + content_width, bottom: y + height });
            }
            texts.push(Text { layout, x: left, y, color: spec.color });
            y += height + LINE_GAP * scale;
        }

        let mut placed_buttons = Vec::with_capacity(buttons.len());
        let (mut x, button_top) = if inline {
            (left + lines_width + inline_gap, top + (content_height - buttons_height) / 2.0)
        } else {
            (left, top + lines_height + BUTTON_ROW_GAP * scale)
        };
        for (spec, (layout, label_width, label_height, width, height)) in buttons.iter().zip(measured_buttons) {
            let rect = D2D_RECT_F { left: x, top: button_top, right: x + width, bottom: button_top + height };
            hits.push(HitArea {
                target: spec.target,
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
            let label = Text {
                layout,
                x: x + (width - label_width) / 2.0,
                y: button_top + (height - label_height) / 2.0,
                color: if spec.primary { PRIMARY_BUTTON_TEXT } else { TEXT_PRIMARY },
            };
            placed_buttons.push(Button { rect, label, primary: spec.primary });
            x += width + BUTTON_GAP * scale;
        }

        Ok(Scene {
            // 尺寸是正數而且遠小於 u32 的上限。
            width: (body.right + margin) as u32,
            height: (body.bottom + margin) as u32,
            body,
            hits,
            warn,
            scale,
            texts,
            buttons: placed_buttons,
        })
    }

    /// 這個點落在哪個可以點的區域。按鈕排在整塊區域後面，所以從後面找起，按鈕優先。
    pub fn hit(&self, x: f32, y: f32) -> Option<OverlayTarget> {
        self.hits.iter().rev().find(|area| area.contains(x, y)).map(|area| area.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一行夠長的英文字：不同字型量出來的寬度差很多，也超過提示框的最小寬度。
    fn wide_notice() -> Content {
        Content::Notice { text: "WWWWWWWWWWWWWWWWWWWWWWWW".to_owned() }
    }

    fn width_with(face: &str) -> u32 {
        let painter = Painter::with_font_face(face).expect("建立繪圖資源");
        Scene::compose(&painter, &wide_notice(), 1.0).expect("排版").width
    }

    #[test]
    fn text_is_measured_with_the_given_font() {
        // 等寬的 Consolas 和比例寬度的 Segoe UI，同一行字的寬度不同：指定的字型有被用到。
        assert_ne!(width_with("Consolas"), width_with("Segoe UI"));
    }

    #[test]
    fn a_font_that_is_not_installed_still_draws() {
        // 名稱查不到時 Windows 會自己找替代的字型：不能因此畫不出來。
        let painter = Painter::with_font_face("ForgotShift No Such Font 0123").expect("建立繪圖資源");
        let scene = Scene::compose(&painter, &wide_notice(), 1.0).expect("排版");
        let surface = Surface::new(scene.width, scene.height).expect("建立畫布");
        painter.draw(&scene, &surface, None).expect("繪製");
    }
}
