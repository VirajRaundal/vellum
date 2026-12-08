---
trigger: glob
globs: "rust/**/*.rs, rust/Cargo.toml"
description: "Rust engine coding conventions, PDFium FFI safety, and performance budgets for vellum_core."
---

- Isolate PDFium behind the `PdfBackend` trait and guard access via `OnceLock<Pdfium>` with `pdfium-render` feature `thread_safe`.
- Keep pure reflow stages (Stage 0 geometry grouping, Stage 0.5 classifiers, Stage 1–5 heuristics) deterministic and unit-testable without requiring PDFium binaries.
- Persist extracted `RawPage` geometry once in zstd-compressed `raw_geometry.rkyv` (deserialized via 16-byte `AlignedVec` for ARM64 safety).
- Write chapter files atomically via temp staging + rename, writing `manifest.json` strictly last.
- Keep desktop binaries (`vellum-cli`, `build-dict`) behind optional Cargo features (`cli`, `dict-builder`) so mobile Cargokit builds ignore them.
