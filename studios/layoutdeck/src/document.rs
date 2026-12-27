//! Multi-page document model, inherited Master Pages, z-ordered frames, and reusable typography styles.

use serde::{Deserialize, Serialize};

/// Straight-alpha 8-bit RGBA color with hex parsing and approximate CMYK ink coverage math.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ColorRgba {
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255, a: 255 };
    pub const BLACK: Self = Self { r: 18, g: 20, b: 24, a: 255 };
    pub const DARK_BG: Self = Self { r: 24, g: 27, b: 34, a: 255 };
    pub const SLATE_COBALT: Self = Self { r: 76, g: 130, b: 201, a: 255 };
    pub const WARM_OCHRE: Self = Self { r: 212, g: 155, b: 75, a: 255 };
    pub const SAGE_FILM: Self = Self { r: 88, g: 148, b: 123, a: 255 };
    pub const PAPER_LIGHT: Self = Self { r: 248, g: 249, b: 251, a: 255 };
    pub const MUTED_GRAY: Self = Self { r: 149, g: 157, b: 171, a: 255 };
    pub const TRANSPARENT: Self = Self { r: 0, g: 0, b: 0, a: 0 };

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Parse `#RGB`, `#RRGGBB`, or `#RRGGBBAA` (with or without leading `#`).
    pub fn from_hex(raw: &str) -> Option<Self> {
        let s = raw.trim().trim_start_matches('#');
        match s.len() {
            3 => {
                let r = u8::from_str_radix(&s[0..1], 16).ok()?;
                let g = u8::from_str_radix(&s[1..2], 16).ok()?;
                let b = u8::from_str_radix(&s[2..3], 16).ok()?;
                Some(Self::rgb(r * 17, g * 17, b * 17))
            }
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                let a = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::rgba(r, g, b, a))
            }
            _ => None,
        }
    }

    /// Format as `#RRGGBB` or `#RRGGBBAA` when translucent.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    /// Convert RGB channels to normalized `0.0..=1.0` floats.
    pub fn to_rgb_f32(self) -> [f32; 3] {
        [f32::from(self.r) / 255.0, f32::from(self.g) / 255.0, f32::from(self.b) / 255.0]
    }

    /// Linearly interpolate between two colors with `t` clamped to `0.0..=1.0`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = sanitize_unit(t);
        let mix = |a: u8, b: u8| -> u8 {
            let v = f32::from(a) + (f32::from(b) - f32::from(a)) * u;
            v.round().clamp(0.0, 255.0) as u8
        };
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }

    /// Approximate offset-print rich CMYK separation `[C, M, Y, K]` in `0.0..=1.0`.
    ///
    /// Includes a realistic rich-black under-color addition model for very dark saturated tones so
    /// preflight can flag excessive Total Area Coverage (TAC > 300%).
    pub fn to_cmyk_approx(self) -> [f32; 4] {
        let [r, g, b] = self.to_rgb_f32();
        let max_c = r.max(g).max(b);
        let k_base = 1.0 - max_c;
        if k_base >= 0.999 {
            // Pure RGB (0,0,0) converted naively to rich CMYK exceeds 300% TAC (~320% total ink) in print.
            return [0.80, 0.72, 0.70, 0.98];
        }
        let denom = (1.0 - k_base).max(1e-4);
        let c = ((1.0 - r - k_base) / denom).clamp(0.0, 1.0);
        let m = ((1.0 - g - k_base) / denom).clamp(0.0, 1.0);
        let y = ((1.0 - b - k_base) / denom).clamp(0.0, 1.0);
        // Dark tones with high RGB darkness carry both CMY and K plates in standard ICC conversions.
        let darkness = (1.0 - (0.299 * r + 0.587 * g + 0.114 * b)).clamp(0.0, 1.0);
        let uca = if darkness > 0.88 { (darkness - 0.88) * 5.0 } else { 0.0 };
        [
            (c + uca * 0.55).clamp(0.0, 1.0),
            (m + uca * 0.50).clamp(0.0, 1.0),
            (y + uca * 0.50).clamp(0.0, 1.0),
            k_base.clamp(0.0, 1.0),
        ]
    }

    /// Total CMYK ink coverage percentage (`0.0..=400.0`), weighted by alpha.
    pub fn ink_coverage_pct(self) -> f32 {
        if self.a == 0 {
            return 0.0;
        }
        let [c, m, y, k] = self.to_cmyk_approx();
        let alpha = f32::from(self.a) / 255.0;
        (c + m + y + k) * 100.0 * alpha
    }
}

/// Axis-aligned rectangle in document points (`72 pt = 1 inch`), origin at top-left of trim box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    /// Return a finite, non-negative-size rectangle.
    pub fn sanitized(self) -> Self {
        Self {
            x: finite_or(self.x, 0.0),
            y: finite_or(self.y, 0.0),
            width: finite_or(self.width, 0.0).max(0.0),
            height: finite_or(self.height, 0.0).max(0.0),
        }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn center(self) -> (f32, f32) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn contains_point(self, px: f32, py: f32) -> bool {
        let s = self.sanitized();
        px >= s.x && px <= s.right() && py >= s.y && py <= s.bottom()
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = sanitize_unit(t);
        let a = self.sanitized();
        let b = other.sanitized();
        Self {
            x: a.x + (b.x - a.x) * u,
            y: a.y + (b.y - a.y) * u,
            width: (a.width + (b.width - a.width) * u).max(0.0),
            height: (a.height + (b.height - a.height) * u).max(0.0),
        }
    }
}

/// Standard Print and Presentation Deck presets (PostScript points, 72 pt = 1 inch).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PagePreset {
    A4Portrait,
    A4Landscape,
    LetterPortrait,
    LetterLandscape,
    MagazineSpread,
    PosterA3,
    Deck16x9,
    Deck9x16,
    SquareSocial,
    Custom { width_pt: f32, height_pt: f32 },
}

impl PagePreset {
    pub const ALL_NAMED: [Self; 9] = [
        Self::A4Portrait,
        Self::A4Landscape,
        Self::LetterPortrait,
        Self::LetterLandscape,
        Self::MagazineSpread,
        Self::PosterA3,
        Self::Deck16x9,
        Self::Deck9x16,
        Self::SquareSocial,
    ];

    /// Trim-box dimensions `(width_pt, height_pt)` in PostScript points.
    pub fn dimensions_pt(self) -> (f32, f32) {
        match self {
            Self::A4Portrait => (595.28, 841.89),
            Self::A4Landscape => (841.89, 595.28),
            Self::LetterPortrait => (612.0, 792.0),
            Self::LetterLandscape => (792.0, 612.0),
            Self::MagazineSpread => (1190.55, 841.89),
            Self::PosterA3 => (841.89, 1190.55),
            Self::Deck16x9 => (960.0, 540.0),
            Self::Deck9x16 => (540.0, 960.0),
            Self::SquareSocial => (720.0, 720.0),
            Self::Custom { width_pt, height_pt } => (
                finite_or(width_pt, 595.28).clamp(36.0, 14400.0),
                finite_or(height_pt, 841.89).clamp(36.0, 14400.0),
            ),
        }
    }

    pub const fn is_print(self) -> bool {
        matches!(
            self,
            Self::A4Portrait
                | Self::A4Landscape
                | Self::LetterPortrait
                | Self::LetterLandscape
                | Self::MagazineSpread
                | Self::PosterA3
        )
    }

    pub const fn default_bleed_pt(self) -> f32 {
        if self.is_print() { 9.0 } else { 0.0 }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::A4Portrait => "A4 Print (210x297 mm)",
            Self::A4Landscape => "A4 Landscape",
            Self::LetterPortrait => "US Letter (8.5x11 in)",
            Self::LetterLandscape => "US Letter Landscape",
            Self::MagazineSpread => "Magazine Spread (2x A4)",
            Self::PosterA3 => "Poster A3",
            Self::Deck16x9 => "Pitch Deck 16:9",
            Self::Deck9x16 => "Vertical Deck 9:16",
            Self::SquareSocial => "Square Brand Sheet",
            Self::Custom { .. } => "Custom Size",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "a4" | "a4_portrait" | "a4-portrait" => Some(Self::A4Portrait),
            "a4_landscape" | "a4-landscape" => Some(Self::A4Landscape),
            "letter" | "letter_portrait" | "letter-portrait" => Some(Self::LetterPortrait),
            "letter_landscape" | "letter-landscape" => Some(Self::LetterLandscape),
            "magazine" | "magazine_spread" | "magazine-spread" => Some(Self::MagazineSpread),
            "poster" | "poster_a3" | "a3" => Some(Self::PosterA3),
            "deck" | "deck16x9" | "deck_16x9" | "16:9" => Some(Self::Deck16x9),
            "deck9x16" | "deck_9x16" | "9:16" => Some(Self::Deck9x16),
            "square" | "square_social" | "1:1" => Some(Self::SquareSocial),
            _ => None,
        }
    }
}

/// Page margin guides in points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for Margins {
    fn default() -> Self {
        Self { top: 48.0, right: 42.0, bottom: 48.0, left: 42.0 }
    }
}

/// Column guide grid inside page margins.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColumnGuides {
    pub count: u32,
    pub gutter_pt: f32,
}

impl Default for ColumnGuides {
    fn default() -> Self {
        Self { count: 2, gutter_pt: 16.0 }
    }
}

/// Paragraph text alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Reusable character formatting preset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterStyle {
    pub id: String,
    pub name: String,
    pub font_family: String,
    pub font_size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub letter_spacing_pt: f32,
    pub color: ColorRgba,
}

/// Reusable paragraph typography style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParagraphStyle {
    pub id: String,
    pub name: String,
    pub character: CharacterStyle,
    pub line_height_mult: f32,
    pub space_before_pt: f32,
    pub space_after_pt: f32,
    pub first_line_indent_pt: f32,
    pub align: TextAlign,
    pub hyphenate: bool,
}

impl ParagraphStyle {
    pub fn effective_leading_pt(&self) -> f32 {
        let size = finite_or(self.character.font_size_pt, 12.0).clamp(4.0, 240.0);
        let mult = finite_or(self.line_height_mult, 1.35).clamp(0.8, 4.0);
        size * mult
    }
}

/// Image scaling mode inside an `ImageFrame`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
    Stretch,
}

/// Vector primitive geometry inside a `ShapeFrame`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Rectangle,
    RoundedRect { radius_pt: f32 },
    Ellipse,
    Line,
    Badge,
}

/// Data visualization style inside a `ChartFrame`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    #[default]
    Bar,
    HorizontalBar,
    Line,
    Pie,
}

/// Threaded multi-column text frame payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextFrameData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_id: Option<String>,
    pub text: String,
    pub paragraph_style_id: String,
    pub columns: u32,
    pub column_gutter_pt: f32,
    pub padding_pt: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_frame_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_frame_id: Option<String>,
    pub overflow: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<ColorRgba>,
}

/// Linked raster/media frame payload with source resolution for DPI preflight.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageFrameData {
    pub asset_ref: String,
    pub source_width_px: u32,
    pub source_height_px: u32,
    pub fit_mode: ImageFit,
    pub placeholder_color: ColorRgba,
    #[serde(default)]
    pub caption: String,
}

/// Vector shape frame payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeFrameData {
    pub shape_kind: ShapeKind,
    pub fill: ColorRgba,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<ColorRgba>,
    pub stroke_width_pt: f32,
}

/// Structured multi-row table frame payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableFrameData {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub header_fill: ColorRgba,
    pub stripe_fill: ColorRgba,
    pub border_color: ColorRgba,
    pub text_color: ColorRgba,
    pub font_size_pt: f32,
}

/// Data chart frame payload for pitch decks and reports.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChartFrameData {
    pub chart_kind: ChartKind,
    pub title: String,
    pub labels: Vec<String>,
    pub values: Vec<f32>,
    pub accent: ColorRgba,
    pub secondary: ColorRgba,
    pub text_color: ColorRgba,
}

/// Concrete frame content variants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "frame_type", rename_all = "snake_case")]
pub enum FrameKind {
    Text(TextFrameData),
    Image(ImageFrameData),
    Shape(ShapeFrameData),
    Table(TableFrameData),
    Chart(ChartFrameData),
}

/// A z-ordered page/slide element supporting Master inheritance and Magic Move morph matching.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_tag: Option<String>,
    pub name: String,
    pub bounds: RectF,
    pub rotation_deg: f32,
    pub opacity: f32,
    pub z_index: i32,
    pub locked: bool,
    pub visible: bool,
    pub kind: FrameKind,
}

impl Frame {
    /// Primary visual fill color of this frame for morph interpolation and ink-coverage checks.
    pub fn primary_color(&self) -> ColorRgba {
        match &self.kind {
            FrameKind::Text(t) => t.fill.unwrap_or(ColorRgba::TRANSPARENT),
            FrameKind::Image(img) => img.placeholder_color,
            FrameKind::Shape(sh) => sh.fill,
            FrameKind::Table(tb) => tb.header_fill,
            FrameKind::Chart(ch) => ch.accent,
        }
    }

    /// Create a clean text frame.
    pub fn text_frame(
        id: impl Into<String>,
        name: impl Into<String>,
        bounds: RectF,
        text: impl Into<String>,
        style_id: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            semantic_tag: None,
            name: name.into(),
            bounds: bounds.sanitized(),
            rotation_deg: 0.0,
            opacity: 1.0,
            z_index: 10,
            locked: false,
            visible: true,
            kind: FrameKind::Text(TextFrameData {
                story_id: None,
                text: text.into(),
                paragraph_style_id: style_id.into(),
                columns: 1,
                column_gutter_pt: 14.0,
                padding_pt: 6.0,
                prev_frame_id: None,
                next_frame_id: None,
                overflow: false,
                fill: None,
            }),
        }
    }

    /// Create a clean shape frame.
    pub fn shape_frame(
        id: impl Into<String>,
        name: impl Into<String>,
        bounds: RectF,
        shape_kind: ShapeKind,
        fill: ColorRgba,
    ) -> Self {
        Self {
            id: id.into(),
            semantic_tag: None,
            name: name.into(),
            bounds: bounds.sanitized(),
            rotation_deg: 0.0,
            opacity: 1.0,
            z_index: 0,
            locked: false,
            visible: true,
            kind: FrameKind::Shape(ShapeFrameData {
                shape_kind,
                fill,
                stroke: None,
                stroke_width_pt: 1.0,
            }),
        }
    }
}

/// Reusable Master Page template inherited by any number of document pages/slides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MasterPage {
    pub id: String,
    pub name: String,
    pub margins: Margins,
    pub columns: ColumnGuides,
    pub background: ColorRgba,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer_text: Option<String>,
    pub header_color: ColorRgba,
    pub frames: Vec<Frame>,
}

/// Easing curve for slide transitions and Magic Move interpolation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionEasing {
    Linear,
    #[default]
    EaseInOutCubic,
    EaseOutQuart,
    SmoothStep,
}

/// Transition style when advancing from Slide N to Slide N+1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlideTransition {
    None,
    Fade { duration_sec: f32 },
    MagicMove { duration_sec: f32, easing: TransitionEasing },
    SlidePush { duration_sec: f32 },
}

impl Default for SlideTransition {
    fn default() -> Self {
        Self::MagicMove { duration_sec: 0.75, easing: TransitionEasing::EaseInOutCubic }
    }
}

impl SlideTransition {
    pub fn duration_sec(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Fade { duration_sec }
            | Self::MagicMove { duration_sec, .. }
            | Self::SlidePush { duration_sec } => finite_or(duration_sec, 0.5).clamp(0.0, 10.0),
        }
    }
}

/// A single page (print layout) or slide (presentation deck).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_id: Option<String>,
    pub width_pt: f32,
    pub height_pt: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<ColorRgba>,
    pub frames: Vec<Frame>,
    #[serde(default)]
    pub speaker_notes: String,
    pub duration_sec: f32,
    #[serde(default)]
    pub transition: SlideTransition,
}

/// Threaded text story linked across one or more `TextFrame` IDs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Story {
    pub id: String,
    pub name: String,
    pub text: String,
    pub paragraph_style_id: String,
    pub linked_frame_ids: Vec<String>,
}

/// Top-level CoCut Layout & Deck document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutDocument {
    pub id: String,
    pub title: String,
    pub preset: PagePreset,
    pub bleed_pt: f32,
    pub safety_margin_pt: f32,
    pub masters: Vec<MasterPage>,
    pub pages: Vec<Page>,
    pub paragraph_styles: Vec<ParagraphStyle>,
    pub character_styles: Vec<CharacterStyle>,
    pub stories: Vec<Story>,
    pub known_fonts: Vec<String>,
}

impl LayoutDocument {
    /// Create a new document using the given Print or Deck preset with default Master Pages & Styles.
    pub fn new(title: impl Into<String>, preset: PagePreset) -> Self {
        let title_str = title.into();
        let (width_pt, height_pt) = preset.dimensions_pt();
        let is_print = preset.is_print();
        let bg = if is_print { ColorRgba::PAPER_LIGHT } else { ColorRgba::DARK_BG };
        let body_ink = if is_print { ColorRgba::BLACK } else { ColorRgba::rgb(232, 235, 240) };
        let muted_ink = if is_print { ColorRgba::rgb(96, 104, 118) } else { ColorRgba::MUTED_GRAY };

        let paragraph_styles = default_paragraph_styles(body_ink, muted_ink);
        let character_styles = paragraph_styles.iter().map(|p| p.character.clone()).collect();

        let default_master = MasterPage {
            id: "master-default".into(),
            name: if is_print { "A-Editorial Master".into() } else { "A-Deck Dark Master".into() },
            margins: if is_print {
                Margins { top: 54.0, right: 44.0, bottom: 54.0, left: 44.0 }
            } else {
                Margins { top: 44.0, right: 56.0, bottom: 44.0, left: 56.0 }
            },
            columns: ColumnGuides { count: if is_print { 2 } else { 3 }, gutter_pt: 18.0 },
            background: bg,
            header_text: Some("{title}".into()),
            footer_text: Some("Page {page} / {total}".into()),
            header_color: muted_ink,
            frames: vec![],
        };

        let cover_master = MasterPage {
            id: "master-cover".into(),
            name: "B-Clean Cover Master".into(),
            margins: Margins { top: 40.0, right: 48.0, bottom: 40.0, left: 48.0 },
            columns: ColumnGuides { count: 1, gutter_pt: 0.0 },
            background: ColorRgba::DARK_BG,
            header_text: None,
            footer_text: None,
            header_color: ColorRgba::MUTED_GRAY,
            frames: vec![],
        };

        let mut title_frame = Frame::text_frame(
            "frame-p1-title",
            "Title Headline",
            RectF::new(56.0, 72.0, (width_pt - 112.0).max(80.0), 72.0),
            &title_str,
            "style-title",
        );
        title_frame.semantic_tag = Some("hero.title".into());

        let mut accent_bar = Frame::shape_frame(
            "frame-p1-accent",
            "Accent Rule",
            RectF::new(56.0, 152.0, 120.0, 6.0),
            ShapeKind::RoundedRect { radius_pt: 3.0 },
            ColorRgba::SLATE_COBALT,
        );
        accent_bar.semantic_tag = Some("hero.accent".into());
        accent_bar.z_index = 5;

        let mut body_frame = Frame::text_frame(
            "frame-p1-body",
            "Primary Body",
            RectF::new(
                56.0,
                176.0,
                (width_pt - 112.0).max(80.0),
                (height_pt - 248.0).max(80.0),
            ),
            "Design crisp multi-page magazines, brand guidelines, and smooth presentation decks with master pages, threaded text flow, print preflight, and one-click video narration.",
            "style-body",
        );
        body_frame.semantic_tag = Some("hero.body".into());

        let page1 = Page {
            id: "page-1".into(),
            name: if is_print { "Page 1".into() } else { "Slide 1 — Opening".into() },
            master_id: Some(default_master.id.clone()),
            width_pt,
            height_pt,
            background: None,
            frames: vec![accent_bar, title_frame, body_frame],
            speaker_notes: "Welcome everyone. Today we are walking through the creative direction and launch plan.".into(),
            duration_sec: 5.0,
            transition: SlideTransition::default(),
        };

        Self {
            id: "doc-layout-1".into(),
            title: title_str,
            preset,
            bleed_pt: preset.default_bleed_pt(),
            safety_margin_pt: 18.0,
            masters: vec![default_master, cover_master],
            pages: vec![page1],
            paragraph_styles,
            character_styles,
            stories: vec![],
            known_fonts: default_known_fonts(),
        }
    }

    /// Build a rich 3-slide starter presentation deck showcasing Magic Move, charts, and speaker notes.
    pub fn sample_pitch_deck(title: impl Into<String>) -> Self {
        let mut doc = Self::new(title, PagePreset::Deck16x9);
        if let Some(p1) = doc.pages.first_mut() {
            p1.speaker_notes = "Welcome to CoCut Layout and Deck. Let us walk through our Q4 creative roadmap in sixty seconds.".into();
        }

        let mut slide2_title = Frame::text_frame(
            "frame-p2-title",
            "Section Title",
            RectF::new(56.0, 48.0, 520.0, 54.0),
            "Performance & Growth",
            "style-heading",
        );
        slide2_title.semantic_tag = Some("hero.title".into());

        let mut slide2_accent = Frame::shape_frame(
            "frame-p2-accent",
            "Accent Rule",
            RectF::new(56.0, 108.0, 220.0, 5.0),
            ShapeKind::RoundedRect { radius_pt: 2.5 },
            ColorRgba::WARM_OCHRE,
        );
        slide2_accent.semantic_tag = Some("hero.accent".into());
        slide2_accent.z_index = 5;

        let mut slide2_body = Frame::text_frame(
            "frame-p2-body",
            "Metrics Summary",
            RectF::new(56.0, 134.0, 360.0, 320.0),
            "Unified workflows reduce turnaround time across print, brand systems, and narrated motion decks while staying responsive on everyday laptops.",
            "style-body",
        );
        slide2_body.semantic_tag = Some("hero.body".into());

        let slide2_chart = Frame {
            id: "frame-p2-chart".into(),
            semantic_tag: Some("metrics.chart".into()),
            name: "Quarterly Velocity".into(),
            bounds: RectF::new(456.0, 126.0, 448.0, 332.0),
            rotation_deg: 0.0,
            opacity: 1.0,
            z_index: 12,
            locked: false,
            visible: true,
            kind: FrameKind::Chart(ChartFrameData {
                chart_kind: ChartKind::Bar,
                title: "Export Speed Index".into(),
                labels: vec!["Q1".into(), "Q2".into(), "Q3".into(), "Q4".into()],
                values: vec![38.0, 56.0, 78.0, 96.0],
                accent: ColorRgba::SLATE_COBALT,
                secondary: ColorRgba::SAGE_FILM,
                text_color: ColorRgba::rgb(232, 235, 240),
            }),
        };

        doc.pages.push(Page {
            id: "page-2".into(),
            name: "Slide 2 — Metrics".into(),
            master_id: Some("master-default".into()),
            width_pt: 960.0,
            height_pt: 540.0,
            background: None,
            frames: vec![slide2_accent, slide2_title, slide2_body, slide2_chart],
            speaker_notes: "Here is our quarterly velocity. Notice how the title and accent bar morph smoothly into place while our export speed index scales across all four quarters.".into(),
            duration_sec: 6.0,
            transition: SlideTransition::MagicMove { duration_sec: 0.8, easing: TransitionEasing::EaseInOutCubic },
        });

        let mut slide3_title = Frame::text_frame(
            "frame-p3-title",
            "Closing Title",
            RectF::new(160.0, 150.0, 640.0, 68.0),
            "Ready for Press & Screen",
            "style-title",
        );
        slide3_title.semantic_tag = Some("hero.title".into());

        let mut slide3_accent = Frame::shape_frame(
            "frame-p3-accent",
            "Closing Bar",
            RectF::new(360.0, 232.0, 240.0, 6.0),
            ShapeKind::RoundedRect { radius_pt: 3.0 },
            ColorRgba::SAGE_FILM,
        );
        slide3_accent.semantic_tag = Some("hero.accent".into());
        slide3_accent.z_index = 5;

        let slide3_table = Frame {
            id: "frame-p3-table".into(),
            semantic_tag: Some("summary.table".into()),
            name: "Deliverables Table".into(),
            bounds: RectF::new(160.0, 266.0, 640.0, 190.0),
            rotation_deg: 0.0,
            opacity: 1.0,
            z_index: 12,
            locked: false,
            visible: true,
            kind: FrameKind::Table(TableFrameData {
                headers: vec!["Output".into(), "Standard".into(), "Status".into()],
                rows: vec![
                    vec!["Print PDF".into(), "PDF 1.4 + Bleed + Crop".into(), "Ready".into()],
                    vec!["Vector SVG".into(), "Scalable 1.1".into(), "Ready".into()],
                    vec!["Narrated Video".into(), "Edit Timeline JSON".into(), "Ready".into()],
                ],
                header_fill: ColorRgba::rgb(42, 48, 60),
                stripe_fill: ColorRgba::rgb(31, 35, 44),
                border_color: ColorRgba::rgb(64, 71, 86),
                text_color: ColorRgba::rgb(232, 235, 240),
                font_size_pt: 11.0,
            }),
        };

        doc.pages.push(Page {
            id: "page-3".into(),
            name: "Slide 3 — Deliverables".into(),
            master_id: Some("master-default".into()),
            width_pt: 960.0,
            height_pt: 540.0,
            background: None,
            frames: vec![slide3_accent, slide3_title, slide3_table],
            speaker_notes: "With a single click we can deliver press-ready PDFs with bleed and crop marks, clean SVGs, or hand the entire deck straight to CoCut Edit as a narrated video timeline.".into(),
            duration_sec: 5.5,
            transition: SlideTransition::Fade { duration_sec: 0.5 },
        });

        doc
    }

    /// Find a Master Page by ID.
    pub fn find_master(&self, master_id: &str) -> Option<&MasterPage> {
        self.masters.iter().find(|m| m.id == master_id)
    }

    /// Find a Paragraph Style by ID, falling back to the first available style.
    pub fn find_paragraph_style(&self, style_id: &str) -> Option<&ParagraphStyle> {
        self.paragraph_styles
            .iter()
            .find(|s| s.id == style_id)
            .or_else(|| self.paragraph_styles.first())
    }

    /// Apply a Master Page ID to `page_index` (or pass `None` to detach master).
    pub fn apply_master(&mut self, page_index: usize, master_id: Option<&str>) -> Result<(), String> {
        if page_index >= self.pages.len() {
            return Err(format!("page index {page_index} out of bounds (pages: {})", self.pages.len()));
        }
        if let Some(mid) = master_id {
            if self.find_master(mid).is_none() {
                return Err(format!("master page `{mid}` not found"));
            }
        }
        self.pages[page_index].master_id = master_id.map(str::to_owned);
        Ok(())
    }

    /// Append a new blank or titled slide/page inheriting the document's dimensions and default master.
    pub fn add_slide(
        &mut self,
        name: impl Into<String>,
        title_text: Option<&str>,
        speaker_notes: Option<&str>,
        master_id: Option<&str>,
    ) -> usize {
        let (width_pt, height_pt) = self.preset.dimensions_pt();
        let idx = self.pages.len();
        let page_num = idx + 1;
        let resolved_master = master_id
            .filter(|id| self.find_master(id).is_some())
            .map(str::to_owned)
            .or_else(|| self.masters.first().map(|m| m.id.clone()));

        let mut frames = Vec::new();
        if let Some(title) = title_text {
            let mut tf = Frame::text_frame(
                format!("frame-p{page_num}-title"),
                "Slide Title",
                RectF::new(56.0, 56.0, (width_pt - 112.0).max(80.0), 64.0),
                title,
                "style-title",
            );
            tf.semantic_tag = Some("hero.title".into());
            frames.push(tf);
        }

        self.pages.push(Page {
            id: format!("page-{page_num}"),
            name: name.into(),
            master_id: resolved_master,
            width_pt,
            height_pt,
            background: None,
            frames,
            speaker_notes: speaker_notes.unwrap_or_default().to_owned(),
            duration_sec: 5.0,
            transition: SlideTransition::default(),
        });
        idx
    }

    /// Effective background color of `page_index` (page override -> master -> paper/dark default).
    pub fn effective_page_background(&self, page_index: usize) -> ColorRgba {
        let Some(page) = self.pages.get(page_index) else {
            return ColorRgba::DARK_BG;
        };
        if let Some(bg) = page.background {
            return bg;
        }
        if let Some(mid) = page.master_id.as_deref() {
            if let Some(master) = self.find_master(mid) {
                return master.background;
            }
        }
        if self.preset.is_print() { ColorRgba::PAPER_LIGHT } else { ColorRgba::DARK_BG }
    }

    /// Effective margins and column guides for `page_index`.
    pub fn effective_page_guides(&self, page_index: usize) -> (Margins, ColumnGuides) {
        if let Some(page) = self.pages.get(page_index) {
            if let Some(mid) = page.master_id.as_deref() {
                if let Some(master) = self.find_master(mid) {
                    return (master.margins, master.columns);
                }
            }
        }
        (Margins::default(), ColumnGuides::default())
    }

    /// Compute column guide rectangles in page coordinates for `page_index`.
    pub fn page_column_rects(&self, page_index: usize) -> Vec<RectF> {
        let Some(page) = self.pages.get(page_index) else {
            return Vec::new();
        };
        let (margins, cols) = self.effective_page_guides(page_index);
        let content_x = finite_or(margins.left, 0.0).max(0.0);
        let content_y = finite_or(margins.top, 0.0).max(0.0);
        let content_w = (page.width_pt - margins.left - margins.right).max(1.0);
        let content_h = (page.height_pt - margins.top - margins.bottom).max(1.0);
        subdivide_columns(RectF::new(content_x, content_y, content_w, content_h), cols.count, cols.gutter_pt)
    }

    /// Resolve all visible frames for `page_index`, merging inherited Master Page frames,
    /// expanded dynamic header/footer `{page}/{total}` frames, and page-local frames sorted by `z_index`.
    pub fn resolve_page_frames(&self, page_index: usize) -> Vec<Frame> {
        let Some(page) = self.pages.get(page_index) else {
            return Vec::new();
        };
        let total_pages = self.pages.len().max(1);
        let page_num = page_index + 1;
        let mut out = Vec::new();

        if let Some(mid) = page.master_id.as_deref() {
            if let Some(master) = self.find_master(mid) {
                for mf in &master.frames {
                    if !mf.visible {
                        continue;
                    }
                    let mut cloned = mf.clone();
                    cloned.z_index = cloned.z_index.saturating_sub(1000);
                    if let FrameKind::Text(ref mut td) = cloned.kind {
                        td.text = expand_master_tokens(&td.text, page_num, total_pages, &self.title);
                    }
                    out.push(cloned);
                }

                if let Some(header_tpl) = master.header_text.as_deref() {
                    let expanded = expand_master_tokens(header_tpl, page_num, total_pages, &self.title);
                    if !expanded.trim().is_empty() {
                        let y = (master.margins.top * 0.35).clamp(10.0, 32.0);
                        let w = (page.width_pt - master.margins.left - master.margins.right).max(40.0);
                        let mut hf = Frame::text_frame(
                            format!("master-header-p{page_num}"),
                            "Master Header",
                            RectF::new(master.margins.left, y, w, 18.0),
                            expanded,
                            "style-caption",
                        );
                        hf.z_index = -500;
                        hf.locked = true;
                        out.push(hf);
                    }
                }

                if let Some(footer_tpl) = master.footer_text.as_deref() {
                    let expanded = expand_master_tokens(footer_tpl, page_num, total_pages, &self.title);
                    if !expanded.trim().is_empty() {
                        let y = (page.height_pt - (master.margins.bottom * 0.55).clamp(16.0, 34.0)).max(8.0);
                        let w = (page.width_pt - master.margins.left - master.margins.right).max(40.0);
                        let mut ff = Frame::text_frame(
                            format!("master-footer-p{page_num}"),
                            "Master Footer",
                            RectF::new(master.margins.left, y, w, 18.0),
                            expanded,
                            "style-caption",
                        );
                        ff.z_index = -500;
                        ff.locked = true;
                        out.push(ff);
                    }
                }
            }
        }

        for frame in &page.frames {
            if frame.visible {
                out.push(frame.clone());
            }
        }

        out.sort_by_key(|f| f.z_index);
        out
    }
}

/// Expand `{page}`, `{total}`, and `{title}` placeholders inside Master Page text.
pub fn expand_master_tokens(template: &str, page_num_1based: usize, total_pages: usize, doc_title: &str) -> String {
    template
        .replace("{page}", &page_num_1based.to_string())
        .replace("{total}", &total_pages.to_string())
        .replace("{title}", doc_title)
}

/// Split `bounds` horizontally into `columns` equal-width columns separated by `gutter_pt`.
pub fn subdivide_columns(bounds: RectF, columns: u32, gutter_pt: f32) -> Vec<RectF> {
    let rect = bounds.sanitized();
    let count = columns.clamp(1, 16);
    let gutter = finite_or(gutter_pt, 0.0).max(0.0);
    let total_gutter = gutter * (count.saturating_sub(1)) as f32;
    let col_w = ((rect.width - total_gutter) / count as f32).max(1.0);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let x = rect.x + (col_w + gutter) * i as f32;
        out.push(RectF::new(x, rect.y, col_w, rect.height));
    }
    out
}

pub(crate) fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

pub(crate) fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

fn default_known_fonts() -> Vec<String> {
    vec![
        "Helvetica".into(),
        "Inter".into(),
        "Times-Roman".into(),
        "Courier".into(),
        "Georgia".into(),
        "JetBrains Mono".into(),
    ]
}

fn default_paragraph_styles(body_ink: ColorRgba, muted_ink: ColorRgba) -> Vec<ParagraphStyle> {
    vec![
        ParagraphStyle {
            id: "style-title".into(),
            name: "Display Title".into(),
            character: CharacterStyle {
                id: "char-title".into(),
                name: "Display Title".into(),
                font_family: "Inter".into(),
                font_size_pt: 32.0,
                bold: true,
                italic: false,
                letter_spacing_pt: -0.4,
                color: body_ink,
            },
            line_height_mult: 1.18,
            space_before_pt: 0.0,
            space_after_pt: 12.0,
            first_line_indent_pt: 0.0,
            align: TextAlign::Left,
            hyphenate: false,
        },
        ParagraphStyle {
            id: "style-heading".into(),
            name: "Section Heading".into(),
            character: CharacterStyle {
                id: "char-heading".into(),
                name: "Section Heading".into(),
                font_family: "Inter".into(),
                font_size_pt: 20.0,
                bold: true,
                italic: false,
                letter_spacing_pt: -0.2,
                color: body_ink,
            },
            line_height_mult: 1.25,
            space_before_pt: 6.0,
            space_after_pt: 8.0,
            first_line_indent_pt: 0.0,
            align: TextAlign::Left,
            hyphenate: false,
        },
        ParagraphStyle {
            id: "style-body".into(),
            name: "Editorial Body".into(),
            character: CharacterStyle {
                id: "char-body".into(),
                name: "Editorial Body".into(),
                font_family: "Helvetica".into(),
                font_size_pt: 11.5,
                bold: false,
                italic: false,
                letter_spacing_pt: 0.0,
                color: body_ink,
            },
            line_height_mult: 1.42,
            space_before_pt: 0.0,
            space_after_pt: 6.0,
            first_line_indent_pt: 0.0,
            align: TextAlign::Left,
            hyphenate: true,
        },
        ParagraphStyle {
            id: "style-caption".into(),
            name: "Caption / Running Head".into(),
            character: CharacterStyle {
                id: "char-caption".into(),
                name: "Caption".into(),
                font_family: "Helvetica".into(),
                font_size_pt: 9.0,
                bold: false,
                italic: false,
                letter_spacing_pt: 0.2,
                color: muted_ink,
            },
            line_height_mult: 1.3,
            space_before_pt: 0.0,
            space_after_pt: 2.0,
            first_line_indent_pt: 0.0,
            align: TextAlign::Left,
            hyphenate: false,
        },
    ]
}
