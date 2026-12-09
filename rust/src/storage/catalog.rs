use crate::storage::db::{
    now_unix_ms, AnnotationKind, OplogEntityType, OplogOpType, VellumDb,
};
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
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let hlc = db.next_hlc_in_tx(&tx)?;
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
                hlc
            ],
        )?;

        let actual_book_id: String = tx.query_row(
            "SELECT book_id FROM books WHERE content_sha256 = ?1",
            params![input.content_sha256],
            |r| r.get(0),
        )?;
        let payload = serde_json::json!({
            "title": input.title,
            "author": input.author,
            "last_opened_at_ms": now_ms,
        })
        .to_string();
        VellumDb::record_oplog(
            &tx,
            &hlc,
            OplogEntityType::Book,
            &actual_book_id,
            OplogOpType::Upsert,
            &payload,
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
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let hlc = db.next_hlc_in_tx(&tx)?;
        tx.execute(
            "UPDATE books
             SET total_chapters = ?1,
                 total_words = ?2,
                 reflow_config_json = ?3,
                 reflow_revision = reflow_revision + 1,
                 updated_at_hlc = ?4
             WHERE book_id = ?5",
            params![total_chapters, total_words, reflow_config_json, hlc, book_id],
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

pub fn update_book_metadata(
    db: &VellumDb,
    book_id: &str,
    title: &str,
    author: Option<&str>,
) -> Result<bool> {
    let clean_title = title.trim();
    anyhow::ensure!(!clean_title.is_empty(), "Book title cannot be empty");
    let clean_author = author.map(str::trim).filter(|s| !s.is_empty());

    let updated = db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let hlc = db.next_hlc_in_tx(&tx)?;
        let rows = tx.execute(
            "UPDATE books
             SET title = ?1,
                 author = ?2,
                 updated_at_hlc = ?3
             WHERE book_id = ?4 AND deleted_at_hlc IS NULL",
            params![clean_title, clean_author, hlc, book_id],
        )?;
        if rows > 0 {
            let payload = serde_json::json!({
                "title": clean_title,
                "author": clean_author,
            })
            .to_string();
            VellumDb::record_oplog(
                &tx,
                &hlc,
                OplogEntityType::Book,
                book_id,
                OplogOpType::Upsert,
                &payload,
            )?;
        }
        tx.commit()?;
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
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let hlc = db.next_hlc_in_tx(&tx)?;
        tx.execute(
            "UPDATE reading_anchors
             SET chapter_index = ?1,
                 block_id = ?2,
                 utf16_offset = ?3,
                 progress_ratio = ?4,
                 furthest_ratio = MAX(furthest_ratio, ?4),
                 source_anchor_json = COALESCE(?5, source_anchor_json),
                 updated_at_hlc = ?6,
                 updated_by_device = ?7
             WHERE book_id = ?8",
            params![
                chapter_index,
                block_id,
                utf16_offset,
                clamped,
                source_anchor_json,
                hlc,
                db.device_id(),
                book_id
            ],
        )?;
        tx.commit()?;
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
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let hlc = db.next_hlc_in_tx(&tx)?;
        tx.execute(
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
                hlc,
                annotation_id
            ],
        )?;
        tx.commit()?;
        Ok(())
    })
}

pub fn assign_book_tag(
    db: &VellumDb,
    book_id: &str,
    tag_name: &str,
    color_hex: Option<&str>,
) -> Result<String> {
    let trimmed = tag_name.trim();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let hlc = db.next_hlc_in_tx(&tx)?;
        let existing_tag_id: Option<String> = tx
            .query_row(
                "SELECT tag_id FROM tags WHERE name = ?1",
                params![trimmed],
                |r| r.get(0),
            )
            .optional()?;
        let tag_id = match existing_tag_id {
            Some(id) => {
                tx.execute(
                    "UPDATE tags SET deleted_at_hlc = NULL, updated_at_hlc = ?1 WHERE tag_id = ?2",
                    params![hlc, id],
                )?;
                id
            }
            None => {
                let id = uuid::Uuid::now_v7().to_string();
                tx.execute(
                    "INSERT INTO tags (tag_id, name, color_hex, updated_at_hlc, deleted_at_hlc)
                     VALUES (?1, ?2, ?3, ?4, NULL)",
                    params![id, trimmed, color_hex, hlc],
                )?;
                id
            }
        };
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

pub fn soft_delete_book(db: &VellumDb, book_id: &str) -> Result<bool> {
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        let hlc = db.next_hlc_in_tx(&tx)?;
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
            VellumDb::record_oplog(
                &tx,
                &hlc,
                OplogEntityType::Book,
                book_id,
                OplogOpType::Delete,
                "{}",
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
}
