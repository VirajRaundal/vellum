use rkyv::{Archive, Deserialize as RkyvDeserialize, Serialize as RkyvSerialize};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Normalized top-left coordinates in `[0.0, 1.0]` relative to page width/height.
#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, Copy, PartialEq,
)]
pub struct NormRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl NormRect {
    pub fn full_page() -> Self {
        Self {
            x0: 0.0,
            y0: 0.0,
            x1: 1.0,
            y1: 1.0,
        }
    }

    pub fn new_clamped(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self {
            x0: x0.min(x1).clamp(0.0, 1.0),
            y0: y0.min(y1).clamp(0.0, 1.0),
            x1: x0.max(x1).clamp(0.0, 1.0),
            y1: y0.max(y1).clamp(0.0, 1.0),
        }
    }

    pub fn width(&self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }

    pub fn area(&self) -> f32 {
        self.width() * self.height()
    }

    pub fn x_center(&self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }

    pub fn y_center(&self) -> f32 {
        (self.y0 + self.y1) * 0.5
    }

    pub fn union(&self, other: NormRect) -> NormRect {
        NormRect {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    pub fn contains_center(&self, inner: NormRect) -> bool {
        let cx = inner.x_center();
        let cy = inner.y_center();
        cx >= self.x0 && cx <= self.x1 && cy >= self.y0 && cy <= self.y1
    }
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq,
)]
pub enum PageOrigin {
    DigitalPdf,
    OfflineOcr,
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, PartialEq,
)]
pub struct RawTextSpan {
    pub text: String,
    pub rect: NormRect,
    pub font_size_pt: f32,
    pub font_name: String,
    pub is_bold: bool,
    pub is_italic: bool,
    pub is_monospace: bool,
    pub is_invisible: bool,
    pub rotation_deg: f32,
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, Copy, PartialEq,
)]
pub struct RawHorizontalRule {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, PartialEq,
)]
pub struct RawImageObj {
    pub rect: NormRect,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, PartialEq,
)]
pub struct RawPathObj {
    pub rect: NormRect,
    pub is_stroked: bool,
    pub is_filled: bool,
    pub is_horizontal_rule: bool,
    pub is_vertical_rule: bool,
    pub segment_count: u32,
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, PartialEq,
)]
pub struct RawPage {
    pub page_index: u32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub spans: Vec<RawTextSpan>,
    pub horizontal_rules: Vec<RawHorizontalRule>,
    pub images: Vec<RawImageObj>,
    pub paths: Vec<RawPathObj>,
    pub max_image_coverage: f32,
    pub origin: PageOrigin,
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Serialize, Deserialize, Debug, Clone, PartialEq,
)]
pub struct OutlineEntry {
    pub title: String,
    pub level: u8,
    pub page_index: u32,
    pub dest_y_norm: Option<f32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LayoutProfile {
    Auto,
    Novel,
    AcademicMultiColumn,
    TechnicalPreserveCode,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ReflowConfig {
    pub profile: LayoutProfile,
    pub crop_rect: NormRect,
    pub strip_headers_footers: bool,
    pub dehyphenate: bool,
    pub paragraph_gap_multiplier: f32,
    pub extract_hybrid_figures: bool,
    pub detect_footnotes: bool,
}

impl Default for ReflowConfig {
    fn default() -> Self {
        Self {
            profile: LayoutProfile::Auto,
            crop_rect: NormRect::full_page(),
            strip_headers_footers: true,
            dehyphenate: true,
            paragraph_gap_multiplier: 1.35,
            extract_hybrid_figures: true,
            detect_footnotes: true,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HybridKind {
    Figure,
    Table,
    Equation,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpanStyle {
    Normal,
    Italic,
    Bold,
    BoldItalic,
    Monospace,
    Superscript,
    FootnoteRef { footnote_id: String },
}

/// Byte/UTF-16 offsets into `block.text` (UTF-16 code units matching Dart String indexing).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct InlineSpan {
    pub start: u32,
    pub end: u32,
    pub style: SpanStyle,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SourceAnchor {
    pub page: u32,
    pub rect: NormRect,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SemanticBlock {
    Heading {
        id: u32,
        level: u8,
        text: String,
        source_map: Vec<SourceAnchor>,
    },
    Paragraph {
        id: u32,
        text: String,
        spans: Vec<InlineSpan>,
        indent: bool,
        source_map: Vec<SourceAnchor>,
    },
    Blockquote {
        id: u32,
        text: String,
        spans: Vec<InlineSpan>,
        source_map: Vec<SourceAnchor>,
    },
    CodeBlock {
        id: u32,
        text: String,
        preserve_newlines: bool,
        source_map: Vec<SourceAnchor>,
    },
    HybridFigure {
        id: u32,
        kind: HybridKind,
        source_page: u32,
        crop_rect: NormRect,
        aspect_ratio: f32,
        invert_in_dark_mode: bool,
        caption: Option<String>,
        source_map: Vec<SourceAnchor>,
    },
    SceneBreak {
        id: u32,
        glyph: Option<String>,
    },
}

impl SemanticBlock {
    pub fn id(&self) -> u32 {
        match self {
            Self::Heading { id, .. }
            | Self::Paragraph { id, .. }
            | Self::Blockquote { id, .. }
            | Self::CodeBlock { id, .. }
            | Self::HybridFigure { id, .. }
            | Self::SceneBreak { id, .. } => *id,
        }
    }

    pub fn set_id(&mut self, new_id: u32) {
        match self {
            Self::Heading { id, .. }
            | Self::Paragraph { id, .. }
            | Self::Blockquote { id, .. }
            | Self::CodeBlock { id, .. }
            | Self::HybridFigure { id, .. }
            | Self::SceneBreak { id, .. } => *id = new_id,
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Heading { text, .. }
            | Self::Paragraph { text, .. }
            | Self::Blockquote { text, .. }
            | Self::CodeBlock { text, .. } => text,
            Self::HybridFigure { caption, .. } => caption.as_deref().unwrap_or(""),
            Self::SceneBreak { .. } => "",
        }
    }

    pub fn source_map(&self) -> &[SourceAnchor] {
        match self {
            Self::Heading { source_map, .. }
            | Self::Paragraph { source_map, .. }
            | Self::Blockquote { source_map, .. }
            | Self::CodeBlock { source_map, .. }
            | Self::HybridFigure { source_map, .. } => source_map,
            Self::SceneBreak { .. } => &[],
        }
    }

    pub fn first_source_page(&self) -> Option<u32> {
        self.source_map().first().map(|a| a.page)
    }

    pub fn word_count(&self) -> u32 {
        self.text().split_whitespace().count() as u32
    }

    /// Promotes a `Paragraph` (or `Blockquote`) into a `Heading` in place.
    pub fn promote_to_heading(&mut self, level: u8) -> bool {
        match self {
            Self::Paragraph {
                id,
                text,
                source_map,
                ..
            }
            | Self::Blockquote {
                id,
                text,
                source_map,
                ..
            } => {
                *self = Self::Heading {
                    id: *id,
                    level,
                    text: std::mem::take(text),
                    source_map: std::mem::take(source_map),
                };
                true
            }
            Self::Heading { level: existing, .. } => {
                *existing = level;
                true
            }
            Self::CodeBlock { .. } | Self::HybridFigure { .. } | Self::SceneBreak { .. } => false,
        }
    }

    pub fn referenced_footnote_ids(&self) -> Vec<&str> {
        let spans = match self {
            Self::Paragraph { spans, .. } | Self::Blockquote { spans, .. } => spans.as_slice(),
            _ => return Vec::new(),
        };
        spans
            .iter()
            .filter_map(|span| match &span.style {
                SpanStyle::FootnoteRef { footnote_id } => Some(footnote_id.as_str()),
                _ => None,
            })
            .collect()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FootnotePayload {
    pub marker: String,
    pub text: String,
    pub source_page: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SplitStrategyUsed {
    Tier1PdfOutline,
    Tier2TypographicHeadings,
    Tier3MonolithicChunks,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TocNode {
    pub title: String,
    pub level: u8,
    pub chapter_index: u32,
    pub target_block_id: u32,
    pub children: Vec<TocNode>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ChapterMeta {
    pub chapter_index: u32,
    pub title: String,
    pub word_count: u32,
    pub start_source_page: u32,
    pub file_name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BookManifest {
    pub schema_version: u16,
    pub book_id: String,
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    pub total_source_pages: u32,
    pub total_words: u32,
    pub strategy_used: SplitStrategyUsed,
    pub reflow_config: ReflowConfig,
    pub toc: Vec<TocNode>,
    pub chapters: Vec<ChapterMeta>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ChapterDoc {
    pub chapter_index: u32,
    pub title: String,
    pub word_count: u32,
    pub blocks: Vec<SemanticBlock>,
    pub footnotes: HashMap<String, FootnotePayload>,
}

pub trait WordDictionary {
    fn is_available(&self) -> bool {
        true
    }
    fn contains_word(&self, lower_word: &str) -> bool;
}

impl WordDictionary for HashSet<String> {
    fn contains_word(&self, lower_word: &str) -> bool {
        self.contains(lower_word)
    }
}
