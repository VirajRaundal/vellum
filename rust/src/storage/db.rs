use crate::model::ChapterDoc;
use crate::pipeline::compiler::read_chapter_doc_zst;
use crate::storage::fts::sanitize_fts5_query;
use anyhow::{anyhow, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const INIT_SQL: &str = include_str!("migrations/0001_init.sql");

#[derive(Debug, Clone)]
pub struct HlcClock {
    device_id: String,
    last_ms: u64,
    counter: u32,
}

impl HlcClock {
    pub fn from_persisted(device_id: &str, persisted_hlc: &str) -> Self {
        let (last_ms, counter) = parse_hlc_prefix(persisted_hlc).unwrap_or((now_unix_ms(), 0));
        Self {
            device_id: device_id.to_string(),
            last_ms,
            counter,
        }
    }

    pub fn tick(&mut self) -> String {
        let now = now_unix_ms();
        if now > self.last_ms {
            self.last_ms = now;
            self.counter = 0;
        } else {
            self.counter = self.counter.saturating_add(1);
        }
        format_hlc(self.last_ms, self.counter, &self.device_id)
    }

    pub fn observe_remote(&mut self, remote_hlc: &str) -> Result<String> {
        let (remote_ms, remote_counter) = parse_hlc_prefix(remote_hlc)
            .ok_or_else(|| anyhow!("Invalid remote HLC format: {remote_hlc}"))?;
        let now = now_unix_ms();
        let next_ms = now.max(self.last_ms).max(remote_ms);

        if next_ms == self.last_ms && next_ms == remote_ms {
            self.counter = self.counter.max(remote_counter).saturating_add(1);
        } else if next_ms == self.last_ms {
            self.counter = self.counter.saturating_add(1);
        } else if next_ms == remote_ms {
            self.counter = remote_counter.saturating_add(1);
        } else {
            self.counter = 0;
        }
        self.last_ms = next_ms;
        Ok(format_hlc(self.last_ms, self.counter, &self.device_id))
    }
}

fn parse_hlc_prefix(hlc: &str) -> Option<(u64, u32)> {
    let mut parts = hlc.splitn(3, '-');
    let ms = parts.next()?.parse::<u64>().ok()?;
    let counter = parts.next()?.parse::<u32>().ok()?;
    Some((ms, counter))
}

fn format_hlc(ms: u64, counter: u32, device_id: &str) -> String {
    format!("{ms:015}-{counter:06}-{device_id}")
}

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OplogEntityType {
    Book,
    Tag,
    BookTag,
    Anchor,
    Annotation,
}

impl OplogEntityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Book => "book",
            Self::Tag => "tag",
            Self::BookTag => "book_tag",
            Self::Anchor => "anchor",
            Self::Annotation => "annotation",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OplogOpType {
    Upsert,
    Delete,
}

impl OplogOpType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upsert => "upsert",
            Self::Delete => "delete",
        }
    }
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OplogEntry {
    pub hlc: String,
    pub entity_type: OplogEntityType,
    pub entity_id: String,
    pub op_type: OplogOpType,
    pub payload_json: String,
}

pub struct VellumDb {
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
    clock: Mutex<HlcClock>,
    device_id: String,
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
            let dev_id = uuid::Uuid::now_v7().to_string();
            let init_hlc = format_hlc(now_unix_ms(), 0, &dev_id);
            tx.execute(
                "INSERT INTO device_meta (id, device_id, last_hlc) VALUES (1, ?1, ?2)",
                params![dev_id, init_hlc],
            )?;
            tx.pragma_update(None, "user_version", 2)?;
            tx.commit()?;
        } else if user_version < 2 {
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

        let (device_id, last_hlc): (String, String) = writer.query_row(
            "SELECT device_id, last_hlc FROM device_meta WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;

        let reader = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("Failed opening SQLite reader at {}", db_path.display()))?;
        reader.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA busy_timeout = 5000;",
        )?;

        let clock = HlcClock::from_persisted(&device_id, &last_hlc);
        Ok(Self {
            writer: Mutex::new(writer),
            reader: Mutex::new(reader),
            clock: Mutex::new(clock),
            device_id,
            db_dir,
        })
    }

    pub fn checkpoint_wal(&self) -> Result<()> {
        self.with_writer(|conn| {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            Ok(())
        })
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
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

    pub(crate) fn next_hlc_in_tx(&self, tx: &Transaction<'_>) -> Result<String> {
        let mut clock = self
            .clock
            .lock()
            .map_err(|_| anyhow!("HLC clock mutex poisoned"))?;
        let hlc = clock.tick();
        tx.execute(
            "UPDATE device_meta SET last_hlc = ?1 WHERE id = 1",
            params![hlc],
        )?;
        Ok(hlc)
    }

    pub(crate) fn observe_hlc_in_tx(
        &self,
        tx: &Transaction<'_>,
        remote_hlc: &str,
    ) -> Result<String> {
        let mut clock = self
            .clock
            .lock()
            .map_err(|_| anyhow!("HLC clock mutex poisoned"))?;
        let merged = clock.observe_remote(remote_hlc)?;
        tx.execute(
            "UPDATE device_meta SET last_hlc = ?1 WHERE id = 1",
            params![merged],
        )?;
        Ok(merged)
    }

    pub(crate) fn record_oplog(
        tx: &Transaction<'_>,
        hlc: &str,
        entity_type: OplogEntityType,
        entity_id: &str,
        op_type: OplogOpType,
        payload_json: &str,
    ) -> Result<()> {
        tx.execute(
            "INSERT OR IGNORE INTO sync_oplog (hlc, entity_type, entity_id, op_type, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                hlc,
                entity_type.as_str(),
                entity_id,
                op_type.as_str(),
                payload_json
            ],
        )?;
        Ok(())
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
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let hlc = self.next_hlc_in_tx(&tx)?;
            tx.execute(
                "INSERT INTO reading_anchors (
                     book_id, chapter_index, block_id, utf16_offset,
                     progress_ratio, furthest_ratio, source_anchor_json,
                     updated_at_hlc, updated_by_device
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7, ?8)
                 ON CONFLICT(book_id) DO UPDATE SET
                     chapter_index      = excluded.chapter_index,
                     block_id           = excluded.block_id,
                     utf16_offset       = excluded.utf16_offset,
                     progress_ratio     = excluded.progress_ratio,
                     furthest_ratio     = MAX(reading_anchors.furthest_ratio, excluded.progress_ratio),
                     source_anchor_json = excluded.source_anchor_json,
                     updated_at_hlc     = excluded.updated_at_hlc,
                     updated_by_device  = excluded.updated_by_device",
                params![
                    book_id,
                    chapter_index,
                    block_id,
                    utf16_offset,
                    clamped_ratio,
                    source_anchor_json,
                    hlc,
                    self.device_id
                ],
            )?;
            tx.execute(
                "UPDATE books SET last_opened_at_ms = ?1 WHERE book_id = ?2",
                params![now_ms, book_id],
            )?;

            let payload = serde_json::json!({
                "book_id": book_id,
                "chapter_index": chapter_index,
                "block_id": block_id,
                "utf16_offset": utf16_offset,
                "progress_ratio": clamped_ratio,
                "source_anchor_json": source_anchor_json,
                "updated_by_device": self.device_id,
            })
            .to_string();
            Self::record_oplog(
                &tx,
                &hlc,
                OplogEntityType::Anchor,
                book_id,
                OplogOpType::Upsert,
                &payload,
            )?;
            tx.commit()?;
            Ok(hlc)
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
            if !chapter_cache.contains_key(&(hit_book_id.clone(), ch_idx)) {
                let primary_dir = self.db_dir.join("books").join(&hit_book_id);
                let alt_dir = self.db_dir.join(&hit_book_id);
                let doc = read_chapter_doc_zst(&primary_dir, ch_idx)
                    .or_else(|_| read_chapter_doc_zst(&alt_dir, ch_idx));
                if let Ok(loaded) = doc {
                    chapter_cache.insert((hit_book_id.clone(), ch_idx), loaded);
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
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let hlc = self.next_hlc_in_tx(&tx)?;
            tx.execute(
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
                    hlc
                ],
            )?;
            let payload = serde_json::to_string(input)?;
            Self::record_oplog(
                &tx,
                &hlc,
                OplogEntityType::Annotation,
                &input.annotation_id,
                OplogOpType::Upsert,
                &payload,
            )?;
            tx.commit()?;
            Ok(hlc)
        })
    }

    pub fn soft_delete_annotation(&self, annotation_id: &str) -> Result<bool> {
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let hlc = self.next_hlc_in_tx(&tx)?;
            let changed = tx.execute(
                "UPDATE annotations
                 SET deleted_at_hlc = ?1, updated_at_hlc = ?1
                 WHERE annotation_id = ?2 AND deleted_at_hlc IS NULL",
                params![hlc, annotation_id],
            )?;
            if changed > 0 {
                Self::record_oplog(
                    &tx,
                    &hlc,
                    OplogEntityType::Annotation,
                    annotation_id,
                    OplogOpType::Delete,
                    "{}",
                )?;
            }
            tx.commit()?;
            Ok(changed > 0)
        })
    }

    pub fn apply_remote_oplog(&self, entries: &[OplogEntry]) -> Result<usize> {
        if entries.is_empty() {
            return Ok(0);
        }
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let mut applied = 0usize;

            for entry in entries {
                self.observe_hlc_in_tx(&tx, &entry.hlc)?;
                let changed = apply_single_oplog_entry(&tx, entry)?;
                Self::record_oplog(
                    &tx,
                    &entry.hlc,
                    entry.entity_type,
                    &entry.entity_id,
                    entry.op_type,
                    &entry.payload_json,
                )?;
                if changed {
                    applied += 1;
                }
            }

            tx.commit()?;
            Ok(applied)
        })
    }

    pub fn record_reading_session(
        &self,
        book_id: &str,
        started_at_ms: i64,
        duration_sec: u32,
        words_read: u32,
    ) -> Result<String> {
        let session_id = uuid::Uuid::now_v7().to_string();
        self.with_writer(|conn| {
            conn.execute(
                "INSERT INTO reading_sessions (session_id, book_id, started_at_ms, duration_sec, words_read)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![session_id, book_id, started_at_ms, duration_sec, words_read],
            )?;
            Ok(session_id)
        })
    }

    pub fn get_rolling_wpm(&self, book_id: Option<&str>, recent_limit: usize) -> Result<f32> {
        let lim = recent_limit.max(1) as i64;
        self.with_reader(|conn| {
            let (total_words, total_secs): (i64, i64) = match book_id {
                Some(bid) => conn
                    .query_row(
                        "SELECT COALESCE(SUM(words_read), 0), COALESCE(SUM(duration_sec), 0)
                         FROM (
                             SELECT words_read, duration_sec FROM reading_sessions
                             WHERE book_id = ?1 AND duration_sec > 0
                             ORDER BY started_at_ms DESC LIMIT ?2
                         )",
                        params![bid, lim],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .unwrap_or((0, 0)),
                None => conn
                    .query_row(
                        "SELECT COALESCE(SUM(words_read), 0), COALESCE(SUM(duration_sec), 0)
                         FROM (
                             SELECT words_read, duration_sec FROM reading_sessions
                             WHERE duration_sec > 0
                             ORDER BY started_at_ms DESC LIMIT ?1
                         )",
                        params![lim],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .unwrap_or((0, 0)),
            };

            if total_secs <= 0 {
                Ok(0.0)
            } else {
                Ok((total_words as f64 * 60.0 / total_secs as f64) as f32)
            }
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

#[derive(Deserialize)]
struct RemoteAnchorPayload {
    book_id: String,
    chapter_index: u32,
    block_id: u32,
    utf16_offset: u32,
    progress_ratio: f64,
    #[serde(default)]
    source_anchor_json: Option<String>,
    updated_by_device: String,
}

#[derive(Deserialize)]
struct RemoteTagPayload {
    name: String,
    #[serde(default)]
    color_hex: Option<String>,
}

#[derive(Deserialize)]
struct RemoteBookPatch {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    last_opened_at_ms: Option<i64>,
}

fn apply_single_oplog_entry(tx: &Transaction<'_>, entry: &OplogEntry) -> Result<bool> {
    let rows = match (entry.entity_type, entry.op_type) {
        (OplogEntityType::Anchor, OplogOpType::Upsert) => {
            let p: RemoteAnchorPayload = serde_json::from_str(&entry.payload_json)?;
            let ratio = p.progress_ratio.clamp(0.0, 1.0);
            tx.execute(
                "INSERT INTO reading_anchors (
                     book_id, chapter_index, block_id, utf16_offset,
                     progress_ratio, furthest_ratio, source_anchor_json,
                     updated_at_hlc, updated_by_device
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7, ?8)
                 ON CONFLICT(book_id) DO UPDATE SET
                     chapter_index      = excluded.chapter_index,
                     block_id           = excluded.block_id,
                     utf16_offset       = excluded.utf16_offset,
                     progress_ratio     = excluded.progress_ratio,
                     furthest_ratio     = MAX(reading_anchors.furthest_ratio, excluded.progress_ratio),
                     source_anchor_json = excluded.source_anchor_json,
                     updated_at_hlc     = excluded.updated_at_hlc,
                     updated_by_device  = excluded.updated_by_device
                 WHERE reading_anchors.updated_at_hlc < excluded.updated_at_hlc",
                params![
                    p.book_id,
                    p.chapter_index,
                    p.block_id,
                    p.utf16_offset,
                    ratio,
                    p.source_anchor_json,
                    entry.hlc,
                    p.updated_by_device
                ],
            )?
        }
        (OplogEntityType::Annotation, OplogOpType::Upsert) => {
            let p: UpsertAnnotationInput = serde_json::from_str(&entry.payload_json)?;
            tx.execute(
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
                     deleted_at_hlc      = NULL
                 WHERE annotations.updated_at_hlc < excluded.updated_at_hlc",
                params![
                    p.annotation_id,
                    p.book_id,
                    p.kind.as_str(),
                    p.chapter_index,
                    p.start_block_id,
                    p.start_utf16,
                    p.end_block_id,
                    p.end_utf16,
                    p.quoted_text,
                    p.note_markdown,
                    p.color_token,
                    p.source_anchors_json,
                    p.created_at_ms,
                    entry.hlc
                ],
            )?
        }
        (OplogEntityType::Annotation, OplogOpType::Delete) => tx.execute(
            "UPDATE annotations
             SET deleted_at_hlc = ?1, updated_at_hlc = ?1
             WHERE annotation_id = ?2 AND updated_at_hlc < ?1",
            params![entry.hlc, entry.entity_id],
        )?,
        (OplogEntityType::Tag, OplogOpType::Upsert) => {
            let p: RemoteTagPayload = serde_json::from_str(&entry.payload_json)?;
            tx.execute(
                "INSERT INTO tags (tag_id, name, color_hex, updated_at_hlc, deleted_at_hlc)
                 VALUES (?1, ?2, ?3, ?4, NULL)
                 ON CONFLICT(tag_id) DO UPDATE SET
                     name           = excluded.name,
                     color_hex      = excluded.color_hex,
                     updated_at_hlc = excluded.updated_at_hlc,
                     deleted_at_hlc = NULL
                 WHERE tags.updated_at_hlc < excluded.updated_at_hlc",
                params![entry.entity_id, p.name, p.color_hex, entry.hlc],
            )?
        }
        (OplogEntityType::Tag, OplogOpType::Delete) => tx.execute(
            "UPDATE tags SET deleted_at_hlc = ?1, updated_at_hlc = ?1
             WHERE tag_id = ?2 AND updated_at_hlc < ?1",
            params![entry.hlc, entry.entity_id],
        )?,
        (OplogEntityType::BookTag, op) => {
            let Some((book_id, tag_id)) = entry.entity_id.split_once(':') else {
                return Err(anyhow!("Invalid book_tag entity_id: {}", entry.entity_id));
            };
            match op {
                OplogOpType::Upsert => tx.execute(
                    "INSERT INTO book_tags (book_id, tag_id, updated_at_hlc, deleted_at_hlc)
                     VALUES (?1, ?2, ?3, NULL)
                     ON CONFLICT(book_id, tag_id) DO UPDATE SET
                         updated_at_hlc = excluded.updated_at_hlc,
                         deleted_at_hlc = NULL
                     WHERE book_tags.updated_at_hlc < excluded.updated_at_hlc",
                    params![book_id, tag_id, entry.hlc],
                )?,
                OplogOpType::Delete => tx.execute(
                    "UPDATE book_tags SET deleted_at_hlc = ?1, updated_at_hlc = ?1
                     WHERE book_id = ?2 AND tag_id = ?3 AND updated_at_hlc < ?1",
                    params![entry.hlc, book_id, tag_id],
                )?,
            }
        }
        (OplogEntityType::Book, OplogOpType::Upsert) => {
            let patch: RemoteBookPatch = serde_json::from_str(&entry.payload_json)?;
            tx.execute(
                "UPDATE books
                 SET title = COALESCE(?1, title),
                     author = COALESCE(?2, author),
                     last_opened_at_ms = COALESCE(?3, last_opened_at_ms),
                     updated_at_hlc = ?4,
                     deleted_at_hlc = NULL
                 WHERE book_id = ?5 AND updated_at_hlc < ?4",
                params![
                    patch.title,
                    patch.author,
                    patch.last_opened_at_ms,
                    entry.hlc,
                    entry.entity_id
                ],
            )?
        }
        (OplogEntityType::Book, OplogOpType::Delete) => tx.execute(
            "UPDATE books SET deleted_at_hlc = ?1, updated_at_hlc = ?1
             WHERE book_id = ?2 AND updated_at_hlc < ?1",
            params![entry.hlc, entry.entity_id],
        )?,
        (OplogEntityType::Anchor, OplogOpType::Delete) => 0,
    };
    Ok(rows > 0)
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
    fn hlc_clock_stays_strictly_monotonic_across_ticks_and_remote_skew() -> Result<()> {
        let mut clock = HlcClock::from_persisted("dev-a", "000000000000001-000000-dev-a");
        let h1 = clock.tick();
        let h2 = clock.tick();
        assert!(h2 > h1);

        // Remote clock skewed 10 seconds in the future
        let future_ms = now_unix_ms() + 10_000;
        let remote = format!("{future_ms:015}-000005-dev-b");
        let merged = clock.observe_remote(&remote)?;
        assert!(merged > remote);
        let h3 = clock.tick();
        assert!(h3 > merged);
        Ok(())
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
    fn annotation_upsert_tombstone_oplog_and_wpm() -> Result<()> {
        let db_path = temp_db_path("ann_oplog");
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
        let local_hlc = db.upsert_annotation(&input)?;
        assert!(db.soft_delete_annotation("ann-1")?);
        assert!(!db.soft_delete_annotation("ann-1")?);

        // Stale remote upsert (older HLC) must be ignored by LWW
        let stale = OplogEntry {
            hlc: "000000000000001-000000-remote".to_string(),
            entity_type: OplogEntityType::Annotation,
            entity_id: "ann-1".to_string(),
            op_type: OplogOpType::Upsert,
            payload_json: serde_json::to_string(&input)?,
        };
        assert_eq!(db.apply_remote_oplog(&[stale])?, 0);

        // Newer remote upsert revives the annotation
        let future_hlc = format!("{}-000001-remote", now_unix_ms() + 5000);
        assert!(future_hlc > local_hlc);
        let newer = OplogEntry {
            hlc: future_hlc,
            entity_type: OplogEntityType::Annotation,
            entity_id: "ann-1".to_string(),
            op_type: OplogOpType::Upsert,
            payload_json: serde_json::to_string(&input)?,
        };
        assert_eq!(db.apply_remote_oplog(&[newer])?, 1);

        // Rolling WPM across 2 sessions: 500 words in 120 sec => 250 WPM
        db.record_reading_session("book-2", 1_000, 60, 260)?;
        db.record_reading_session("book-2", 2_000, 60, 240)?;
        let wpm = db.get_rolling_wpm(Some("book-2"), 5)?;
        assert!((wpm - 250.0).abs() < 0.1);

        cleanup_db(&db_path);
        Ok(())
    }
}
