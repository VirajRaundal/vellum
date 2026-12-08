# Project Vellum — Engineering Invariants

- **Architecture:** 100% offline, air-gapped Android + iOS PDF-to-reflow book reader built with Flutter (Dart, Impeller, Riverpod) and a compiled Rust core (`vellum_core`) bridged via `flutter_rust_bridge` v2.
- **Zero Network Guarantee:** NEVER declare `android.permission.INTERNET` in `AndroidManifest.xml` and NEVER add cloud sync, analytics, or network-dependent SDKs (use bundled ML Kit on Android, never Play Services ML Kit).
- **No WebViews:** NEVER use a WebView to render book text. Chapters render natively via Flutter `TextPainter` + `CustomPainter` with per-chapter pagination and a 5-page `TextPainter` LRU pool.
- **Immutable Anchors:** NEVER store reading progress or highlights as page numbers. Every anchor uses `(chapter_index, block_id, utf16_offset)` plus origin PDF `SourceAnchor(page, NormRect)` in top-left `[0.0, 1.0]` normalized space.
- **UTF-16 Span Offsets:** All `InlineSpan.start` and `InlineSpan.end` offsets emitted by Rust MUST be UTF-16 code unit offsets so Dart slices strings in O(1).
- **Single SQLite Owner:** SQLite is owned exclusively by Rust (`rusqlite` bundled with FTS5 in WAL mode). NEVER add `sqflite` or `drift` to Flutter.
- **Verification Gate:** Every task MUST run its verification commands in the terminal and resolve all compiler/test errors before reporting completion.
