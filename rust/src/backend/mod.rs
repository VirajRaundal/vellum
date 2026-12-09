use crate::model::{OutlineEntry, RawPage};
use anyhow::Result;

pub mod lopdf_extract;

pub trait PdfBackend: Send + Sync {
    fn page_count(&self) -> Result<u32>;
    fn extract_outline(&self) -> Result<Vec<OutlineEntry>>;
    fn extract_page_geometry(&self, page_index: u32) -> Result<RawPage>;
}
