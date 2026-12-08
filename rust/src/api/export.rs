use crate::api::library::get_library_db;
use crate::export::epub::{export_book_to_epub, EpubImagePolicy};
use crate::export::markdown::{
    export_book_highlights_markdown, MarkdownExportOptions, MarkdownStyle,
};
use crate::model::BookManifest;
use crate::storage::catalog::{get_book_summary, list_all_active_annotations_raw};
use anyhow::{Context, Result};
use flutter_rust_bridge::frb;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ExportResult {
    pub output_path: String,
    pub size_bytes: u64,
}

#[frb]
pub fn export_epub_file(
    books_root_dir: String,
    book_id: String,
    output_epub_path: String,
    universal_image_compat: bool,
) -> Result<ExportResult> {
    let book_dir = Path::new(&books_root_dir).join(&book_id);
    let out_path = Path::new(&output_epub_path);
    let policy = if universal_image_compat {
        EpubImagePolicy::UniversalCompatible
    } else {
        EpubImagePolicy::ModernWebp
    };
    export_book_to_epub(&book_dir, out_path, policy)?;
    let size_bytes = fs::metadata(out_path)?.len();
    Ok(ExportResult {
        output_path: output_epub_path,
        size_bytes,
    })
}

#[frb]
pub fn export_highlights_markdown_file(
    books_root_dir: String,
    book_id: String,
    output_md_path: String,
    obsidian_callouts: bool,
    include_frontmatter: bool,
    include_bookmarks: bool,
    include_pdf_page_numbers: bool,
) -> Result<ExportResult> {
    let db = get_library_db()?;
    let book = get_book_summary(db, &book_id)?
        .with_context(|| format!("Book not found in catalog: {book_id}"))?;
    let annotations = list_all_active_annotations_raw(db, &book_id)?;

    let manifest_path = Path::new(&books_root_dir).join(&book_id).join("manifest.json");
    let chapter_titles: HashMap<u32, String> = if manifest_path.exists() {
        let raw = fs::read_to_string(&manifest_path)?;
        serde_json::from_str::<BookManifest>(&raw)
            .map(|m| {
                m.chapters
                    .into_iter()
                    .map(|c| (c.chapter_index, c.title))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let md = export_book_highlights_markdown(
        &book,
        &annotations,
        &chapter_titles,
        &MarkdownExportOptions {
            style: if obsidian_callouts {
                MarkdownStyle::ObsidianCallouts
            } else {
                MarkdownStyle::Standard
            },
            include_frontmatter,
            include_bookmarks,
            include_pdf_page_numbers,
            color_filter: None,
        },
    );

    let out_path = Path::new(&output_md_path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out_path, md.as_bytes())?;
    let size_bytes = fs::metadata(out_path)?.len();
    Ok(ExportResult {
        output_path: output_md_path,
        size_bytes,
    })
}
