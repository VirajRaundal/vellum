use crate::pipeline::compiler::read_chapter_json_zst;
use crate::storage::catalog::{
    self, BookCatalogItem, StoredHighlight, StoredReadingAnchor,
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
pub fn merge_crdt_oplog(entries: Vec<OplogEntry>) -> Result<u32> {
    let applied = get_library_db()?.apply_remote_oplog(&entries)?;
    Ok(applied as u32)
}
