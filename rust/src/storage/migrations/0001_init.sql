CREATE TABLE device_meta (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    device_id       TEXT NOT NULL,
    last_hlc        TEXT NOT NULL
);

CREATE TABLE books (
    book_id             TEXT PRIMARY KEY,
    content_sha256      TEXT NOT NULL UNIQUE,
    title               TEXT NOT NULL,
    author              TEXT,
    language            TEXT NOT NULL DEFAULT 'en',
    total_source_pages  INTEGER NOT NULL,
    total_chapters      INTEGER NOT NULL,
    total_words         INTEGER NOT NULL,
    cover_rel_path      TEXT,
    source_pdf_archived INTEGER NOT NULL DEFAULT 0,
    reflow_config_json  TEXT NOT NULL,
    reflow_revision     INTEGER NOT NULL DEFAULT 1,
    imported_at_ms      INTEGER NOT NULL,
    last_opened_at_ms   INTEGER,
    updated_at_hlc      TEXT NOT NULL,
    deleted_at_hlc      TEXT
) WITHOUT ROWID;

CREATE INDEX idx_books_recent
    ON books(last_opened_at_ms DESC)
    WHERE deleted_at_hlc IS NULL;

CREATE TABLE tags (
    tag_id          TEXT PRIMARY KEY,
    name            TEXT NOT NULL COLLATE NOCASE UNIQUE,
    color_hex       TEXT,
    sort_order      INTEGER,
    updated_at_hlc  TEXT NOT NULL,
    deleted_at_hlc  TEXT
) WITHOUT ROWID;

CREATE TABLE book_tags (
    book_id         TEXT NOT NULL REFERENCES books(book_id) ON DELETE CASCADE,
    tag_id          TEXT NOT NULL REFERENCES tags(tag_id) ON DELETE CASCADE,
    updated_at_hlc  TEXT NOT NULL,
    deleted_at_hlc  TEXT,
    PRIMARY KEY (book_id, tag_id)
) WITHOUT ROWID;

CREATE TABLE reading_anchors (
    book_id             TEXT PRIMARY KEY REFERENCES books(book_id) ON DELETE CASCADE,
    chapter_index       INTEGER NOT NULL,
    block_id            INTEGER NOT NULL,
    utf16_offset        INTEGER NOT NULL,
    progress_ratio      REAL NOT NULL CHECK (progress_ratio >= 0.0 AND progress_ratio <= 1.0),
    furthest_ratio      REAL NOT NULL DEFAULT 0.0,
    source_anchor_json  TEXT,
    updated_at_hlc      TEXT NOT NULL,
    updated_by_device   TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE annotations (
    annotation_id       TEXT PRIMARY KEY,
    book_id             TEXT NOT NULL REFERENCES books(book_id) ON DELETE CASCADE,
    kind                TEXT NOT NULL CHECK (kind IN ('highlight', 'bookmark')),
    chapter_index       INTEGER NOT NULL,
    start_block_id      INTEGER NOT NULL,
    start_utf16         INTEGER NOT NULL,
    end_block_id        INTEGER NOT NULL,
    end_utf16           INTEGER NOT NULL,
    quoted_text         TEXT NOT NULL,
    note_markdown       TEXT,
    color_token         TEXT NOT NULL DEFAULT 'amber',
    source_anchors_json TEXT NOT NULL,
    created_at_ms       INTEGER NOT NULL,
    updated_at_hlc      TEXT NOT NULL,
    deleted_at_hlc      TEXT
) WITHOUT ROWID;

CREATE INDEX idx_annotations_chapter
    ON annotations(book_id, chapter_index, start_block_id)
    WHERE deleted_at_hlc IS NULL;

CREATE TABLE reading_sessions (
    session_id      TEXT PRIMARY KEY,
    book_id         TEXT NOT NULL REFERENCES books(book_id) ON DELETE CASCADE,
    started_at_ms   INTEGER NOT NULL,
    duration_sec    INTEGER NOT NULL,
    words_read      INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX idx_sessions_book_recent
    ON reading_sessions(book_id, started_at_ms DESC);

CREATE TABLE sync_oplog (
    hlc             TEXT PRIMARY KEY,
    entity_type     TEXT NOT NULL CHECK (entity_type IN ('book', 'tag', 'book_tag', 'anchor', 'annotation')),
    entity_id       TEXT NOT NULL,
    op_type         TEXT NOT NULL CHECK (op_type IN ('upsert', 'delete')),
    payload_json    TEXT NOT NULL
) WITHOUT ROWID;

CREATE INDEX idx_oplog_entity ON sync_oplog(entity_type, entity_id);

DROP TABLE IF EXISTS blocks_fts;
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
);
