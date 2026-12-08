use crate::model::{OutlineEntry, RawPage};
use anyhow::{Context, Result};
use rkyv::{rancor::Error as RkyvError, Archive, Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct CachedBookGeometry {
    pub schema_version: u16,
    pub total_source_pages: u32,
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    pub outline: Vec<OutlineEntry>,
    pub pages: Vec<RawPage>,
}

pub fn save_raw_geometry(book_dir: &Path, geom: &CachedBookGeometry) -> Result<()> {
    fs::create_dir_all(book_dir)
        .with_context(|| format!("Failed creating {}", book_dir.display()))?;

    let aligned_bytes = rkyv::to_bytes::<RkyvError>(geom)
        .map_err(|e| anyhow::anyhow!("rkyv serialize error: {e}"))?;

    let compressed = zstd::encode_all(aligned_bytes.as_slice(), 3)
        .context("Failed to zstd-compress raw_geometry.rkyv")?;

    let target = book_dir.join("raw_geometry.rkyv");
    let tmp = book_dir.join("raw_geometry.rkyv.tmp");

    {
        let mut f = File::create(&tmp)?;
        f.write_all(&compressed)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, &target)?;
    Ok(())
}

pub fn load_raw_geometry(book_dir: &Path) -> Result<CachedBookGeometry> {
    let path = book_dir.join("raw_geometry.rkyv");
    let mut f = File::open(&path)
        .with_context(|| format!("Missing geometry cache at {}", path.display()))?;
    let mut compressed = Vec::new();
    f.read_to_end(&mut compressed)?;

    let raw_bytes = zstd::decode_all(compressed.as_slice())
        .context("Failed to decompress raw_geometry.rkyv")?;

    let mut aligned = rkyv::util::AlignedVec::<16>::with_capacity(raw_bytes.len());
    aligned.extend_from_slice(&raw_bytes);

    let geom = rkyv::from_bytes::<CachedBookGeometry, RkyvError>(&aligned)
        .map_err(|e| anyhow::anyhow!("rkyv deserialize/validation error: {e}"))?;
    Ok(geom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        NormRect, PageOrigin, RawHorizontalRule, RawImageObj, RawPathObj, RawTextSpan,
    };

    #[test]
    fn round_trips_cached_book_geometry() -> Result<()> {
        let test_dir = std::env::temp_dir().join(format!("vellum_geom_test_{}", std::process::id()));
        if test_dir.exists() {
            fs::remove_dir_all(&test_dir)?;
        }

        let geom = CachedBookGeometry {
            schema_version: 1,
            total_source_pages: 2,
            title: "Test Monograph".to_string(),
            author: Some("Ada Lovelace".to_string()),
            language: "en".to_string(),
            outline: vec![OutlineEntry {
                title: "Chapter 1".to_string(),
                level: 1,
                page_index: 0,
                dest_y_norm: Some(0.12),
            }],
            pages: vec![
                RawPage {
                    page_index: 0,
                    width_pt: 612.0,
                    height_pt: 792.0,
                    spans: vec![RawTextSpan {
                        text: "Hello, Vellum!".to_string(),
                        rect: NormRect::new_clamped(0.1, 0.2, 0.5, 0.24),
                        font_size_pt: 11.5,
                        font_name: "Literata".to_string(),
                        is_bold: false,
                        is_italic: true,
                        is_monospace: false,
                        is_invisible: false,
                        rotation_deg: 0.0,
                    }],
                    horizontal_rules: vec![RawHorizontalRule {
                        x0: 0.1,
                        x1: 0.9,
                        y: 0.85,
                    }],
                    images: vec![RawImageObj {
                        rect: NormRect::new_clamped(0.2, 0.3, 0.8, 0.6),
                        pixel_width: 1024,
                        pixel_height: 768,
                    }],
                    paths: vec![RawPathObj {
                        rect: NormRect::new_clamped(0.1, 0.85, 0.9, 0.851),
                        is_stroked: true,
                        is_filled: false,
                        is_horizontal_rule: true,
                        is_vertical_rule: false,
                        segment_count: 1,
                    }],
                    max_image_coverage: 0.18,
                    origin: PageOrigin::DigitalPdf,
                },
                RawPage {
                    page_index: 1,
                    width_pt: 612.0,
                    height_pt: 792.0,
                    spans: Vec::new(),
                    horizontal_rules: Vec::new(),
                    images: Vec::new(),
                    paths: Vec::new(),
                    max_image_coverage: 0.0,
                    origin: PageOrigin::OfflineOcr,
                },
            ],
        };

        save_raw_geometry(&test_dir, &geom)?;
        assert!(test_dir.join("raw_geometry.rkyv").exists());
        assert!(!test_dir.join("raw_geometry.rkyv.tmp").exists());

        let loaded = load_raw_geometry(&test_dir)?;
        assert_eq!(loaded, geom);

        fs::remove_dir_all(&test_dir)?;
        Ok(())
    }
}
