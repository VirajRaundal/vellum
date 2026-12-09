use crate::api::library::try_get_library_db;
use crate::backend::lopdf_extract::LopdfBackend;
use crate::backend::PdfBackend;
use crate::frb_generated::StreamSink;
use crate::model::ReflowConfig;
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
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ImportProgress {
    pub stage: String,
    pub current_page: u32,
    pub total_pages: u32,
    pub book_id: String,
    pub pending_ocr_pages: Vec<u32>,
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

    let backend = LopdfBackend::open(&sandbox_pdf)?;
    let total_pages = backend.page_count()?;
    let fallback_title = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .to_string();
    let (title, author) = backend.extract_title_and_author(&fallback_title);
    let outline = backend.extract_outline().unwrap_or_default();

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

    for p in 0..total_pages {
        let raw_page = backend.extract_page_geometry(p)?;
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
    drop(backend);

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
                cover_rel_path: Some("cover.jpg".to_string()),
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
    let backend = LopdfBackend::open(pdf_path)?;
    let total_pages = backend.page_count()?;
    let (title, author) = backend.extract_title_and_author(title_fallback);
    let outline = backend.extract_outline().unwrap_or_default();

    let mut pages = Vec::with_capacity(total_pages as usize);
    for p in 0..total_pages {
        pages.push(backend.extract_page_geometry(p)?);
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
