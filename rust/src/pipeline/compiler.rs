use crate::backend::pdfium::get_pdfium;
use crate::backend::pdfium_extract::extract_raw_page_from_pdfium;
use crate::backend::{PdfBackend, RgbaBuffer};
use crate::hybrid::{extract_hybrid_regions_for_page, ExtractedHybridFigure};
use crate::model::{
    ChapterDoc, NormRect, OutlineEntry, RawPage, ReflowConfig, SemanticBlock, SourceAnchor,
    WordDictionary,
};
use crate::pipeline::chapters::{
    compile_chapters_and_manifest, AnnotatedBlock, BlockLayoutMeta, BookMetadataInput,
    ChapterSplitConfig, CompiledBook, ProfileHints,
};
use crate::pipeline::footnotes::extract_and_link_footnotes;
use crate::pipeline::reflow::{
    normalize_and_dehyphenate, profile_document, stitch_paragraphs, strip_headers_and_footers,
};
use crate::pipeline::stage0::{process_raw_page, PageLines, Stage0Config};
use crate::storage::catalog::{
    list_all_active_annotations_raw, remap_annotation_coordinates,
    update_reading_anchor_location_only,
};
use crate::storage::db::VellumDb;
use crate::storage::geometry::CachedBookGeometry;
use anyhow::{Context, Result};
use pdfium_render::prelude::*;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DEHYPHEN_FST: OnceLock<fst::Set<Vec<u8>>> = OnceLock::new();

pub struct FstDictWrapper;

impl WordDictionary for FstDictWrapper {
    fn is_available(&self) -> bool {
        DEHYPHEN_FST.get().is_some()
    }

    fn contains_word(&self, lower_word: &str) -> bool {
        DEHYPHEN_FST
            .get()
            .is_some_and(|set| set.contains(lower_word.as_bytes()))
    }
}

pub fn get_dehyphen_dict() -> &'static dyn WordDictionary {
    &FstDictWrapper
}

pub fn load_dehyphen_fst_from_file(path: &Path) -> Result<()> {
    if DEHYPHEN_FST.get().is_some() {
        return Ok(());
    }
    let compressed = fs::read(path)
        .with_context(|| format!("Failed reading FST dictionary at {}", path.display()))?;
    let raw = zstd::decode_all(compressed.as_slice())
        .context("Failed zstd-decompressing FST dictionary")?;
    let set = fst::Set::new(raw).context("Invalid FST set binary")?;
    let _ = DEHYPHEN_FST.set(set);
    Ok(())
}

pub struct PdfiumDocBackend {
    pdf_path: PathBuf,
}

impl PdfiumDocBackend {
    pub fn new(pdf_path: PathBuf) -> Self {
        Self { pdf_path }
    }
}

impl PdfBackend for PdfiumDocBackend {
    fn page_count(&self) -> Result<u32> {
        let pdfium = get_pdfium()?;
        let doc = pdfium.load_pdf_from_file(&self.pdf_path, None)?;
        Ok(doc.pages().len() as u32)
    }

    fn extract_outline(&self) -> Result<Vec<OutlineEntry>> {
        let pdfium = get_pdfium()?;
        let doc = pdfium.load_pdf_from_file(&self.pdf_path, None)?;
        let mut out = Vec::new();
        for bm in doc.bookmarks().iter() {
            let title = bm.title().unwrap_or_default().trim().to_string();
            if title.is_empty() {
                continue;
            }
            if let Some(dest) = bm.destination() {
                if let Ok(page_idx) = dest.page_index() {
                    out.push(OutlineEntry {
                        title,
                        level: 1,
                        page_index: page_idx as u32,
                        dest_y_norm: None,
                    });
                }
            }
        }
        Ok(out)
    }

    fn extract_page_geometry(&self, page_index: u32) -> Result<RawPage> {
        let s = self
            .pdf_path
            .to_str()
            .context("Invalid UTF-8 in PDF path")?;
        extract_raw_page_from_pdfium(s, page_index)
    }

    fn render_page_region(
        &self,
        page_index: u32,
        crop_norm: Option<NormRect>,
        dpi: u16,
    ) -> Result<RgbaBuffer> {
        let pdfium = get_pdfium()?;
        let doc = pdfium.load_pdf_from_file(&self.pdf_path, None)?;
        let page = doc.pages().get(page_index as PdfPageIndex)?;
        let scale = (dpi as f32 / 72.0).clamp(0.5, 6.0);
        let full_w = (page.width().value * scale).round().max(1.0) as i32;
        let full_h = (page.height().value * scale).round().max(1.0) as i32;

        let cfg = PdfRenderConfig::new()
            .set_target_width(full_w)
            .set_maximum_height(full_h);
        let img = page.render_with_config(&cfg)?.as_image()?.to_rgba8();

        let (img_w, img_h) = img.dimensions();
        if let Some(crop) = crop_norm {
            let x0 = (crop.x0 * img_w as f32).floor().max(0.0) as u32;
            let y0 = (crop.y0 * img_h as f32).floor().max(0.0) as u32;
            let x1 = (crop.x1 * img_w as f32).ceil().min(img_w as f32) as u32;
            let y1 = (crop.y1 * img_h as f32).ceil().min(img_h as f32) as u32;
            let cw = x1.saturating_sub(x0).max(1);
            let ch = y1.saturating_sub(y0).max(1);
            let cropped = image::imageops::crop_imm(&img, x0, y0, cw, ch).to_image();
            Ok(RgbaBuffer {
                width: cw,
                height: ch,
                bytes: cropped.into_raw(),
            })
        } else {
            Ok(RgbaBuffer {
                width: img_w,
                height: img_h,
                bytes: img.into_raw(),
            })
        }
    }
}

pub fn compile_geometry_to_bundle(
    db: Option<&VellumDb>,
    book_id: &str,
    book_dir: &Path,
    source_pdf_path: Option<&Path>,
    geom: &CachedBookGeometry,
    config: &ReflowConfig,
    is_recompile: bool,
) -> Result<CompiledBook> {
    let dict = get_dehyphen_dict();
    let stage0_cfg = Stage0Config {
        allow_multi_column: !matches!(config.profile, crate::model::LayoutProfile::Novel),
        ..Stage0Config::default()
    };

    let mut page_lines: Vec<PageLines> = Vec::with_capacity(geom.pages.len());
    let mut page_figures: Vec<(u32, f32, ExtractedHybridFigure)> = Vec::new();
    let _ = (source_pdf_path, book_dir);

    for raw in &geom.pages {
        let mut page = raw.clone();
        if config.extract_hybrid_figures {
            let figs = extract_hybrid_regions_for_page(&mut page, dict);
            for fig in figs {
                page_figures.push((page.page_index, fig.region.rect.y0, fig));
            }
        }
        page_lines.push(process_raw_page(page, &stage0_cfg));
    }

    let profile = profile_document(&page_lines);
    let all_footnotes = if config.detect_footnotes {
        extract_and_link_footnotes(&mut page_lines, profile.body_font_pt)
    } else {
        Default::default()
    };

    let clean_lines = strip_headers_and_footers(&page_lines, &profile, config);
    let processed_lines = normalize_and_dehyphenate(clean_lines, dict, config.dehyphenate);
    let mut blocks = stitch_paragraphs(processed_lines, &profile, config);

    if !page_figures.is_empty() {
        blocks = interleave_hybrid_figures(blocks, page_figures);
    }

    let annotated = annotate_blocks(&blocks, &profile);
    let mut compiled = compile_chapters_and_manifest(
        BookMetadataInput {
            book_id: book_id.to_string(),
            title: geom.title.clone(),
            author: geom.author.clone(),
            language: geom.language.clone(),
            total_source_pages: geom.total_source_pages,
        },
        annotated,
        &geom.outline,
        &all_footnotes,
        &ProfileHints {
            body_font_pt: profile.body_font_pt,
            body_leading_norm: profile.body_leading_norm,
            page_center_x: 0.50,
        },
        &ChapterSplitConfig::default(),
    );
    compiled.manifest.reflow_config = config.clone();

    write_bundle_atomically(book_dir, &compiled)?;

    if let Some(vellum_db) = db {
        vellum_db.replace_book_fts_index(book_id, &compiled.chapters)?;
        if is_recompile {
            remap_existing_user_anchors(vellum_db, book_id, &compiled)?;
        }
    }

    Ok(compiled)
}

fn interleave_hybrid_figures(
    text_blocks: Vec<SemanticBlock>,
    figures: Vec<(u32, f32, ExtractedHybridFigure)>,
) -> Vec<SemanticBlock> {
    let mut combined: Vec<(u32, f32, SemanticBlock)> = text_blocks
        .into_iter()
        .map(|b| {
            let (p, y) = b
                .source_map()
                .first()
                .map(|a| (a.page, a.rect.y0))
                .unwrap_or((0, 0.0));
            (p, y, b)
        })
        .collect();

    for (page_idx, y0, fig) in figures {
        combined.push((
            page_idx,
            y0,
            SemanticBlock::HybridFigure {
                id: 0,
                kind: fig.region.kind,
                source_page: fig.source_page,
                crop_rect: fig.region.rect,
                aspect_ratio: fig.aspect_ratio,
                invert_in_dark_mode: fig.region.invert_in_dark_mode,
                caption: fig.region.caption_text,
                source_map: vec![SourceAnchor {
                    page: page_idx,
                    rect: fig.region.rect,
                }],
            },
        ));
    }

    combined.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    combined
        .into_iter()
        .enumerate()
        .map(|(i, (_, _, mut blk))| {
            blk.set_id((i + 1) as u32);
            blk
        })
        .collect()
}

fn annotate_blocks(
    blocks: &[SemanticBlock],
    profile: &crate::pipeline::reflow::DocumentProfile,
) -> Vec<AnnotatedBlock> {
    let len = blocks.len();
    (0..len)
        .map(|i| {
            let cur = &blocks[i];
            let cur_a = cur.source_map().first();
            let prev_a = if i > 0 {
                blocks[i - 1].source_map().last()
            } else {
                None
            };
            let next_a = if i + 1 < len {
                blocks[i + 1].source_map().first()
            } else {
                None
            };

            let starts_new_page = match (prev_a, cur_a) {
                (None, _) => true,
                (Some(p), Some(c)) => c.page != p.page,
                _ => false,
            };
            let gap_above_norm = match (prev_a, cur_a) {
                (Some(p), Some(c)) if p.page == c.page => (c.rect.y0 - p.rect.y1).max(0.0),
                _ => profile.body_leading_norm * 3.0,
            };
            let gap_below_norm = match (cur.source_map().last(), next_a) {
                (Some(c), Some(n)) if c.page == n.page => (n.rect.y0 - c.rect.y1).max(0.0),
                _ => profile.body_leading_norm * 2.0,
            };
            let (dominant_font_pt, is_bold) = match cur {
                SemanticBlock::Heading { .. } => (profile.body_font_pt * 1.45, true),
                _ => (profile.body_font_pt, false),
            };
            AnnotatedBlock {
                block: cur.clone(),
                meta: BlockLayoutMeta {
                    dominant_font_pt,
                    is_bold,
                    line_count: ((cur.text().len() / 65) + 1).min(100) as u16,
                    starts_new_page,
                    gap_above_norm,
                    gap_below_norm,
                },
            }
        })
        .collect()
}

/// Reads a zstd-compressed canonical chapter JSON string (falling back to `.json`).
pub fn read_chapter_json_zst(book_dir: &Path, chapter_index: u32) -> Result<String> {
    let chapters_dir = book_dir.join("chapters");
    let zst_path = chapters_dir.join(format!("ch_{:04}.json.zst", chapter_index + 1));
    if zst_path.exists() {
        let compressed = fs::read(&zst_path)
            .with_context(|| format!("Failed reading compressed chapter {}", zst_path.display()))?;
        let raw = zstd::decode_all(compressed.as_slice())
            .with_context(|| format!("Failed decoding zstd chapter {}", zst_path.display()))?;
        return String::from_utf8(raw).context("Invalid UTF-8 in decompressed chapter JSON");
    }

    let legacy_path = chapters_dir.join(format!("ch_{:04}.json", chapter_index + 1));
    fs::read_to_string(&legacy_path)
        .with_context(|| format!("Missing chapter file {}", zst_path.display()))
}

pub fn read_chapter_doc_zst(book_dir: &Path, chapter_index: u32) -> Result<ChapterDoc> {
    let raw = read_chapter_json_zst(book_dir, chapter_index)?;
    serde_json::from_str::<ChapterDoc>(&raw).context("Failed parsing ChapterDoc JSON")
}

/// Writes zstd-compressed chapters atomically into `chapters_tmp` -> `chapters`,
/// removes any legacy `raw_geometry.rkyv` or pre-rasterized `assets/` directory,
/// and writes `manifest.json` strictly last.
fn write_bundle_atomically(book_dir: &Path, compiled: &CompiledBook) -> Result<()> {
    fs::create_dir_all(book_dir)?;
    let stale_geom = book_dir.join("raw_geometry.rkyv");
    if stale_geom.exists() {
        let _ = fs::remove_file(&stale_geom);
    }
    let stale_assets = book_dir.join("assets");
    if stale_assets.exists() {
        let _ = fs::remove_dir_all(&stale_assets);
    }

    let tmp_chapters = book_dir.join("chapters_tmp");
    if tmp_chapters.exists() {
        fs::remove_dir_all(&tmp_chapters)?;
    }
    fs::create_dir_all(&tmp_chapters)?;

    for ch in &compiled.chapters {
        let path = tmp_chapters.join(format!("ch_{:04}.json.zst", ch.chapter_index + 1));
        let json_bytes = serde_json::to_vec(ch)?;
        let compressed = zstd::encode_all(json_bytes.as_slice(), 6)
            .context("Failed zstd-compressing chapter JSON")?;
        let mut f = File::create(&path)?;
        f.write_all(&compressed)?;
        f.sync_all()?;
    }

    let final_chapters = book_dir.join("chapters");
    let old_chapters = book_dir.join("chapters_old");
    if old_chapters.exists() {
        fs::remove_dir_all(&old_chapters)?;
    }
    if final_chapters.exists() {
        fs::rename(&final_chapters, &old_chapters)?;
    }
    fs::rename(&tmp_chapters, &final_chapters)?;
    if old_chapters.exists() {
        fs::remove_dir_all(&old_chapters)?;
    }

    // Write manifest.json strictly last via temp + sync + rename.
    let tmp_manifest = book_dir.join("manifest.json.tmp");
    let final_manifest = book_dir.join("manifest.json");
    {
        let mut f = File::create(&tmp_manifest)?;
        f.write_all(&serde_json::to_vec(&compiled.manifest)?)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_manifest, &final_manifest)?;
    Ok(())
}

fn remap_existing_user_anchors(
    db: &VellumDb,
    book_id: &str,
    compiled: &CompiledBook,
) -> Result<()> {
    if let Some(anchor) = crate::storage::catalog::get_reading_anchor(db, book_id)? {
        if let Some(src) = anchor
            .source_anchor_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<SourceAnchor>(s).ok())
        {
            if let Some((ch_idx, blk_id)) = find_closest_block(compiled, &src) {
                let ratio = if compiled.chapters.is_empty() {
                    anchor.progress_ratio
                } else {
                    ((ch_idx as f64 + 0.5) / compiled.chapters.len() as f64).clamp(0.0, 1.0)
                };
                update_reading_anchor_location_only(
                    db,
                    book_id,
                    ch_idx,
                    blk_id,
                    0,
                    ratio,
                    anchor.source_anchor_json.as_deref(),
                )?;
            }
        }
    }

    for ann in list_all_active_annotations_raw(db, book_id)? {
        let anchors: Vec<SourceAnchor> =
            serde_json::from_str(&ann.source_anchors_json).unwrap_or_default();
        if let Some(first_src) = anchors.first() {
            if let Some((ch_idx, start_blk_id)) = find_closest_block(compiled, first_src) {
                let end_blk_id = anchors
                    .last()
                    .and_then(|last_src| find_closest_block(compiled, last_src))
                    .filter(|(c, _)| *c == ch_idx)
                    .map(|(_, b)| b)
                    .unwrap_or(start_blk_id);
                remap_annotation_coordinates(
                    db,
                    &ann.annotation_id,
                    ch_idx,
                    start_blk_id,
                    ann.start_utf16,
                    end_blk_id,
                    ann.end_utf16,
                )?;
            }
        }
    }
    Ok(())
}

fn find_closest_block(compiled: &CompiledBook, target: &SourceAnchor) -> Option<(u32, u32)> {
    let mut best: Option<(u32, u32, f32)> = None;
    for ch in &compiled.chapters {
        for blk in &ch.blocks {
            for anc in blk.source_map() {
                let page_diff = (anc.page as i64 - target.page as i64).unsigned_abs() as f32;
                let dist = page_diff * 10.0
                    + (anc.rect.y_center() - target.rect.y_center()).abs()
                    + (anc.rect.x_center() - target.rect.x_center()).abs() * 0.25;
                if best.is_none_or(|(_, _, d)| dist < d) {
                    best = Some((ch.chapter_index, blk.id(), dist));
                }
            }
        }
    }
    best.map(|(ch, blk, _)| (ch, blk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PageOrigin, RawTextSpan};
    use crate::storage::catalog::{get_reading_anchor, upsert_imported_book, ImportBookInput};

    fn raw_span(text: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> RawTextSpan {
        RawTextSpan {
            text: text.to_string(),
            rect: NormRect::new_clamped(x0, y0, x1, y1),
            font_size_pt: 11.0,
            font_name: "Literata".to_string(),
            is_bold: false,
            is_italic: false,
            is_monospace: false,
            is_invisible: false,
            rotation_deg: 0.0,
        }
    }

    #[test]
    fn compiles_bundle_atomically_updates_fts_and_remaps_anchors() -> Result<()> {
        let base = std::env::temp_dir().join(format!("vellum_compiler_{}", std::process::id()));
        if base.exists() {
            fs::remove_dir_all(&base)?;
        }
        let book_dir = base.join("book-1");
        let db_path = base.join("vellum.db");

        let db = VellumDb::open(&db_path)?;
        upsert_imported_book(
            &db,
            &ImportBookInput {
                book_id: "book-1".into(),
                content_sha256: "sha1".into(),
                title: "Compiler Test".into(),
                author: None,
                language: "en".into(),
                total_source_pages: 2,
                total_chapters: 1,
                total_words: 20,
                cover_rel_path: None,
                source_pdf_archived: false,
                reflow_config_json: "{}".into(),
            },
        )?;

        let src_json = serde_json::to_string(&SourceAnchor {
            page: 1,
            rect: NormRect::new_clamped(0.12, 0.30, 0.88, 0.32),
        })?;
        db.save_reading_anchor("book-1", 0, 99, 0, 0.5, Some(&src_json))?;

        let geom = CachedBookGeometry {
            schema_version: 1,
            total_source_pages: 2,
            title: "Compiler Test".into(),
            author: None,
            language: "en".into(),
            outline: Vec::new(),
            pages: vec![
                RawPage {
                    page_index: 0,
                    width_pt: 612.0,
                    height_pt: 792.0,
                    spans: vec![raw_span("First page opening paragraph.", 0.12, 0.20, 0.88, 0.22)],
                    horizontal_rules: Vec::new(),
                    images: Vec::new(),
                    paths: Vec::new(),
                    max_image_coverage: 0.0,
                    origin: PageOrigin::DigitalPdf,
                },
                RawPage {
                    page_index: 1,
                    width_pt: 612.0,
                    height_pt: 792.0,
                    spans: vec![raw_span("Second page quantum anchor target.", 0.12, 0.30, 0.88, 0.32)],
                    horizontal_rules: Vec::new(),
                    images: Vec::new(),
                    paths: Vec::new(),
                    max_image_coverage: 0.0,
                    origin: PageOrigin::DigitalPdf,
                },
            ],
        };

        let compiled = compile_geometry_to_bundle(
            Some(&db),
            "book-1",
            &book_dir,
            None,
            &geom,
            &ReflowConfig::default(),
            true,
        )?;

        assert!(book_dir.join("manifest.json").exists());
        assert!(book_dir.join("chapters/ch_0001.json.zst").exists());
        assert!(!book_dir.join("chapters/ch_0001.json").exists());
        assert!(!book_dir.join("chapters_tmp").exists());
        assert!(!book_dir.join("raw_geometry.rkyv").exists());
        assert!(!book_dir.join("assets").exists());
        assert_eq!(compiled.chapters.len(), 1);

        // Verify fast zstd reader round-trip
        let roundtrip_doc = read_chapter_doc_zst(&book_dir, 0)?;
        assert_eq!(roundtrip_doc.chapter_index, 0);

        // FTS5 index updated
        let hits = db.search_fts(Some("book-1"), "quantum", 5)?;
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains('\x01'));

        // Reading anchor remapped from placeholder block 99 -> valid compiled block
        let remapped = get_reading_anchor(&db, "book-1")?.unwrap();
        assert_ne!(remapped.block_id, 99);

        fs::remove_dir_all(&base)?;
        Ok(())
    }

    #[test]
    fn test_book_storage_budget() -> Result<()> {
        let base = std::env::temp_dir().join(format!("vellum_budget_{}", std::process::id()));
        if base.exists() {
            fs::remove_dir_all(&base)?;
        }
        let book_dir = base.join("books").join("budget-book");
        let db_path = base.join("vellum_library.db");
        let db = VellumDb::open(&db_path)?;

        upsert_imported_book(
            &db,
            &ImportBookInput {
                book_id: "budget-book".into(),
                content_sha256: "sha_budget".into(),
                title: "Storage Budget Audit".into(),
                author: Some("Vellum Benchmark".into()),
                language: "en".into(),
                total_source_pages: 40,
                total_chapters: 4,
                total_words: 8000,
                cover_rel_path: None,
                source_pdf_archived: false,
                reflow_config_json: "{}".into(),
            },
        )?;

        let mut pages = Vec::new();
        let mut raw_text_bytes = 0usize;
        for p in 0..40u32 {
            let mut spans = Vec::new();
            if p % 10 == 0 {
                let title = format!("Chapter {}", (p / 10) + 1);
                raw_text_bytes += title.len();
                let mut h = raw_span(&title, 0.12, 0.12, 0.70, 0.16);
                h.font_size_pt = 20.0;
                h.is_bold = true;
                spans.push(h);
            }
            for row in 0..24usize {
                let y0 = 0.20 + (row as f32 * 0.028);
                let sentence = format!(
                    "Paragraph {row} on page {p}: offline reflow architecture eliminates redundant bitmap bloat across long literary novels while preserving exact typographical anchors."
                );
                raw_text_bytes += sentence.len();
                spans.push(raw_span(&sentence, 0.12, y0, 0.88, y0 + 0.018));
            }
            pages.push(RawPage {
                page_index: p,
                width_pt: 612.0,
                height_pt: 792.0,
                spans,
                horizontal_rules: Vec::new(),
                images: vec![crate::model::RawImageObj {
                    rect: NormRect::new_clamped(0.15, 0.72, 0.85, 0.88),
                    pixel_width: 400,
                    pixel_height: 200,
                }],
                paths: Vec::new(),
                max_image_coverage: 0.11,
                origin: PageOrigin::DigitalPdf,
            });
        }

        let geom = CachedBookGeometry {
            schema_version: 1,
            total_source_pages: 40,
            title: "Storage Budget Audit".into(),
            author: Some("Vellum Benchmark".into()),
            language: "en".into(),
            outline: Vec::new(),
            pages,
        };

        compile_geometry_to_bundle(
            Some(&db),
            "budget-book",
            &book_dir,
            None,
            &geom,
            &ReflowConfig::default(),
            false,
        )?;

        fn dir_bytes(dir: &Path) -> Result<u64> {
            let mut total = 0u64;
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let p = entry.path();
                if p.file_name().is_some_and(|n| n == "source.pdf") {
                    continue;
                }
                if p.is_dir() {
                    total += dir_bytes(&p)?;
                } else {
                    total += fs::metadata(&p)?.len();
                }
            }
            Ok(total)
        }

        let disk_bytes = dir_bytes(&book_dir)?;
        assert!(!book_dir.join("raw_geometry.rkyv").exists());
        assert!(!book_dir.join("assets").exists());
        assert!(
            (disk_bytes as f64) < (raw_text_bytes as f64) * 0.50,
            "expected compiled book bytes ({disk_bytes}) < 0.50 * raw text ({raw_text_bytes})"
        );

        fs::remove_dir_all(&base)?;
        Ok(())
    }
}
