/// Normalized `[0.0, 1.0]` top-left PDF rectangle (`x0, y0, x1, y1`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NormRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// PDF outline / table-of-contents entry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutlineEntry {
    pub title: String,
    pub page_index: u32,
    pub depth: u16,
}

/// Raw extracted page geometry placeholder (populated in pipeline stages).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawPage {
    pub page_index: u32,
    pub width_pt: f32,
    pub height_pt: f32,
}
