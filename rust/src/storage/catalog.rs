use crate::storage::db::{now_unix_ms, AnnotationKind, VellumDb};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookCatalogItem {
    pub book_id: String,
    pub content_sha256: String,
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    pub total_source_pages: u32,
    pub total_chapters: u32,
    pub total_words: u32,
    pub cover_rel_path: Option<String>,
    pub source_pdf_archived: bool,
    pub reflow_revision: u32,
    pub imported_at_ms: i64,
    pub last_opened_at_ms: Option<i64>,
    pub current_chapter_index: Option<u32>,
    pub current_block_id: Option<u32>,
    pub current_utf16_offset: Option<u32>,
    pub progress_ratio: f64,
    pub furthest_ratio: f64,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredReadingAnchor {
    pub book_id: String,
    pub chapter_index: u32,
    pub block_id: u32,
    pub utf16_offset: u32,
    pub progress_ratio: f64,
    pub furthest_ratio: f64,
    pub source_anchor_json: Option<String>,
    pub updated_at_hlc: String,
    pub updated_by_device: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredHighlight {
    pub annotation_id: String,
    pub book_id: String,
    pub kind: AnnotationKind,
    pub chapter_index: u32,
    pub start_block_id: u32,
    pub start_utf16: u32,
    pub end_block_id: u32,
    pub end_utf16: u32,
    pub quoted_text: String,
    pub note_markdown: Option<String>,
    pub color_token: String,
    pub source_anchors_json: String,
    pub created_at_ms: i64,
    pub updated_at_hlc: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShelfSummary {
    pub tag_id: String,
    pub name: String,
    pub color_hex: Option<String>,
    pub book_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryAnnotationItem {
    pub annotation_id: String,
    pub book_id: String,
    pub book_title: String,
    pub book_author: Option<String>,
    pub kind: AnnotationKind,
    pub chapter_index: u32,
    pub start_block_id: u32,
    pub start_utf16: u32,
    pub end_block_id: u32,
    pub end_utf16: u32,
    pub quoted_text: String,
    pub note_markdown: Option<String>,
    pub color_token: String,
    pub source_anchors_json: String,
    pub created_at_ms: i64,
    pub updated_at_hlc: String,
}

#[derive(Debug, Clone)]
pub struct ImportBookInput {
    pub book_id: String,
    pub content_sha256: String,
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    pub total_source_pages: u32,
    pub total_chapters: u32,
    pub total_words: u32,
    pub cover_rel_path: Option<String>,
    pub source_pdf_archived: bool,
    pub reflow_config_json: String,
}

const BOOK_SELECT_SQL: &str = "
    SELECT b.book_id, b.content_sha256, b.title, b.author, b.language,
           b.total_source_pages, b.total_chapters, b.total_words,
           b.cover_rel_path, b.source_pdf_archived, b.reflow_revision,
           b.imported_at_ms, b.last_opened_at_ms,
           ra.chapter_index, ra.block_id, ra.utf16_offset,
           COALESCE(ra.progress_ratio, 0.0), COALESCE(ra.furthest_ratio, 0.0),
           group_concat(
               CASE WHEN bt.deleted_at_hlc IS NULL AND t.deleted_at_hlc IS NULL THEN t.name END,
               char(31)
           )
    FROM books b
    LEFT JOIN reading_anchors ra ON ra.book_id = b.book_id
    LEFT JOIN book_tags bt ON bt.book_id = b.book_id AND bt.deleted_at_hlc IS NULL
    LEFT JOIN tags t ON t.tag_id = bt.tag_id AND t.deleted_at_hlc IS NULL
";

pub fn find_live_book_by_sha256(db: &VellumDb, content_sha256: &str) -> Result<Option<String>> {
    db.with_reader(|conn| {
        conn.query_row(
            "SELECT book_id FROM books WHERE content_sha256 = ?1 AND deleted_at_hlc IS NULL",
            params![content_sha256],
            |r| r.get(0),
        )
        .optional()
        .map_err(Into::into)
    })
}

pub fn upsert_imported_book(db: &VellumDb, input: &ImportBookInput) -> Result<String> {
    let now_ms = now_unix_ms() as i64;
    let stamp = db.next_stamp();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        // Never revive a soft-deleted row whose `books/{old_id}/` folder was wiped on deletion.
        if let Some(old_deleted_id) = tx
            .query_row(
                "SELECT book_id FROM books WHERE content_sha256 = ?1 AND deleted_at_hlc IS NOT NULL",
                params![input.content_sha256],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            tx.execute(
                "DELETE FROM blocks_fts
                 WHERE rowid IN (SELECT doc_id FROM block_fts_meta WHERE book_id = ?1)",
                params![old_deleted_id],
            )?;
            tx.execute(
                "DELETE FROM block_fts_meta WHERE book_id = ?1",
                params![old_deleted_id],
            )?;
            tx.execute(
                "DELETE FROM books WHERE book_id = ?1",
                params![old_deleted_id],
            )?;
        }

        tx.execute(
            "INSERT INTO books (
                 book_id, content_sha256, title, author, language,
                 total_source_pages, total_chapters, total_words,
                 cover_rel_path, source_pdf_archived, reflow_config_json,
                 reflow_revision, imported_at_ms, last_opened_at_ms,
                 updated_at_hlc, deleted_at_hlc
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 1, ?12, ?12, ?13, NULL)
             ON CONFLICT(content_sha256) DO UPDATE SET
                 title               = excluded.title,
                 author              = excluded.author,
                 language            = excluded.language,
                 total_source_pages  = excluded.total_source_pages,
                 total_chapters      = excluded.total_chapters,
                 total_words         = excluded.total_words,
                 cover_rel_path      = excluded.cover_rel_path,
                 source_pdf_archived = excluded.source_pdf_archived,
                 reflow_config_json  = excluded.reflow_config_json,
                 last_opened_at_ms   = excluded.last_opened_at_ms,
                 updated_at_hlc      = excluded.updated_at_hlc,
                 deleted_at_hlc      = NULL",
            params![
                input.book_id,
                input.content_sha256,
                input.title,
                input.author,
                input.language,
                input.total_source_pages,
                input.total_chapters,
                input.total_words,
                input.cover_rel_path,
                i32::from(input.source_pdf_archived),
                input.reflow_config_json,
                now_ms,
                stamp
            ],
        )?;

        let actual_book_id: String = tx.query_row(
            "SELECT book_id FROM books WHERE content_sha256 = ?1",
            params![input.content_sha256],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(actual_book_id)
    })
}

pub fn record_reflow_recompile(
    db: &VellumDb,
    book_id: &str,
    total_chapters: u32,
    total_words: u32,
    reflow_config_json: &str,
) -> Result<u32> {
    let stamp = db.next_stamp();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE books
             SET total_chapters = ?1,
                 total_words = ?2,
                 reflow_config_json = ?3,
                 reflow_revision = reflow_revision + 1,
                 updated_at_hlc = ?4
             WHERE book_id = ?5",
            params![total_chapters, total_words, reflow_config_json, stamp, book_id],
        )?;
        let rev: u32 = tx.query_row(
            "SELECT reflow_revision FROM books WHERE book_id = ?1",
            params![book_id],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(rev)
    })
}

pub fn record_repaired_book_stats(
    db: &VellumDb,
    book_id: &str,
    title: &str,
    author: Option<&str>,
    total_chapters: u32,
    total_words: u32,
) -> Result<()> {
    let stamp = db.next_stamp();
    db.with_writer(|conn| {
        conn.execute(
            "UPDATE books
             SET title = ?1,
                 author = COALESCE(?2, author),
                 total_chapters = ?3,
                 total_words = ?4,
                 updated_at_hlc = ?5
             WHERE book_id = ?6 AND deleted_at_hlc IS NULL",
            params![title, author, total_chapters, total_words, stamp, book_id],
        )?;
        Ok(())
    })
}

pub fn update_book_metadata(
    db: &VellumDb,
    book_id: &str,
    title: &str,
    author: Option<&str>,
) -> Result<bool> {
    let clean_title = title.trim();
    anyhow::ensure!(!clean_title.is_empty(), "Book title cannot be empty");
    let clean_author = author.map(str::trim).filter(|s| !s.is_empty());
    let stamp = db.next_stamp();

    let updated = db.with_writer(|conn| {
        let rows = conn.execute(
            "UPDATE books
             SET title = ?1,
                 author = ?2,
                 updated_at_hlc = ?3
             WHERE book_id = ?4 AND deleted_at_hlc IS NULL",
            params![clean_title, clean_author, stamp, book_id],
        )?;
        Ok(rows > 0)
    })?;
    if updated {
        db.checkpoint_wal()?;
    }
    Ok(updated)
}

pub fn list_library_books(db: &VellumDb) -> Result<Vec<BookCatalogItem>> {
    db.with_reader(|conn| {
        let sql = format!(
            "{BOOK_SELECT_SQL}
             WHERE b.deleted_at_hlc IS NULL
             GROUP BY b.book_id
             ORDER BY COALESCE(b.last_opened_at_ms, b.imported_at_ms) DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_book_catalog_row)?;
        let mut items = Vec::new();
        for r in rows {
            items.push(r?);
        }
        Ok(items)
    })
}

pub fn get_book_summary(db: &VellumDb, book_id: &str) -> Result<Option<BookCatalogItem>> {
    db.with_reader(|conn| {
        let sql = format!(
            "{BOOK_SELECT_SQL}
             WHERE b.book_id = ?1 AND b.deleted_at_hlc IS NULL
             GROUP BY b.book_id"
        );
        conn.query_row(&sql, params![book_id], map_book_catalog_row)
            .optional()
            .map_err(Into::into)
    })
}

pub fn get_reading_anchor(db: &VellumDb, book_id: &str) -> Result<Option<StoredReadingAnchor>> {
    db.with_reader(|conn| {
        conn.query_row(
            "SELECT book_id, chapter_index, block_id, utf16_offset,
                    progress_ratio, furthest_ratio, source_anchor_json,
                    updated_at_hlc, updated_by_device
             FROM reading_anchors WHERE book_id = ?1",
            params![book_id],
            |r| {
                Ok(StoredReadingAnchor {
                    book_id: r.get(0)?,
                    chapter_index: r.get(1)?,
                    block_id: r.get(2)?,
                    utf16_offset: r.get(3)?,
                    progress_ratio: r.get(4)?,
                    furthest_ratio: r.get(5)?,
                    source_anchor_json: r.get(6)?,
                    updated_at_hlc: r.get(7)?,
                    updated_by_device: r.get(8)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    })
}

pub fn list_chapter_annotations(
    db: &VellumDb,
    book_id: &str,
    chapter_index: u32,
) -> Result<Vec<StoredHighlight>> {
    db.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT annotation_id, book_id, kind, chapter_index,
                    start_block_id, start_utf16, end_block_id, end_utf16,
                    quoted_text, note_markdown, color_token, source_anchors_json,
                    created_at_ms, updated_at_hlc
             FROM annotations
             WHERE book_id = ?1 AND chapter_index = ?2 AND deleted_at_hlc IS NULL
             ORDER BY start_block_id ASC, start_utf16 ASC",
        )?;
        let rows = stmt.query_map(params![book_id, chapter_index], map_highlight_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub fn list_all_active_annotations_raw(
    db: &VellumDb,
    book_id: &str,
) -> Result<Vec<StoredHighlight>> {
    db.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT annotation_id, book_id, kind, chapter_index,
                    start_block_id, start_utf16, end_block_id, end_utf16,
                    quoted_text, note_markdown, color_token, source_anchors_json,
                    created_at_ms, updated_at_hlc
             FROM annotations
             WHERE book_id = ?1 AND deleted_at_hlc IS NULL
             ORDER BY chapter_index ASC, start_block_id ASC, start_utf16 ASC",
        )?;
        let rows = stmt.query_map(params![book_id], map_highlight_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub fn update_reading_anchor_location_only(
    db: &VellumDb,
    book_id: &str,
    chapter_index: u32,
    block_id: u32,
    utf16_offset: u32,
    progress_ratio: f64,
    source_anchor_json: Option<&str>,
) -> Result<()> {
    let clamped = progress_ratio.clamp(0.0, 1.0);
    let stamp = db.next_stamp();
    db.with_writer(|conn| {
        conn.execute(
            "UPDATE reading_anchors
             SET chapter_index = ?1,
                 block_id = ?2,
                 utf16_offset = ?3,
                 progress_ratio = ?4,
                 furthest_ratio = MAX(furthest_ratio, ?4),
                 source_anchor_json = COALESCE(?5, source_anchor_json),
                 updated_at_hlc = ?6,
                 updated_by_device = 'local'
             WHERE book_id = ?7",
            params![
                chapter_index,
                block_id,
                utf16_offset,
                clamped,
                source_anchor_json,
                stamp,
                book_id
            ],
        )?;
        Ok(())
    })
}

pub fn remap_annotation_coordinates(
    db: &VellumDb,
    annotation_id: &str,
    chapter_index: u32,
    start_block_id: u32,
    start_utf16: u32,
    end_block_id: u32,
    end_utf16: u32,
) -> Result<()> {
    let stamp = db.next_stamp();
    db.with_writer(|conn| {
        conn.execute(
            "UPDATE annotations
             SET chapter_index = ?1,
                 start_block_id = ?2,
                 start_utf16 = ?3,
                 end_block_id = ?4,
                 end_utf16 = ?5,
                 updated_at_hlc = ?6
             WHERE annotation_id = ?7 AND deleted_at_hlc IS NULL",
            params![
                chapter_index,
                start_block_id,
                start_utf16,
                end_block_id,
                end_utf16,
                stamp,
                annotation_id
            ],
        )?;
        Ok(())
    })
}

fn next_shelf_sort_order(tx: &rusqlite::Transaction<'_>) -> Result<i64> {
    let max_order: Option<i64> = tx
        .query_row(
            "SELECT MAX(sort_order) FROM tags WHERE deleted_at_hlc IS NULL",
            [],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(max_order.map_or(0, |m| m + 1))
}

struct ExistingTagRow {
    id: String,
    color: Option<String>,
    deleted_at: Option<String>,
    sort_order: Option<i64>,
}

fn ensure_tag_in_tx(
    tx: &rusqlite::Transaction<'_>,
    name: &str,
    color_hex: Option<&str>,
    hlc: &str,
) -> Result<(String, Option<String>)> {
    let existing: Option<ExistingTagRow> = tx
        .query_row(
            "SELECT tag_id, color_hex, deleted_at_hlc, sort_order
             FROM tags
             WHERE name = ?1 COLLATE NOCASE",
            params![name],
            |r| {
                Ok(ExistingTagRow {
                    id: r.get(0)?,
                    color: r.get(1)?,
                    deleted_at: r.get(2)?,
                    sort_order: r.get(3)?,
                })
            },
        )
        .optional()?;
    match existing {
        Some(row) => {
            let final_color = color_hex.map(str::to_string).or(row.color);
            let final_order = if row.deleted_at.is_some() || row.sort_order.is_none() {
                Some(next_shelf_sort_order(tx)?)
            } else {
                row.sort_order
            };
            tx.execute(
                "UPDATE tags
                 SET name = ?1,
                     color_hex = ?2,
                     sort_order = ?3,
                     deleted_at_hlc = NULL,
                     updated_at_hlc = ?4
                 WHERE tag_id = ?5",
                params![name, final_color, final_order, hlc, row.id],
            )?;
            Ok((row.id, final_color))
        }
        None => {
            let id = uuid::Uuid::now_v7().to_string();
            let sort_order = next_shelf_sort_order(tx)?;
            tx.execute(
                "INSERT INTO tags (tag_id, name, color_hex, sort_order, updated_at_hlc, deleted_at_hlc)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                params![id, name, color_hex, sort_order, hlc],
            )?;
            Ok((id, color_hex.map(str::to_string)))
        }
    }
}

pub fn assign_book_tag(
    db: &VellumDb,
    book_id: &str,
    tag_name: &str,
    color_hex: Option<&str>,
) -> Result<String> {
    let trimmed = tag_name.trim();
    let hlc = db.next_stamp();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let (tag_id, _) = ensure_tag_in_tx(&tx, trimmed, color_hex, &hlc)?;
        tx.execute(
            "INSERT INTO book_tags (book_id, tag_id, updated_at_hlc, deleted_at_hlc)
             VALUES (?1, ?2, ?3, NULL)
             ON CONFLICT(book_id, tag_id) DO UPDATE SET
                 updated_at_hlc = excluded.updated_at_hlc,
                 deleted_at_hlc = NULL",
            params![book_id, tag_id, hlc],
        )?;
        tx.commit()?;
        Ok(tag_id)
    })
}

pub fn list_book_tag_names(db: &VellumDb, book_id: &str) -> Result<Vec<String>> {
    db.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT t.name
             FROM book_tags bt
             JOIN tags t ON t.tag_id = bt.tag_id
             WHERE bt.book_id = ?1 AND bt.deleted_at_hlc IS NULL AND t.deleted_at_hlc IS NULL
             ORDER BY t.name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map(params![book_id], |r| r.get::<_, String>(0))?;
        let mut names = Vec::new();
        for r in rows {
            names.push(r?);
        }
        Ok(names)
    })
}

pub fn list_library_shelves(db: &VellumDb) -> Result<Vec<ShelfSummary>> {
    db.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT t.tag_id, t.name, t.color_hex, COUNT(DISTINCT b.book_id) AS book_count
             FROM tags t
             LEFT JOIN book_tags bt ON bt.tag_id = t.tag_id AND bt.deleted_at_hlc IS NULL
             LEFT JOIN books b ON b.book_id = bt.book_id AND b.deleted_at_hlc IS NULL
             WHERE t.deleted_at_hlc IS NULL
             GROUP BY t.tag_id
             ORDER BY COALESCE(t.sort_order, 2147483647) ASC, t.name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            let cnt: i64 = r.get(3)?;
            Ok(ShelfSummary {
                tag_id: r.get(0)?,
                name: r.get(1)?,
                color_hex: r.get(2)?,
                book_count: cnt.max(0) as u32,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub fn create_shelf(db: &VellumDb, name: &str, color_hex: Option<&str>) -> Result<ShelfSummary> {
    let trimmed = name.trim();
    anyhow::ensure!(!trimmed.is_empty(), "Shelf name cannot be empty");
    let clean_color = color_hex.map(str::trim).filter(|s| !s.is_empty());
    let hlc = db.next_stamp();

    let shelf = db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let (tag_id, resolved_color) = ensure_tag_in_tx(&tx, trimmed, clean_color, &hlc)?;
        let cnt: i64 = tx.query_row(
            "SELECT COUNT(DISTINCT b.book_id)
             FROM book_tags bt
             JOIN books b ON b.book_id = bt.book_id
             WHERE bt.tag_id = ?1 AND bt.deleted_at_hlc IS NULL AND b.deleted_at_hlc IS NULL",
            params![tag_id],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(ShelfSummary {
            tag_id,
            name: trimmed.to_string(),
            color_hex: resolved_color,
            book_count: cnt.max(0) as u32,
        })
    })?;
    db.checkpoint_wal()?;
    Ok(shelf)
}

pub fn reorder_shelves(db: &VellumDb, ordered_names: &[String]) -> Result<Vec<ShelfSummary>> {
    let hlc = db.next_stamp();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        for (idx, raw) in ordered_names.iter().enumerate() {
            let clean = raw.trim();
            if clean.is_empty() {
                continue;
            }
            tx.execute(
                "UPDATE tags
                 SET sort_order = ?1, updated_at_hlc = ?2
                 WHERE name = ?3 COLLATE NOCASE AND deleted_at_hlc IS NULL",
                params![idx as i64, hlc, clean],
            )?;
        }
        tx.commit()?;
        Ok(())
    })?;
    db.checkpoint_wal()?;
    list_library_shelves(db)
}

pub fn rename_shelf(db: &VellumDb, old_name: &str, new_name: &str) -> Result<bool> {
    let clean_old = old_name.trim();
    let clean_new = new_name.trim();
    anyhow::ensure!(!clean_new.is_empty(), "Shelf name cannot be empty");
    if clean_old.eq_ignore_ascii_case(clean_new) && clean_old == clean_new {
        return Ok(true);
    }
    let hlc = db.next_stamp();

    let updated = db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let tag_id: Option<String> = tx
            .query_row(
                "SELECT tag_id FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at_hlc IS NULL",
                params![clean_old],
                |r| r.get(0),
            )
            .optional()?;
        let Some(tag_id) = tag_id else {
            return Ok(false);
        };
        let conflict: Option<String> = tx
            .query_row(
                "SELECT tag_id FROM tags WHERE name = ?1 COLLATE NOCASE AND tag_id != ?2 AND deleted_at_hlc IS NULL",
                params![clean_new, tag_id],
                |r| r.get(0),
            )
            .optional()?;
        anyhow::ensure!(conflict.is_none(), "A shelf named \"{clean_new}\" already exists");

        tx.execute(
            "UPDATE tags SET name = ?1, updated_at_hlc = ?2 WHERE tag_id = ?3",
            params![clean_new, hlc, tag_id],
        )?;
        tx.commit()?;
        Ok(true)
    })?;
    if updated {
        db.checkpoint_wal()?;
    }
    Ok(updated)
}

pub fn delete_shelf(db: &VellumDb, name: &str) -> Result<bool> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let hlc = db.next_stamp();

    let deleted = db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let tag_id: Option<String> = tx
            .query_row(
                "SELECT tag_id FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at_hlc IS NULL",
                params![trimmed],
                |r| r.get(0),
            )
            .optional()?;
        let Some(tag_id) = tag_id else {
            return Ok(false);
        };
        tx.execute(
            "UPDATE book_tags SET deleted_at_hlc = ?1, updated_at_hlc = ?1 WHERE tag_id = ?2 AND deleted_at_hlc IS NULL",
            params![hlc, tag_id],
        )?;
        tx.execute(
            "UPDATE tags SET deleted_at_hlc = ?1, updated_at_hlc = ?1 WHERE tag_id = ?2",
            params![hlc, tag_id],
        )?;
        tx.commit()?;
        Ok(true)
    })?;
    if deleted {
        db.checkpoint_wal()?;
    }
    Ok(deleted)
}

pub fn set_book_shelves(
    db: &VellumDb,
    book_id: &str,
    shelf_names: &[String],
) -> Result<Vec<String>> {
    let mut normalized: Vec<String> = Vec::new();
    for raw in shelf_names {
        let clean = raw.trim();
        if clean.is_empty() {
            continue;
        }
        if !normalized.iter().any(|s| s.eq_ignore_ascii_case(clean)) {
            normalized.push(clean.to_string());
        }
    }

    let hlc = db.next_stamp();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;

        tx.execute(
            "UPDATE book_tags
             SET deleted_at_hlc = ?1, updated_at_hlc = ?1
             WHERE book_id = ?2 AND deleted_at_hlc IS NULL",
            params![hlc, book_id],
        )?;

        for name in &normalized {
            let (tag_id, _) = ensure_tag_in_tx(&tx, name, None, &hlc)?;
            tx.execute(
                "INSERT INTO book_tags (book_id, tag_id, updated_at_hlc, deleted_at_hlc)
                 VALUES (?1, ?2, ?3, NULL)
                 ON CONFLICT(book_id, tag_id) DO UPDATE SET
                     updated_at_hlc = excluded.updated_at_hlc,
                     deleted_at_hlc = NULL",
                params![book_id, tag_id, hlc],
            )?;
        }

        tx.commit()?;
        Ok(())
    })?;
    db.checkpoint_wal()?;
    list_book_tag_names(db, book_id)
}

pub fn list_all_annotations(
    db: &VellumDb,
    book_id: Option<&str>,
    color_token: Option<&str>,
    notes_only: bool,
) -> Result<Vec<LibraryAnnotationItem>> {
    let clean_book = book_id.map(str::trim).filter(|s| !s.is_empty());
    let clean_color = color_token.map(str::trim).filter(|s| !s.is_empty());
    let notes_flag = i32::from(notes_only);

    db.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT a.annotation_id, a.book_id, b.title, b.author, a.kind, a.chapter_index,
                    a.start_block_id, a.start_utf16, a.end_block_id, a.end_utf16,
                    a.quoted_text, a.note_markdown, a.color_token, a.source_anchors_json,
                    a.created_at_ms, a.updated_at_hlc
             FROM annotations a
             JOIN books b ON b.book_id = a.book_id
             WHERE a.deleted_at_hlc IS NULL
               AND b.deleted_at_hlc IS NULL
               AND (?1 IS NULL OR a.book_id = ?1)
               AND (?2 IS NULL OR a.color_token = ?2)
               AND (?3 = 0 OR (a.note_markdown IS NOT NULL AND trim(a.note_markdown) != ''))
             ORDER BY a.created_at_ms DESC, a.chapter_index ASC, a.start_block_id ASC",
        )?;
        let rows = stmt.query_map(params![clean_book, clean_color, notes_flag], |r| {
            let kind_str: String = r.get(4)?;
            let kind = AnnotationKind::from_db(&kind_str).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, e.into())
            })?;
            Ok(LibraryAnnotationItem {
                annotation_id: r.get(0)?,
                book_id: r.get(1)?,
                book_title: r.get(2)?,
                book_author: r.get(3)?,
                kind,
                chapter_index: r.get(5)?,
                start_block_id: r.get(6)?,
                start_utf16: r.get(7)?,
                end_block_id: r.get(8)?,
                end_utf16: r.get(9)?,
                quoted_text: r.get(10)?,
                note_markdown: r.get(11)?,
                color_token: r.get(12)?,
                source_anchors_json: r.get(13)?,
                created_at_ms: r.get(14)?,
                updated_at_hlc: r.get(15)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub fn soft_delete_book(db: &VellumDb, book_id: &str) -> Result<bool> {
    let hlc = db.next_stamp();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE books
             SET deleted_at_hlc = ?1, updated_at_hlc = ?1
             WHERE book_id = ?2 AND deleted_at_hlc IS NULL",
            params![hlc, book_id],
        )?;
        if changed > 0 {
            tx.execute(
                "DELETE FROM blocks_fts
                 WHERE rowid IN (SELECT doc_id FROM block_fts_meta WHERE book_id = ?1)",
                params![book_id],
            )?;
            tx.execute(
                "DELETE FROM block_fts_meta WHERE book_id = ?1",
                params![book_id],
            )?;
        }
        tx.commit()?;
        Ok(changed > 0)
    })
}

fn map_book_catalog_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BookCatalogItem> {
    let raw_tags: Option<String> = r.get(18)?;
    let mut tags: Vec<String> = raw_tags
        .map(|joined| {
            joined
                .split('\u{1F}')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    tags.sort_by_key(|a| a.to_lowercase());
    tags.dedup();

    let archived_int: i32 = r.get(9)?;
    Ok(BookCatalogItem {
        book_id: r.get(0)?,
        content_sha256: r.get(1)?,
        title: r.get(2)?,
        author: r.get(3)?,
        language: r.get(4)?,
        total_source_pages: r.get(5)?,
        total_chapters: r.get(6)?,
        total_words: r.get(7)?,
        cover_rel_path: r.get(8)?,
        source_pdf_archived: archived_int != 0,
        reflow_revision: r.get(10)?,
        imported_at_ms: r.get(11)?,
        last_opened_at_ms: r.get(12)?,
        current_chapter_index: r.get(13)?,
        current_block_id: r.get(14)?,
        current_utf16_offset: r.get(15)?,
        progress_ratio: r.get(16)?,
        furthest_ratio: r.get(17)?,
        tags,
    })
}

fn map_highlight_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredHighlight> {
    let kind_str: String = r.get(2)?;
    let kind = AnnotationKind::from_db(&kind_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, e.into())
    })?;
    Ok(StoredHighlight {
        annotation_id: r.get(0)?,
        book_id: r.get(1)?,
        kind,
        chapter_index: r.get(3)?,
        start_block_id: r.get(4)?,
        start_utf16: r.get(5)?,
        end_block_id: r.get(6)?,
        end_utf16: r.get(7)?,
        quoted_text: r.get(8)?,
        note_markdown: r.get(9)?,
        color_token: r.get(10)?,
        source_anchors_json: r.get(11)?,
        created_at_ms: r.get(12)?,
        updated_at_hlc: r.get(13)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::UpsertAnnotationInput;
    use std::fs;
    use std::path::Path;

    fn cleanup_db(path: &Path) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(format!("{}-wal", path.display()));
        let _ = fs::remove_file(format!("{}-shm", path.display()));
    }

    #[test]
    fn catalog_imports_tags_remaps_and_soft_deletes() -> Result<()> {
        let db_path = std::env::temp_dir().join(format!("vellum_catalog_{}.db", std::process::id()));
        cleanup_db(&db_path);
        let db = VellumDb::open(&db_path)?;

        let id = upsert_imported_book(
            &db,
            &ImportBookInput {
                book_id: "bk-1".into(),
                content_sha256: "deadbeef".into(),
                title: "Types & Systems".into(),
                author: Some("B. Pierce".into()),
                language: "en".into(),
                total_source_pages: 100,
                total_chapters: 5,
                total_words: 20_000,
                cover_rel_path: Some("cover.webp".into()),
                source_pdf_archived: true,
                reflow_config_json: "{}".into(),
            },
        )?;
        assert_eq!(id, "bk-1");
        assert_eq!(find_live_book_by_sha256(&db, "deadbeef")?.as_deref(), Some("bk-1"));

        assign_book_tag(&db, "bk-1", "Programming", Some("#4A90E2"))?;
        assign_book_tag(&db, "bk-1", "Compilers", None)?;
        assert_eq!(list_book_tag_names(&db, "bk-1")?, vec!["Compilers", "Programming"]);

        db.save_reading_anchor("bk-1", 1, 10, 4, 0.45, None)?;
        db.save_reading_anchor("bk-1", 1, 5, 0, 0.25, None)?;
        let anchor = get_reading_anchor(&db, "bk-1")?.expect("anchor");
        assert!((anchor.progress_ratio - 0.25).abs() < 1e-6);
        assert!((anchor.furthest_ratio - 0.45).abs() < 1e-6);

        let books = list_library_books(&db)?;
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].tags, vec!["Compilers", "Programming"]);
        assert_eq!(books[0].current_block_id, Some(5));

        assert!(update_book_metadata(&db, "bk-1", "Types & Languages", Some("B. Pierce"))?);
        let edited = get_book_summary(&db, "bk-1")?.expect("edited summary");
        assert_eq!(edited.title, "Types & Languages");
        assert_eq!(edited.author.as_deref(), Some("B. Pierce"));
        assert!(update_book_metadata(&db, "bk-1", "Types & Languages", None)?);
        let cleared_author = get_book_summary(&db, "bk-1")?.expect("cleared author");
        assert!(cleared_author.author.is_none());

        let rev = record_reflow_recompile(&db, "bk-1", 6, 20_500, "{\"profile\":\"novel\"}")?;
        assert_eq!(rev, 2);
        update_reading_anchor_location_only(&db, "bk-1", 2, 3, 7, 0.30, None)?;
        let updated_anchor = get_reading_anchor(&db, "bk-1")?.unwrap();
        assert_eq!(updated_anchor.chapter_index, 2);
        assert_eq!(updated_anchor.block_id, 3);

        db.upsert_annotation(&UpsertAnnotationInput {
            annotation_id: "hl-1".into(),
            book_id: "bk-1".into(),
            kind: AnnotationKind::Highlight,
            chapter_index: 1,
            start_block_id: 2,
            start_utf16: 0,
            end_block_id: 2,
            end_utf16: 10,
            quoted_text: "type safety".into(),
            note_markdown: None,
            color_token: "amber".into(),
            source_anchors_json: "[]".into(),
            created_at_ms: 1_700_000_000_000,
        })?;
        remap_annotation_coordinates(&db, "hl-1", 2, 4, 1, 4, 11)?;
        let ch2 = list_chapter_annotations(&db, "bk-1", 2)?;
        assert_eq!(ch2.len(), 1);
        assert_eq!(ch2[0].start_block_id, 4);
        assert_eq!(list_all_active_annotations_raw(&db, "bk-1")?.len(), 1);

        assert!(soft_delete_book(&db, "bk-1")?);
        assert!(find_live_book_by_sha256(&db, "deadbeef")?.is_none());
        assert!(list_library_books(&db)?.is_empty());
        assert!(get_book_summary(&db, "bk-1")?.is_none());

        cleanup_db(&db_path);
        Ok(())
    }

    #[test]
    fn shelf_crud_and_library_annotations_work() -> Result<()> {
        let db_path = std::env::temp_dir().join(format!("vellum_shelves_{}.db", std::process::id()));
        cleanup_db(&db_path);
        let db = VellumDb::open(&db_path)?;
        upsert_imported_book(
            &db,
            &ImportBookInput {
                book_id: "bk-2".into(),
                content_sha256: "cafebabe".into(),
                title: "Types & Languages".into(),
                author: Some("B. Pierce".into()),
                language: "en".into(),
                total_source_pages: 50,
                total_chapters: 3,
                total_words: 10_000,
                cover_rel_path: None,
                source_pdf_archived: false,
                reflow_config_json: "{}".into(),
            },
        )?;
        assign_book_tag(&db, "bk-2", "Programming", Some("#4A90E2"))?;
        db.upsert_annotation(&UpsertAnnotationInput {
            annotation_id: "hl-2".into(),
            book_id: "bk-2".into(),
            kind: AnnotationKind::Highlight,
            chapter_index: 1,
            start_block_id: 2,
            start_utf16: 0,
            end_block_id: 2,
            end_utf16: 10,
            quoted_text: "type safety".into(),
            note_markdown: None,
            color_token: "amber".into(),
            source_anchors_json: "[]".into(),
            created_at_ms: 1_700_000_000_000,
        })?;

        let shelf_created = create_shelf(&db, "Research", Some("#10B981"))?;
        assert_eq!(shelf_created.name, "Research");
        assert_eq!(shelf_created.book_count, 0);
        let assigned = set_book_shelves(&db, "bk-2", &["Research".into(), "CS Theory".into()])?;
        assert_eq!(assigned, vec!["CS Theory", "Research"]);
        assert!(rename_shelf(&db, "Research", "ML Research")?);
        let shelves = list_library_shelves(&db)?;
        assert_eq!(shelves.len(), 3);
        assert!(shelves.iter().any(|s| s.name == "ML Research" && s.book_count == 1));
        assert!(shelves.iter().any(|s| s.name == "Programming" && s.book_count == 0));
        assert!(delete_shelf(&db, "CS Theory")?);
        assert_eq!(list_book_tag_names(&db, "bk-2")?, vec!["ML Research"]);

        let reordered = reorder_shelves(
            &db,
            &["Programming".to_string(), "ML Research".to_string()],
        )?;
        let names: Vec<String> = reordered.into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["Programming", "ML Research"]);

        let reordered2 = reorder_shelves(
            &db,
            &["ML Research".to_string(), "Programming".to_string()],
        )?;
        let names2: Vec<String> = reordered2.into_iter().map(|s| s.name).collect();
        assert_eq!(names2, vec!["ML Research", "Programming"]);

        let all_anns = list_all_annotations(&db, None, Some("amber"), false)?;
        assert_eq!(all_anns.len(), 1);
        assert_eq!(all_anns[0].book_title, "Types & Languages");
        assert!(list_all_annotations(&db, None, None, true)?.is_empty());

        // Re-importing the same content hash after soft delete must use the new book_id.
        assert!(soft_delete_book(&db, "bk-2")?);
        let reimported_id = upsert_imported_book(
            &db,
            &ImportBookInput {
                book_id: "bk-2-reimported".into(),
                content_sha256: "cafebabe".into(),
                title: "Types & Languages".into(),
                author: Some("B. Pierce".into()),
                language: "en".into(),
                total_source_pages: 50,
                total_chapters: 3,
                total_words: 10_000,
                cover_rel_path: Some("cover.jpg".into()),
                source_pdf_archived: false,
                reflow_config_json: "{}".into(),
            },
        )?;
        assert_eq!(reimported_id, "bk-2-reimported");

        cleanup_db(&db_path);
        Ok(())
    }
}
