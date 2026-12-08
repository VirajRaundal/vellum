use crate::model::{NormRect, OutlineEntry, RawPage};
use anyhow::Result;

pub mod pdfium;
pub mod pdfium_extract;

pub struct RgbaBuffer {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

pub trait PdfBackend: Send + Sync {
    fn page_count(&self) -> Result<u32>;
    fn extract_outline(&self) -> Result<Vec<OutlineEntry>>;
    fn extract_page_geometry(&self, page_index: u32) -> Result<RawPage>;
    fn render_page_region(
        &self,
        page_index: u32,
        crop_norm: Option<NormRect>,
        dpi: u16,
    ) -> Result<RgbaBuffer>;
}
