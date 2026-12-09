use crate::pipeline::compiler::read_chapter_json_zst;
use crate::storage::catalog::{
    self, BookCatalogItem, LibraryAnnotationItem, ShelfSummary, StoredHighlight,
    StoredReadingAnchor,
};
use crate::storage::db::{FtsSearchHit, OplogEntry, UpsertAnnotationInput, VellumDb};
use anyhow::{Context, Result};
use flutter_rust_bridge::frb;
use std::path::Path;
use std::sync::OnceLock;

static LIBRARY_DB: OnceLock<VellumDb> = OnceLock::new();

pub(crate) fn get_library_db() -> Result<&'static VellumDb> {
    LIBRARY_DB
        .get()
        .context("Library DB not initialized; call init_library_db first")
}

pub(crate) fn try_get_library_db() -> Option<&'static VellumDb> {
    LIBRARY_DB.get()
}

#[frb]
pub fn init_library_db(db_path: String) -> Result<()> {
    if LIBRARY_DB.get().is_some() {
        return Ok(());
    }
    let db = VellumDb::open(Path::new(&db_path))?;
    let _ = LIBRARY_DB.set(db);
    Ok(())
}

#[frb]
pub fn list_library_books() -> Result<Vec<BookCatalogItem>> {
    catalog::list_library_books(get_library_db()?)
}

#[frb]
pub fn get_reading_anchor(book_id: String) -> Result<Option<StoredReadingAnchor>> {
    catalog::get_reading_anchor(get_library_db()?, &book_id)
}

#[frb]
pub fn save_reading_position(
    book_id: String,
    chapter_index: u32,
    block_id: u32,
    utf16_offset: u32,
    progress_ratio: f64,
    source_anchor_json: Option<String>,
) -> Result<String> {
    get_library_db()?.save_reading_anchor(
        &book_id,
        chapter_index,
        block_id,
        utf16_offset,
        progress_ratio,
        source_anchor_json.as_deref(),
    )
}

#[frb]
pub fn list_chapter_annotations(
    book_id: String,
    chapter_index: u32,
) -> Result<Vec<StoredHighlight>> {
    catalog::list_chapter_annotations(get_library_db()?, &book_id, chapter_index)
}

#[frb]
pub fn upsert_annotation(input: UpsertAnnotationInput) -> Result<String> {
    get_library_db()?.upsert_annotation(&input)
}

#[frb]
pub fn delete_annotation_tombstone(annotation_id: String) -> Result<bool> {
    get_library_db()?.soft_delete_annotation(&annotation_id)
}

#[frb]
pub fn delete_book_tombstone(book_id: String) -> Result<bool> {
    catalog::soft_delete_book(get_library_db()?, &book_id)
}

#[frb]
pub fn update_book_metadata(
    book_id: String,
    books_root_dir: String,
    title: String,
    author: Option<String>,
) -> Result<bool> {
    let clean_title = title.trim().to_string();
    anyhow::ensure!(!clean_title.is_empty(), "Book title cannot be empty");
    let clean_author = author
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());

    let updated = catalog::update_book_metadata(
        get_library_db()?,
        &book_id,
        &clean_title,
        clean_author.as_deref(),
    )?;

    if updated {
        let manifest_path = Path::new(&books_root_dir).join(&book_id).join("manifest.json");
        if manifest_path.exists() {
            if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
                if let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(obj) = json.as_object_mut() {
                        obj.insert("title".to_string(), serde_json::Value::String(clean_title));
                        obj.insert(
                            "author".to_string(),
                            match clean_author {
                                Some(a) => serde_json::Value::String(a),
                                None => serde_json::Value::Null,
                            },
                        );
                        if let Ok(encoded) = serde_json::to_vec(&json) {
                            let tmp_path = manifest_path.with_extension("json.tmp");
                            if std::fs::write(&tmp_path, encoded).is_ok() {
                                let _ = std::fs::rename(&tmp_path, &manifest_path);
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(updated)
}

#[frb]
pub fn search_library_fts(
    book_id: Option<String>,
    raw_query: String,
    limit: u32,
) -> Result<Vec<FtsSearchHit>> {
    get_library_db()?.search_fts(book_id.as_deref(), &raw_query, limit as usize)
}

#[frb]
pub fn read_chapter_json(book_dir: String, chapter_index: u32) -> Result<String> {
    read_chapter_json_zst(Path::new(&book_dir), chapter_index)
}

#[frb]
pub fn list_all_annotations(
    book_id: Option<String>,
    color_token: Option<String>,
    notes_only: bool,
) -> Result<Vec<LibraryAnnotationItem>> {
    catalog::list_all_annotations(
        get_library_db()?,
        book_id.as_deref(),
        color_token.as_deref(),
        notes_only,
    )
}

#[frb]
pub fn list_library_shelves() -> Result<Vec<ShelfSummary>> {
    catalog::list_library_shelves(get_library_db()?)
}

#[frb]
pub fn create_shelf(name: String, color_hex: Option<String>) -> Result<ShelfSummary> {
    catalog::create_shelf(get_library_db()?, &name, color_hex.as_deref())
}

#[frb]
pub fn rename_shelf(old_name: String, new_name: String) -> Result<bool> {
    catalog::rename_shelf(get_library_db()?, &old_name, &new_name)
}

#[frb]
pub fn delete_shelf(name: String) -> Result<bool> {
    catalog::delete_shelf(get_library_db()?, &name)
}

#[frb]
pub fn set_book_shelves(book_id: String, shelf_names: Vec<String>) -> Result<Vec<String>> {
    catalog::set_book_shelves(get_library_db()?, &book_id, &shelf_names)
}

#[frb]
pub fn merge_crdt_oplog(entries: Vec<OplogEntry>) -> Result<u32> {
    let applied = get_library_db()?.apply_remote_oplog(&entries)?;
    Ok(applied as u32)
}
