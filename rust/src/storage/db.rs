use crate::model::ChapterDoc;
use crate::pipeline::compiler::read_chapter_doc_zst;
use crate::storage::fts::sanitize_fts5_query;
use anyhow::{anyhow, Context, Result};
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const INIT_SQL: &str = include_str!("migrations/0001_init.sql");

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FtsSearchHit {
    pub book_id: String,
    pub chapter_index: u32,
    pub block_id: u32,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpsertAnnotationInput {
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Highlight,
    Bookmark,
}

impl AnnotationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Highlight => "highlight",
            Self::Bookmark => "bookmark",
        }
    }

    pub fn from_db(s: &str) -> Result<Self> {
        match s {
            "highlight" => Ok(Self::Highlight),
            "bookmark" => Ok(Self::Bookmark),
            other => Err(anyhow!("Unknown annotation kind: {other}")),
        }
    }
}

pub struct VellumDb {
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
    stamp_seq: AtomicU64,
    db_dir: PathBuf,
}

impl VellumDb {
    pub fn open(db_path: &Path) -> Result<Self> {
        let db_dir = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("Failed creating DB parent {}", parent.display()))?;
            }
        }

        let mut writer = Connection::open(db_path)
            .with_context(|| format!("Failed opening SQLite writer at {}", db_path.display()))?;
        writer.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;

        let user_version: i64 = writer.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version == 0 {
            let tx = writer.transaction()?;
            tx.execute_batch(INIT_SQL)?;
            tx.execute(
                "INSERT INTO device_meta (id, device_id, last_hlc) VALUES (1, 'local', '0')",
                [],
            )?;
            tx.pragma_update(None, "user_version", 3)?;
            tx.commit()?;
        } else {
            if user_version < 2 {
                let tx = writer.transaction()?;
                tx.execute_batch(
                    "DROP TABLE IF EXISTS blocks_fts;
                     DROP TABLE IF EXISTS block_fts_meta;
                     CREATE TABLE block_fts_meta (
                         doc_id        INTEGER PRIMARY KEY AUTOINCREMENT,
                         book_id       TEXT NOT NULL,
                         chapter_index INTEGER NOT NULL,
                         block_id      INTEGER NOT NULL
                     );
                     CREATE INDEX idx_block_fts_meta_book ON block_fts_meta(book_id);
                     CREATE VIRTUAL TABLE blocks_fts USING fts5(
                         content,
                         content='',
                         contentless_delete=1,
                         tokenize = 'porter unicode61 remove_diacritics 2'
                     );",
                )?;
                tx.pragma_update(None, "user_version", 2)?;
                tx.commit()?;
            }
            if user_version < 3 {
                let has_sort_order: bool = writer
                    .prepare("PRAGMA table_info(tags)")?
                    .query_map([], |r| r.get::<_, String>(1))?
                    .filter_map(std::result::Result::ok)
                    .any(|col| col == "sort_order");
                let tx = writer.transaction()?;
                if !has_sort_order {
                    tx.execute_batch("ALTER TABLE tags ADD COLUMN sort_order INTEGER;")?;
                }
                tx.pragma_update(None, "user_version", 3)?;
                tx.commit()?;
            }
        }

        let reader = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("Failed opening SQLite reader at {}", db_path.display()))?;
        reader.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA busy_timeout = 5000;",
        )?;

        Ok(Self {
            writer: Mutex::new(writer),
            reader: Mutex::new(reader),
            stamp_seq: AtomicU64::new(0),
            db_dir,
        })
    }

    pub fn checkpoint_wal(&self) -> Result<()> {
        self.with_writer(|conn| {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            Ok(())
        })
    }

    pub(crate) fn next_stamp(&self) -> String {
        let seq = self.stamp_seq.fetch_add(1, Ordering::Relaxed);
        format!("{:015}-{seq:06}", now_unix_ms())
    }

    pub(crate) fn with_writer<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T>,
    {
        let mut guard = self
            .writer
            .lock()
            .map_err(|_| anyhow!("SQLite writer mutex poisoned"))?;
        f(&mut guard)
    }

    pub(crate) fn with_reader<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        let guard = self
            .reader
            .lock()
            .map_err(|_| anyhow!("SQLite reader mutex poisoned"))?;
        f(&guard)
    }

    pub fn replace_book_fts_index(&self, book_id: &str, chapters: &[ChapterDoc]) -> Result<()> {
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM blocks_fts
                 WHERE rowid IN (SELECT doc_id FROM block_fts_meta WHERE book_id = ?1)",
                params![book_id],
            )?;
            tx.execute(
                "DELETE FROM block_fts_meta WHERE book_id = ?1",
                params![book_id],
            )?;
            {
                let mut ins_meta = tx.prepare(
                    "INSERT INTO block_fts_meta (book_id, chapter_index, block_id)
                     VALUES (?1, ?2, ?3)",
                )?;
                let mut ins_fts = tx.prepare(
                    "INSERT INTO blocks_fts (rowid, content) VALUES (?1, ?2)",
                )?;
                for ch in chapters {
                    for blk in &ch.blocks {
                        let txt = blk.text().trim();
                        if !txt.is_empty() {
                            ins_meta.execute(params![book_id, ch.chapter_index, blk.id()])?;
                            let rowid = tx.last_insert_rowid();
                            ins_fts.execute(params![rowid, txt])?;
                        }
                    }
                }
            }
            tx.commit()?;
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            Ok(())
        })
    }

    pub fn save_reading_anchor(
        &self,
        book_id: &str,
        chapter_index: u32,
        block_id: u32,
        utf16_offset: u32,
        progress_ratio: f64,
        source_anchor_json: Option<&str>,
    ) -> Result<String> {
        let clamped_ratio = progress_ratio.clamp(0.0, 1.0);
        let now_ms = now_unix_ms() as i64;
        let stamp = self.next_stamp();
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO reading_anchors (
                     book_id, chapter_index, block_id, utf16_offset,
                     progress_ratio, furthest_ratio, source_anchor_json,
                     updated_at_hlc, updated_by_device
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7, 'local')
                 ON CONFLICT(book_id) DO UPDATE SET
                     chapter_index      = excluded.chapter_index,
                     block_id           = excluded.block_id,
                     utf16_offset       = excluded.utf16_offset,
                     progress_ratio     = excluded.progress_ratio,
                     furthest_ratio     = MAX(reading_anchors.furthest_ratio, excluded.progress_ratio),
                     source_anchor_json = excluded.source_anchor_json,
                     updated_at_hlc     = excluded.updated_at_hlc,
                     updated_by_device  = 'local'",
                params![
                    book_id,
                    chapter_index,
                    block_id,
                    utf16_offset,
                    clamped_ratio,
                    source_anchor_json,
                    stamp
                ],
            )?;
            tx.execute(
                "UPDATE books SET last_opened_at_ms = ?1 WHERE book_id = ?2",
                params![now_ms, book_id],
            )?;
            tx.commit()?;
            Ok(stamp)
        })
    }

    pub fn search_fts(
        &self,
        book_id: Option<&str>,
        raw_query: &str,
        limit: usize,
    ) -> Result<Vec<FtsSearchHit>> {
        let Some(sanitized) = sanitize_fts5_query(raw_query) else {
            return Ok(Vec::new());
        };
        let lim = limit.max(1) as i64;
        let raw_matches: Vec<(String, u32, u32)> = self.with_reader(|conn| {
            let mut rows_out = Vec::new();
            if let Some(bid) = book_id {
                let mut stmt = conn.prepare(
                    "SELECT m.book_id, m.chapter_index, m.block_id
                     FROM blocks_fts
                     JOIN block_fts_meta m ON m.doc_id = blocks_fts.rowid
                     WHERE blocks_fts MATCH ?1 AND m.book_id = ?2
                     ORDER BY bm25(blocks_fts)
                     LIMIT ?3",
                )?;
                let rows = stmt.query_map(params![sanitized, bid, lim], map_fts_meta_row)?;
                for r in rows {
                    rows_out.push(r?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT m.book_id, m.chapter_index, m.block_id
                     FROM blocks_fts
                     JOIN block_fts_meta m ON m.doc_id = blocks_fts.rowid
                     WHERE blocks_fts MATCH ?1
                     ORDER BY bm25(blocks_fts)
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![sanitized, lim], map_fts_meta_row)?;
                for r in rows {
                    rows_out.push(r?);
                }
            }
            Ok(rows_out)
        })?;

        let mut chapter_cache: HashMap<(String, u32), ChapterDoc> = HashMap::new();
        let mut hits = Vec::with_capacity(raw_matches.len());

        for (hit_book_id, ch_idx, blk_id) in raw_matches {
            if let std::collections::hash_map::Entry::Vacant(e) =
                chapter_cache.entry((hit_book_id.clone(), ch_idx))
            {
                let primary_dir = self.db_dir.join("books").join(&hit_book_id);
                let alt_dir = self.db_dir.join(&hit_book_id);
                if let Ok(loaded) =
                    read_chapter_doc_zst(&primary_dir, ch_idx).or_else(|_| read_chapter_doc_zst(&alt_dir, ch_idx))
                {
                    e.insert(loaded);
                }
            }

            let snippet = chapter_cache
                .get(&(hit_book_id.clone(), ch_idx))
                .and_then(|doc| doc.blocks.iter().find(|b| b.id() == blk_id))
                .map(|blk| build_fts_snippet(blk.text(), raw_query))
                .unwrap_or_else(|| format!("Chapter {} match", ch_idx + 1));

            hits.push(FtsSearchHit {
                book_id: hit_book_id,
                chapter_index: ch_idx,
                block_id: blk_id,
                snippet,
            });
        }

        Ok(hits)
    }

    pub fn upsert_annotation(&self, input: &UpsertAnnotationInput) -> Result<String> {
        let stamp = self.next_stamp();
        self.with_writer(|conn| {
            conn.execute(
                "INSERT INTO annotations (
                     annotation_id, book_id, kind, chapter_index,
                     start_block_id, start_utf16, end_block_id, end_utf16,
                     quoted_text, note_markdown, color_token, source_anchors_json,
                     created_at_ms, updated_at_hlc, deleted_at_hlc
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, NULL)
                 ON CONFLICT(annotation_id) DO UPDATE SET
                     kind                = excluded.kind,
                     chapter_index       = excluded.chapter_index,
                     start_block_id      = excluded.start_block_id,
                     start_utf16         = excluded.start_utf16,
                     end_block_id        = excluded.end_block_id,
                     end_utf16           = excluded.end_utf16,
                     quoted_text         = excluded.quoted_text,
                     note_markdown       = excluded.note_markdown,
                     color_token         = excluded.color_token,
                     source_anchors_json = excluded.source_anchors_json,
                     updated_at_hlc      = excluded.updated_at_hlc,
                     deleted_at_hlc      = NULL",
                params![
                    input.annotation_id,
                    input.book_id,
                    input.kind.as_str(),
                    input.chapter_index,
                    input.start_block_id,
                    input.start_utf16,
                    input.end_block_id,
                    input.end_utf16,
                    input.quoted_text,
                    input.note_markdown,
                    input.color_token,
                    input.source_anchors_json,
                    input.created_at_ms,
                    stamp
                ],
            )?;
            Ok(stamp)
        })
    }

    pub fn soft_delete_annotation(&self, annotation_id: &str) -> Result<bool> {
        let stamp = self.next_stamp();
        self.with_writer(|conn| {
            let changed = conn.execute(
                "UPDATE annotations
                 SET deleted_at_hlc = ?1, updated_at_hlc = ?1
                 WHERE annotation_id = ?2 AND deleted_at_hlc IS NULL",
                params![stamp, annotation_id],
            )?;
            Ok(changed > 0)
        })
    }
}

fn map_fts_meta_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<(String, u32, u32)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
}

fn build_fts_snippet(text: &str, raw_query: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let tokens: Vec<String> = raw_query
        .split_whitespace()
        .map(|t| {
            t.chars()
                .filter(|c| c.is_alphanumeric() || *c == '\'' || *c == '_')
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|t| !t.is_empty())
        .collect();

    let lower = trimmed.to_lowercase();
    let mut best_match: Option<(usize, usize)> = None;
    for tok in &tokens {
        if let Some(byte_idx) = lower.find(tok.as_str()) {
            // Map byte offset safely on char boundary
            if trimmed.is_char_boundary(byte_idx) && trimmed.is_char_boundary(byte_idx + tok.len())
            {
                best_match = Some((byte_idx, byte_idx + tok.len()));
                break;
            }
        }
    }

    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let total_chars = chars.len();
    let max_window = 140usize;

    let (win_start_char, win_end_char, highlight_range) = if let Some((b_start, b_end)) = best_match
    {
        let c_start = chars
            .iter()
            .position(|(b, _)| *b >= b_start)
            .unwrap_or(0);
        let half = max_window / 2;
        let ws = c_start.saturating_sub(half);
        let we = (ws + max_window).min(total_chars);
        (ws, we, Some((b_start, b_end)))
    } else {
        (0, total_chars.min(max_window), None)
    };

    let b_win_start = chars.get(win_start_char).map(|(b, _)| *b).unwrap_or(0);
    let b_win_end = if win_end_char < total_chars {
        chars[win_end_char].0
    } else {
        trimmed.len()
    };

    let mut out = String::with_capacity(max_window + 16);
    if win_start_char > 0 {
        out.push('…');
    }

    if let Some((hs, he)) = highlight_range {
        if hs >= b_win_start && he <= b_win_end {
            out.push_str(&trimmed[b_win_start..hs]);
            out.push('\x01');
            out.push_str(&trimmed[hs..he]);
            out.push('\x02');
            out.push_str(&trimmed[he..b_win_end]);
        } else {
            out.push_str(&trimmed[b_win_start..b_win_end]);
        }
    } else {
        out.push_str(&trimmed[b_win_start..b_win_end]);
    }

    if win_end_char < total_chars {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NormRect, SemanticBlock, SourceAnchor};
    use crate::storage::catalog::{upsert_imported_book, ImportBookInput};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn temp_db_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("vellum_{name}_{}.db", std::process::id()))
    }

    fn cleanup_db(path: &Path) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(format!("{}-wal", path.display()));
        let _ = fs::remove_file(format!("{}-shm", path.display()));
    }

    fn seed_book(db: &VellumDb, book_id: &str) -> Result<()> {
        upsert_imported_book(
            db,
            &ImportBookInput {
                book_id: book_id.to_string(),
                content_sha256: format!("sha_{book_id}"),
                title: "Concurrency & Typography".to_string(),
                author: Some("Tim O'Reilly".to_string()),
                language: "en".to_string(),
                total_source_pages: 42,
                total_chapters: 2,
                total_words: 1000,
                cover_rel_path: None,
                source_pdf_archived: false,
                reflow_config_json: "{}".to_string(),
            },
        )?;
        Ok(())
    }

    #[test]
    fn stamps_stay_strictly_monotonic() {
        let db_path = temp_db_path("stamps");
        cleanup_db(&db_path);
        let db = VellumDb::open(&db_path).unwrap();
        let s1 = db.next_stamp();
        let s2 = db.next_stamp();
        assert!(s2 > s1);
        cleanup_db(&db_path);
    }

    #[test]
    fn wal_concurrent_reads_and_hostile_fts5_queries() -> Result<()> {
        let test_dir = std::env::temp_dir().join(format!("vellum_wal_fts_dir_{}", std::process::id()));
        if test_dir.exists() {
            fs::remove_dir_all(&test_dir)?;
        }
        fs::create_dir_all(&test_dir)?;
        let db_path = test_dir.join("vellum.db");
        let db = Arc::new(VellumDb::open(&db_path)?);
        seed_book(&db, "book-1")?;

        let chapters = vec![ChapterDoc {
            chapter_index: 0,
            title: "Chapter 1".to_string(),
            word_count: 14,
            blocks: vec![SemanticBlock::Paragraph {
                id: 1,
                text: "O'Reilly published C++ systems books with offline full-text indexing."
                    .to_string(),
                spans: Vec::new(),
                indent: false,
                source_map: vec![SourceAnchor {
                    page: 0,
                    rect: NormRect::full_page(),
                }],
            }],
            footnotes: Default::default(),
        }];
        let ch_dir = db_path
            .parent()
            .unwrap_or(Path::new("."))
            .join("books")
            .join("book-1")
            .join("chapters");
        fs::create_dir_all(&ch_dir)?;
        let compressed_ch =
            zstd::encode_all(serde_json::to_vec(&chapters[0])?.as_slice(), 6)?;
        fs::write(ch_dir.join("ch_0001.json.zst"), compressed_ch)?;

        db.replace_book_fts_index("book-1", &chapters)?;

        // Concurrent WAL read + write across threads
        let db_r = Arc::clone(&db);
        let reader_handle = std::thread::spawn(move || -> Result<()> {
            for _ in 0..20 {
                let hits = db_r.search_fts(Some("book-1"), "O'Reilly", 5)?;
                assert_eq!(hits.len(), 1);
                assert!(
                    hits[0].snippet.contains('\x01'),
                    "expected \\x01 in snippet: {:?}",
                    hits[0].snippet
                );
                assert!(hits[0].snippet.contains('\x02'));
            }
            Ok(())
        });

        for i in 1..=10 {
            db.save_reading_anchor(
                "book-1",
                0,
                1,
                i * 2,
                (i as f64) * 0.05,
                Some("{\"page\":0}"),
            )?;
        }
        reader_handle.join().unwrap()?;

        // Hostile FTS5 syntax tests: should never return SQLite syntax error
        assert_eq!(sanitize_fts5_query("C++"), Some("\"C\"*".to_string()));
        assert_eq!(
            sanitize_fts5_query("\"unclosed quote"),
            Some("\"unclosed quote\"".to_string())
        );
        let cpp_hits = db.search_fts(None, "C++", 5)?;
        assert_eq!(cpp_hits.len(), 1);
        assert!(db.search_fts(None, "\"unclosed", 5).is_ok());
        assert!(db.search_fts(None, "*** () \"\"", 5)?.is_empty());

        let _ = fs::remove_dir_all(&test_dir);
        Ok(())
    }

    #[test]
    fn annotation_upsert_and_tombstone() -> Result<()> {
        let db_path = temp_db_path("ann_tomb");
        cleanup_db(&db_path);
        let db = VellumDb::open(&db_path)?;
        seed_book(&db, "book-2")?;

        let input = UpsertAnnotationInput {
            annotation_id: "ann-1".to_string(),
            book_id: "book-2".to_string(),
            kind: AnnotationKind::Highlight,
            chapter_index: 0,
            start_block_id: 2,
            start_utf16: 0,
            end_block_id: 2,
            end_utf16: 12,
            quoted_text: "hello world".to_string(),
            note_markdown: Some("key quote".to_string()),
            color_token: "amber".to_string(),
            source_anchors_json: "[]".to_string(),
            created_at_ms: 1_700_000_000_000,
        };
        db.upsert_annotation(&input)?;
        assert!(db.soft_delete_annotation("ann-1")?);
        assert!(!db.soft_delete_annotation("ann-1")?);

        cleanup_db(&db_path);
        Ok(())
    }
}
