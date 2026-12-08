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
use crate::storage::geometry::{load_raw_geometry, save_raw_geometry, CachedBookGeometry};
use anyhow::{Context, Result};
use flutter_rust_bridge::frb;
use image::codecs::jpeg::JpegEncoder;
use image::ImageFormat;
use pdfium_render::prelude::*;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read};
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

    let has_cover = render_cover_webp_from_doc(&document, &book_dir.join("cover.webp")).is_ok();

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
    save_raw_geometry(&book_dir, &geom)?;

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
                cover_rel_path: has_cover.then(|| "cover.webp".to_string()),
                source_pdf_archived: true,
                reflow_config_json: serde_json::to_string(&config)?,
            },
        )?;
        vellum_db.replace_book_fts_index(&book_id, &compiled.chapters)?;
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
    let geom = load_raw_geometry(&book_dir)?;
    let config: ReflowConfig =
        serde_json::from_str(&reflow_config_json).context("Invalid ReflowConfig JSON")?;
    let source_pdf = book_dir.join("source.pdf");
    let source_opt = source_pdf.exists().then_some(source_pdf.as_path());
    let db = try_get_library_db();

    let compiled = compile_geometry_to_bundle(
        db,
        &book_id,
        &book_dir,
        source_opt,
        &geom,
        &config,
        true,
    )?;

    if let Some(vellum_db) = db {
        record_reflow_recompile(
            vellum_db,
            &book_id,
            compiled.chapters.len() as u32,
            compiled.manifest.total_words,
            &reflow_config_json,
        )
    } else {
        Ok(1)
    }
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
    let mut geom = load_raw_geometry(&book_dir)?;

    for item in batch {
        let idx = item.page_index as usize;
        let synth = synthesize_raw_page_from_ocr(item);
        if idx < geom.pages.len() {
            geom.pages[idx] = synth;
        }
    }
    save_raw_geometry(&book_dir, &geom)?;

    if !trigger_incremental_compile {
        return Ok(0);
    }

    let manifest_path = book_dir.join("manifest.json");
    let config = if manifest_path.exists() {
        serde_json::from_str::<crate::model::BookManifest>(&fs::read_to_string(&manifest_path)?)
            .map(|m| m.reflow_config)
            .unwrap_or_default()
    } else {
        ReflowConfig::default()
    };

    let source_pdf = book_dir.join("source.pdf");
    let source_opt = source_pdf.exists().then_some(source_pdf.as_path());
    let db = try_get_library_db();
    let compiled = compile_geometry_to_bundle(
        db,
        &book_id,
        &book_dir,
        source_opt,
        &geom,
        &config,
        true,
    )?;

    if let Some(vellum_db) = db {
        record_reflow_recompile(
            vellum_db,
            &book_id,
            compiled.chapters.len() as u32,
            compiled.manifest.total_words,
            &serde_json::to_string(&config)?,
        )
    } else {
        Ok(1)
    }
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

fn render_cover_webp_from_doc(doc: &PdfDocument, out_path: &Path) -> Result<()> {
    let page0 = doc.pages().get(0)?;
    let cfg = PdfRenderConfig::new().set_target_width(600);
    let img = page0.render_with_config(&cfg)?.as_image()?;
    img.save_with_format(out_path, ImageFormat::WebP)?;
    Ok(())
}
