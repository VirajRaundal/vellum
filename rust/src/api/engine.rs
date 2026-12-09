use crate::api::library::try_get_library_db;
use crate::backend::pdfium::get_pdfium;
use crate::backend::pdfium_extract::{extract_raw_page_from_document, ImageBlankCache};
use crate::frb_generated::StreamSink;
use crate::model::{OutlineEntry, ReflowConfig};
use crate::pipeline::compiler::{
    compile_geometry_to_bundle, get_dehyphen_dict, load_dehyphen_fst_from_file,
};
use crate::pipeline::ocr_ingest::{synthesize_raw_page_from_ocr, OcrPageInput};
use crate::pipeline::triage::{classify_page, PageTriage};
use crate::storage::catalog::{
    find_live_book_by_sha256, record_reflow_recompile, upsert_imported_book, ImportBookInput,
};
use crate::storage::geometry::CachedBookGeometry;
use anyhow::{Context, Result};
use flutter_rust_bridge::frb;
use image::codecs::jpeg::JpegEncoder;
use pdfium_render::prelude::*;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ImportProgress {
    pub stage: String,
    pub current_page: u32,
    pub total_pages: u32,
    pub book_id: String,
    pub pending_ocr_pages: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct XRayFrame {
    pub width: u32,
    pub height: u32,
    pub rgba_bytes: Vec<u8>,
}

#[frb]
pub fn init_dehyphen_dictionary(fst_zst_path: String) -> Result<()> {
    load_dehyphen_fst_from_file(Path::new(&fst_zst_path))
}

#[frb]
pub fn import_pdf_book(
    pdf_path: String,
    books_root_dir: String,
    sink: StreamSink<ImportProgress>,
) -> Result<String> {
    let src_path = Path::new(&pdf_path);
    let content_sha256 = sha256_streaming_64kb(src_path)?;

    if let Some(db) = try_get_library_db() {
        if let Some(existing_id) = find_live_book_by_sha256(db, &content_sha256)? {
            let _ = sink.add(ImportProgress {
                stage: "dedup_existing".to_string(),
                current_page: 0,
                total_pages: 0,
                book_id: existing_id.clone(),
                pending_ocr_pages: Vec::new(),
            });
            return Ok(existing_id);
        }
    }

    let book_id = uuid::Uuid::now_v7().to_string();
    let book_dir = Path::new(&books_root_dir).join(&book_id);
    fs::create_dir_all(&book_dir)?;

    let sandbox_pdf = book_dir.join("source.pdf");
    fs::copy(src_path, &sandbox_pdf)
        .with_context(|| format!("Failed copying PDF into {}", sandbox_pdf.display()))?;
    let sandbox_pdf_str = sandbox_pdf
        .to_str()
        .context("Sandbox PDF path contains invalid UTF-8")?;

    let pdfium = get_pdfium()?;
    let document = pdfium
        .load_pdf_from_file(sandbox_pdf_str, None)
        .with_context(|| format!("PDFium failed opening {}", sandbox_pdf.display()))?;

    let total_pages = document.pages().len() as u32;
    let fallback_title = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .to_string();
    let title = document
        .metadata()
        .get(PdfDocumentMetadataTagType::Title)
        .map(|t| t.value().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_title);
    let author = document
        .metadata()
        .get(PdfDocumentMetadataTagType::Author)
        .map(|t| t.value().trim().to_string())
        .filter(|s| !s.is_empty());

    let mut outline = Vec::new();
    for bm in document.bookmarks().iter() {
        let bm_title = bm.title().unwrap_or_default().trim().to_string();
        if bm_title.is_empty() {
            continue;
        }
        if let Some(dest) = bm.destination() {
            if let Ok(page_idx) = dest.page_index() {
                outline.push(OutlineEntry {
                    title: bm_title,
                    level: 1,
                    page_index: page_idx as u32,
                    dest_y_norm: None,
                });
            }
        }
    }

    let has_cover = render_cover_jpg_from_doc(&document, &book_dir.join("cover.jpg")).is_ok();

    let _ = sink.add(ImportProgress {
        stage: "extracting".to_string(),
        current_page: 0,
        total_pages,
        book_id: book_id.clone(),
        pending_ocr_pages: Vec::new(),
    });

    let dict = get_dehyphen_dict();
    let mut pages = Vec::with_capacity(total_pages as usize);
    let mut pending_ocr_pages = Vec::new();
    let mut blank_cache = ImageBlankCache::new();

    for p in 0..total_pages {
        let raw_page = extract_raw_page_from_document(&document, p, Some(&mut blank_cache))?;
        let only_invisible =
            !raw_page.spans.is_empty() && raw_page.spans.iter().all(|s| s.is_invisible);
        let triage = classify_page(
            &raw_page.spans,
            raw_page.max_image_coverage,
            only_invisible,
            dict,
        );
        if matches!(
            triage,
            PageTriage::ScannedImageOnly
                | PageTriage::CorruptedEncoding
                | PageTriage::LowQualityEmbeddedOcr
        ) {
            pending_ocr_pages.push(p);
        }
        pages.push(raw_page);

        if p % 5 == 0 || p + 1 == total_pages {
            let _ = sink.add(ImportProgress {
                stage: "extracting".to_string(),
                current_page: p + 1,
                total_pages,
                book_id: book_id.clone(),
                pending_ocr_pages: Vec::new(),
            });
        }
    }
    drop(document);

    let geom = CachedBookGeometry {
        schema_version: 1,
        total_source_pages: total_pages,
        title: title.clone(),
        author: author.clone(),
        language: "en".to_string(),
        outline,
        pages,
    };

    let _ = sink.add(ImportProgress {
        stage: "compiling".to_string(),
        current_page: total_pages,
        total_pages,
        book_id: book_id.clone(),
        pending_ocr_pages: Vec::new(),
    });

    let config = ReflowConfig::default();
    let db = try_get_library_db();
    let compiled = compile_geometry_to_bundle(
        None,
        &book_id,
        &book_dir,
        Some(&sandbox_pdf),
        &geom,
        &config,
        false,
    )?;

    if let Some(vellum_db) = db {
        upsert_imported_book(
            vellum_db,
            &ImportBookInput {
                book_id: book_id.clone(),
                content_sha256,
                title,
                author,
                language: "en".to_string(),
                total_source_pages: total_pages,
                total_chapters: compiled.chapters.len() as u32,
                total_words: compiled.manifest.total_words,
                cover_rel_path: has_cover.then(|| "cover.jpg".to_string()),
                source_pdf_archived: true,
                reflow_config_json: serde_json::to_string(&config)?,
            },
        )?;
        vellum_db.replace_book_fts_index(&book_id, &compiled.chapters)?;
        vellum_db.checkpoint_wal()?;
    }

    let _ = sink.add(ImportProgress {
        stage: "complete".to_string(),
        current_page: total_pages,
        total_pages,
        book_id: book_id.clone(),
        pending_ocr_pages,
    });

    Ok(book_id)
}

#[frb]
pub fn recompile_book_reflow(
    book_id: String,
    books_root_dir: String,
    reflow_config_json: String,
) -> Result<u32> {
    let book_dir = Path::new(&books_root_dir).join(&book_id);
    let source_pdf = book_dir.join("source.pdf");
    anyhow::ensure!(
        source_pdf.exists(),
        "Cannot recompile reflow: missing {}",
        source_pdf.display()
    );
    let mut geom = extract_cached_geometry_from_pdf(&source_pdf, "Untitled")?;
    apply_saved_ocr_overlay(&book_dir, &mut geom)?;

    let config: ReflowConfig =
        serde_json::from_str(&reflow_config_json).context("Invalid ReflowConfig JSON")?;
    let db = try_get_library_db();

    let compiled = compile_geometry_to_bundle(
        db,
        &book_id,
        &book_dir,
        Some(&source_pdf),
        &geom,
        &config,
        true,
    )?;

    if let Some(vellum_db) = db {
        let rev = record_reflow_recompile(
            vellum_db,
            &book_id,
            compiled.chapters.len() as u32,
            compiled.manifest.total_words,
            &reflow_config_json,
        )?;
        vellum_db.checkpoint_wal()?;
        Ok(rev)
    } else {
        Ok(1)
    }
}

#[frb]
pub fn render_pdf_region_jpeg(
    pdf_path: String,
    page_index: u32,
    crop_x0: f32,
    crop_y0: f32,
    crop_x1: f32,
    crop_y1: f32,
    target_width_px: u32,
    jpeg_quality: u8,
    out_jpeg_path: String,
) -> Result<()> {
    let pdfium = get_pdfium()?;
    let doc = pdfium.load_pdf_from_file(&pdf_path, None)?;
    let page = doc.pages().get(page_index as PdfPageIndex)?;
    let x0 = crop_x0.clamp(0.0, 1.0);
    let y0 = crop_y0.clamp(0.0, 1.0);
    let x1 = crop_x1.clamp(x0 + 0.005, 1.0);
    let y1 = crop_y1.clamp(y0 + 0.005, 1.0);

    let full_w = ((target_width_px.max(64) as f32) / (x1 - x0)).clamp(64.0, 3200.0) as i32;
    let cfg = PdfRenderConfig::new().set_target_width(full_w);
    let rgb = page.render_with_config(&cfg)?.as_image()?.to_rgb8();
    let (img_w, img_h) = rgb.dimensions();

    let px0 = (x0 * img_w as f32).floor().max(0.0) as u32;
    let py0 = (y0 * img_h as f32).floor().max(0.0) as u32;
    let px1 = (x1 * img_w as f32).ceil().min(img_w as f32) as u32;
    let py1 = (y1 * img_h as f32).ceil().min(img_h as f32) as u32;
    let cw = px1.saturating_sub(px0).max(1);
    let ch = py1.saturating_sub(py0).max(1);
    let cropped = image::imageops::crop_imm(&rgb, px0, py0, cw, ch).to_image();

    let out_path = Path::new(&out_jpeg_path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = out_path.with_extension("jpg.tmp");
    {
        let mut writer = BufWriter::new(File::create(&tmp_path)?);
        let encoder = JpegEncoder::new_with_quality(&mut writer, jpeg_quality.clamp(30, 95));
        cropped.write_with_encoder(encoder)?;
        writer.flush()?;
    }
    fs::rename(&tmp_path, out_path)?;
    Ok(())
}

#[frb]
pub fn render_xray_frame(
    pdf_path: String,
    page_index: u32,
    target_width_px: u32,
) -> Result<XRayFrame> {
    let pdfium = get_pdfium()?;
    let doc = pdfium.load_pdf_from_file(&pdf_path, None)?;
    let page = doc.pages().get(page_index as PdfPageIndex)?;
    let cfg = PdfRenderConfig::new().set_target_width(target_width_px.max(64) as i32);
    let rgba = page.render_with_config(&cfg)?.as_image()?.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(XRayFrame {
        width,
        height,
        rgba_bytes: rgba.into_raw(),
    })
}

#[frb]
pub fn render_ocr_scratch_jpeg(
    pdf_path: String,
    page_index: u32,
    out_jpeg_path: String,
) -> Result<()> {
    let pdfium = get_pdfium()?;
    let doc = pdfium.load_pdf_from_file(&pdf_path, None)?;
    let page = doc.pages().get(page_index as PdfPageIndex)?;
    let target_w = (page.width().value * (240.0 / 72.0)).round().clamp(800.0, 2400.0) as i32;
    let cfg = PdfRenderConfig::new().set_target_width(target_w);
    let rgb = page.render_with_config(&cfg)?.as_image()?.to_rgb8();

    let out_path = Path::new(&out_jpeg_path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut writer = BufWriter::new(File::create(out_path)?);
    let encoder = JpegEncoder::new_with_quality(&mut writer, 90);
    rgb.write_with_encoder(encoder)?;
    Ok(())
}

#[frb]
pub fn commit_ocr_batch_and_recompile(
    book_id: String,
    books_root_dir: String,
    batch: Vec<OcrPageInput>,
    trigger_incremental_compile: bool,
) -> Result<u32> {
    let book_dir = Path::new(&books_root_dir).join(&book_id);
    let source_pdf = book_dir.join("source.pdf");
    anyhow::ensure!(
        source_pdf.exists(),
        "Cannot commit OCR batch: missing {}",
        source_pdf.display()
    );

    let mut overlay = load_saved_ocr_overlay(&book_dir).unwrap_or_default();
    for item in batch {
        let idx = item.page_index as usize;
        let synth = synthesize_raw_page_from_ocr(item);
        overlay.insert(idx as u32, synth);
    }
    save_ocr_overlay(&book_dir, &overlay)?;

    if !trigger_incremental_compile {
        return Ok(0);
    }

    let mut geom = extract_cached_geometry_from_pdf(&source_pdf, "Untitled")?;
    for (page_idx, synth) in overlay {
        let idx = page_idx as usize;
        if idx < geom.pages.len() {
            geom.pages[idx] = synth;
        }
    }

    let manifest_path = book_dir.join("manifest.json");
    let config = if manifest_path.exists() {
        serde_json::from_str::<crate::model::BookManifest>(&fs::read_to_string(&manifest_path)?)
            .map(|m| m.reflow_config)
            .unwrap_or_default()
    } else {
        ReflowConfig::default()
    };

    let db = try_get_library_db();
    let compiled = compile_geometry_to_bundle(
        db,
        &book_id,
        &book_dir,
        Some(&source_pdf),
        &geom,
        &config,
        true,
    )?;

    if let Some(vellum_db) = db {
        let rev = record_reflow_recompile(
            vellum_db,
            &book_id,
            compiled.chapters.len() as u32,
            compiled.manifest.total_words,
            &serde_json::to_string(&config)?,
        )?;
        vellum_db.checkpoint_wal()?;
        Ok(rev)
    } else {
        Ok(1)
    }
}

fn extract_cached_geometry_from_pdf(
    pdf_path: &Path,
    title_fallback: &str,
) -> Result<CachedBookGeometry> {
    let pdf_str = pdf_path
        .to_str()
        .context("Invalid UTF-8 in PDF path")?;
    let pdfium = get_pdfium()?;
    let document = pdfium
        .load_pdf_from_file(pdf_str, None)
        .with_context(|| format!("PDFium failed opening {}", pdf_path.display()))?;
    let total_pages = document.pages().len() as u32;
    let title = document
        .metadata()
        .get(PdfDocumentMetadataTagType::Title)
        .map(|t| t.value().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| title_fallback.to_string());
    let author = document
        .metadata()
        .get(PdfDocumentMetadataTagType::Author)
        .map(|t| t.value().trim().to_string())
        .filter(|s| !s.is_empty());

    let mut outline = Vec::new();
    for bm in document.bookmarks().iter() {
        let bm_title = bm.title().unwrap_or_default().trim().to_string();
        if bm_title.is_empty() {
            continue;
        }
        if let Some(dest) = bm.destination() {
            if let Ok(page_idx) = dest.page_index() {
                outline.push(OutlineEntry {
                    title: bm_title,
                    level: 1,
                    page_index: page_idx as u32,
                    dest_y_norm: None,
                });
            }
        }
    }

    let mut pages = Vec::with_capacity(total_pages as usize);
    let mut blank_cache = ImageBlankCache::new();
    for p in 0..total_pages {
        pages.push(extract_raw_page_from_document(
            &document,
            p,
            Some(&mut blank_cache),
        )?);
    }

    Ok(CachedBookGeometry {
        schema_version: 1,
        total_source_pages: total_pages,
        title,
        author,
        language: "en".to_string(),
        outline,
        pages,
    })
}

fn load_saved_ocr_overlay(
    book_dir: &Path,
) -> Option<std::collections::HashMap<u32, crate::model::RawPage>> {
    let path = book_dir.join("ocr_overlay.json.zst");
    let compressed = fs::read(path).ok()?;
    let raw = zstd::decode_all(compressed.as_slice()).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn save_ocr_overlay(
    book_dir: &Path,
    overlay: &std::collections::HashMap<u32, crate::model::RawPage>,
) -> Result<()> {
    if overlay.is_empty() {
        return Ok(());
    }
    let json = serde_json::to_vec(overlay)?;
    let compressed = zstd::encode_all(json.as_slice(), 6)?;
    let path = book_dir.join("ocr_overlay.json.zst");
    let tmp = book_dir.join("ocr_overlay.json.zst.tmp");
    fs::write(&tmp, &compressed)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn apply_saved_ocr_overlay(book_dir: &Path, geom: &mut CachedBookGeometry) -> Result<()> {
    if let Some(overlay) = load_saved_ocr_overlay(book_dir) {
        for (page_idx, synth) in overlay {
            let idx = page_idx as usize;
            if idx < geom.pages.len() {
                geom.pages[idx] = synth;
            }
        }
    }
    Ok(())
}

fn sha256_streaming_64kb(path: &Path) -> Result<String> {
    let mut reader = BufReader::with_capacity(64 * 1024, File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

fn render_cover_jpg_from_doc(doc: &PdfDocument, out_path: &Path) -> Result<()> {
    let page0 = doc.pages().get(0)?;
    let cfg = PdfRenderConfig::new().set_target_width(300);
    let rgb = page0.render_with_config(&cfg)?.as_image()?.to_rgb8();
    let mut writer = BufWriter::new(File::create(out_path)?);
    let encoder = JpegEncoder::new_with_quality(&mut writer, 75);
    rgb.write_with_encoder(encoder)?;
    writer.flush()?;
    Ok(())
}
