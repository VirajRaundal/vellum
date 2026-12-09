use anyhow::{bail, Context, Result};
use clap::Parser;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vellum_core::backend::pdfium::get_pdfium;
use vellum_core::backend::pdfium_extract::extract_raw_page_from_pdfium;
use vellum_core::export::epub::{export_book_to_epub, EpubImagePolicy};
use vellum_core::model::{
    NormRect, OutlineEntry, ReflowConfig, SemanticBlock, SplitStrategyUsed,
};
use vellum_core::pipeline::chapters::{
    compile_chapters_and_manifest, AnnotatedBlock, BlockLayoutMeta, BookMetadataInput,
    ChapterSplitConfig, CompiledBook, ProfileHints,
};
use vellum_core::pipeline::reflow::{
    normalize_and_dehyphenate, profile_document, stitch_paragraphs, strip_headers_and_footers,
};
use vellum_core::pipeline::stage0::{process_raw_page, PageLines, Stage0Config};

/// Project Vellum Desktop PDF Reflow Harness & EPUB Validator
#[derive(Parser, Debug)]
#[command(name = "vellum-cli", version, about)]
struct Cli {
    /// Path to the local PDF book to process
    input_pdf: PathBuf,

    /// Output directory for canonical JSON bundle and exported EPUB
    #[arg(short, long)]
    out_dir: Option<PathBuf>,

    /// Export a standalone EPUB 3 archive
    #[arg(long, default_value_t = false)]
    epub: bool,

    /// Keep modern WebP images inside EPUB instead of universal PNG/JPEG transcoding
    #[arg(long, default_value_t = false)]
    modern_webp: bool,

    /// Disable multi-column gutter splitting (simulates Novel layout profile)
    #[arg(long, default_value_t = false)]
    single_column: bool,

    /// Disable Stage 2 running header & page-number stripping
    #[arg(long, default_value_t = false)]
    keep_headers: bool,

    /// Disable Stage 3 de-hyphenation (useful for A/B testing)
    #[arg(long, default_value_t = false)]
    no_dehyphen: bool,

    /// Simulate Reflow Studio crop rect as "x0,y0,x1,y1" in [0.0..1.0]
    #[arg(long)]
    crop: Option<String>,

    /// Paragraph vertical gap multiplier (default: 1.35)
    #[arg(long, default_value_t = 1.35)]
    gap_mult: f32,

    /// Optional newline-delimited word list (auto-detects /usr/share/dict/words)
    #[arg(long)]
    dict: Option<PathBuf>,

    /// Print the first N stitched blocks of a specific 1-based chapter to stdout
    #[arg(long, default_value_t = 0)]
    preview_blocks: usize,

    /// Chapter index (1-based) to preview when --preview-blocks is set
    #[arg(long, default_value_t = 1)]
    preview_chapter: usize,
}

struct StageTimings {
    open_and_outline: Duration,
    stage0_extract_and_group: Duration,
    stage1_profile: Duration,
    stage2_headers: Duration,
    stage3_dehyphen: Duration,
    stage4_stitch: Duration,
    stage5_chapters: Duration,
    disk_write: Duration,
    #[allow(dead_code)]
    epub_export: Option<Duration>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if !cli.input_pdf.exists() {
        bail!("PDF file not found: {}", cli.input_pdf.display());
    }

    let pdf_path_str = cli
        .input_pdf
        .to_str()
        .context("Input PDF path contains invalid UTF-8")?;

    let book_slug = cli
        .input_pdf
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("vellum_book")
        .to_string();

    let out_dir = cli
        .out_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from("vellum_out").join(&book_slug));
    fs::create_dir_all(out_dir.join("chapters"))?;

    let crop_rect = match &cli.crop {
        Some(raw) => parse_crop_rect(raw)?,
        None => NormRect::full_page(),
    };

    let dict = load_dictionary(cli.dict.as_deref())?;
    let total_start = Instant::now();

    // 1. Open PDFium, read metadata, outline, and render cover thumbnail
    let t0 = Instant::now();
    let pdfium = get_pdfium()?;
    let document = pdfium
        .load_pdf_from_file(pdf_path_str, None)
        .with_context(|| format!("PDFium failed to open {}", cli.input_pdf.display()))?;

    let total_pages = document.pages().len() as u32;
    let book_title = extract_pdf_title(&document).unwrap_or_else(|| book_slug.clone());
    let book_author = extract_pdf_author(&document);
    let outline = extract_pdf_outline(&document);
    let t_open_outline = t0.elapsed();

    render_cover_webp(&document, &out_dir.join("cover.webp")).ok();
    drop(document);

    // 2. Stage 0 — Page Extraction, Normalization, Columns & VisualLines
    let t_s0 = Instant::now();
    let stage0_cfg = Stage0Config {
        allow_multi_column: !cli.single_column,
        ..Stage0Config::default()
    };

    let mut page_lines: Vec<PageLines> = Vec::with_capacity(total_pages as usize);
    let mut raw_line_count: usize = 0;
    let mut multi_col_pages: u32 = 0;
    let mut low_text_pages: u32 = 0;

    for p in 0..total_pages {
        let raw_page = extract_raw_page_from_pdfium(pdf_path_str, p)
            .with_context(|| format!("Failed extracting page {p}"))?;

        let char_count: usize = raw_page
            .spans
            .iter()
            .map(|s| s.text.chars().filter(|c| !c.is_whitespace()).count())
            .sum();
        if char_count < 15 {
            low_text_pages += 1;
        }

        let processed = process_raw_page(raw_page, &stage0_cfg);
        if processed.lines.iter().any(|l| l.column_index > 0) {
            multi_col_pages += 1;
        }
        raw_line_count += processed.lines.len();
        page_lines.push(processed);
    }
    let stage0_dur = t_s0.elapsed();

    // 3. Stage 1 — Statistical Document Profiling
    let t_s1 = Instant::now();
    let profile = profile_document(&page_lines);
    let stage1_dur = t_s1.elapsed();

    // 4. Stage 2 — Header, Footer & Page-Number Stripping
    let reflow_cfg = ReflowConfig {
        crop_rect,
        strip_headers_footers: !cli.keep_headers,
        dehyphenate: !cli.no_dehyphen,
        paragraph_gap_multiplier: cli.gap_mult,
        ..ReflowConfig::default()
    };

    let t_s2 = Instant::now();
    let clean_lines = strip_headers_and_footers(&page_lines, &profile, &reflow_cfg);
    let stripped_lines = raw_line_count.saturating_sub(clean_lines.len());
    let stage2_dur = t_s2.elapsed();

    // 5. Stage 3 — Ligature Normalization & De-Hyphenation
    let t_s3 = Instant::now();
    let processed_lines = normalize_and_dehyphenate(clean_lines, &dict, reflow_cfg.dehyphenate);
    let rejoined_soft_hyphens = processed_lines.iter().filter(|l| l.join_without_space).count();
    let preserved_compounds = processed_lines.iter().filter(|l| l.keep_hyphen_no_space).count();
    let stage3_dur = t_s3.elapsed();

    // 6. Stage 4 — Drop-Cap Absorption & Weighted Paragraph Stitching
    let t_s4 = Instant::now();
    let stitched_blocks = stitch_paragraphs(processed_lines, &profile, &reflow_cfg);
    let stage4_dur = t_s4.elapsed();

    let annotated = annotate_blocks_for_stage5(stitched_blocks, &profile);

    // 7. Stage 5 — 3-Tier Chapter Splitting & Manifest Compilation
    let t_s5 = Instant::now();
    let book_meta = BookMetadataInput {
        book_id: uuid::Uuid::now_v7().to_string(),
        title: book_title.clone(),
        author: book_author.clone(),
        language: "en".to_string(),
        total_source_pages: total_pages,
    };
    let profile_hints = ProfileHints {
        body_font_pt: profile.body_font_pt,
        body_leading_norm: profile.body_leading_norm,
        page_center_x: 0.50,
    };

    let compiled: CompiledBook = compile_chapters_and_manifest(
        book_meta,
        annotated,
        &outline,
        &HashMap::new(),
        &profile_hints,
        &ChapterSplitConfig::default(),
    );
    let stage5_dur = t_s5.elapsed();
    let disk_dur: Duration;
    let epub_dur: Option<Duration>;
    let epub_info: Option<(PathBuf, u64)>;

    // 8. Emit Canonical Bundle to Disk
    let t_disk = Instant::now();
    for ch in &compiled.chapters {
        let ch_path = out_dir
            .join("chapters")
            .join(format!("ch_{:04}.json.zst", ch.chapter_index + 1));
        let json_bytes = serde_json::to_vec(ch)?;
        let compressed = zstd::encode_all(json_bytes.as_slice(), 6)?;
        fs::write(ch_path, compressed)?;
    }
    fs::write(
        out_dir.join("manifest.json"),
        serde_json::to_string_pretty(&compiled.manifest)?,
    )?;
    disk_dur = t_disk.elapsed();

    if cli.epub {
        let t_epub = Instant::now();
        let policy = if cli.modern_webp {
            EpubImagePolicy::ModernWebp
        } else {
            EpubImagePolicy::UniversalCompatible
        };
        let epub_path = out_dir.join(format!("{book_slug}.epub"));
        export_book_to_epub(&out_dir, &epub_path, policy)?;
        let size_bytes = fs::metadata(&epub_path)?.len();
        epub_dur = Some(t_epub.elapsed());
        epub_info = Some((epub_path, size_bytes));
    } else {
        epub_dur = None;
        epub_info = None;
    }

    let timings = StageTimings {
        open_and_outline: t_open_outline,
        stage0_extract_and_group: stage0_dur,
        stage1_profile: stage1_dur,
        stage2_headers: stage2_dur,
        stage3_dehyphen: stage3_dur,
        stage4_stitch: stage4_dur,
        stage5_chapters: stage5_dur,
        disk_write: disk_dur,
        epub_export: epub_dur,
    };

    print_report(
        &cli.input_pdf,
        &compiled,
        &profile,
        &timings,
        total_start.elapsed(),
        raw_line_count,
        stripped_lines,
        rejoined_soft_hyphens,
        preserved_compounds,
        multi_col_pages,
        low_text_pages,
        outline.len(),
        epub_info.as_ref(),
    );

    if cli.preview_blocks > 0 {
        print_chapter_preview(&compiled, cli.preview_chapter, cli.preview_blocks);
    }

    Ok(())
}

fn parse_crop_rect(raw: &str) -> Result<NormRect> {
    let parts: Vec<f32> = raw
        .split(',')
        .map(|s| s.trim().parse::<f32>())
        .collect::<std::result::Result<_, _>>()
        .context("Crop rect must be four floats: x0,y0,x1,y1")?;
    if parts.len() != 4 {
        bail!(
            "Expected 4 comma-separated floats for --crop (got {})",
            parts.len()
        );
    }
    Ok(NormRect::new_clamped(parts[0], parts[1], parts[2], parts[3]))
}

fn load_dictionary(path: Option<&Path>) -> Result<HashSet<String>> {
    let mut set = HashSet::new();
    let candidate = path.map(PathBuf::from).or_else(|| {
        let sys_dict = PathBuf::from("/usr/share/dict/words");
        sys_dict.exists().then_some(sys_dict)
    });
    if let Some(dict_path) = candidate {
        let content = fs::read_to_string(&dict_path)?;
        for line in content.lines() {
            let w = line.trim().to_lowercase();
            if w.len() >= 2 {
                set.insert(w);
            }
        }
    }
    Ok(set)
}

fn extract_pdf_title(doc: &pdfium_render::prelude::PdfDocument) -> Option<String> {
    doc.metadata()
        .get(pdfium_render::prelude::PdfDocumentMetadataTagType::Title)
        .map(|t| t.value().trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_pdf_author(doc: &pdfium_render::prelude::PdfDocument) -> Option<String> {
    doc.metadata()
        .get(pdfium_render::prelude::PdfDocumentMetadataTagType::Author)
        .map(|t| t.value().trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_pdf_outline(doc: &pdfium_render::prelude::PdfDocument) -> Vec<OutlineEntry> {
    let mut entries = Vec::new();
    for bm in doc.bookmarks().iter() {
        let title = bm.title().unwrap_or_default().trim().to_string();
        if title.is_empty() {
            continue;
        }
        if let Some(dest) = bm.destination() {
            if let Ok(page_idx) = dest.page_index() {
                entries.push(OutlineEntry {
                    title,
                    level: 1,
                    page_index: page_idx as u32,
                    dest_y_norm: None,
                });
            }
        }
    }
    entries
}

fn render_cover_webp(doc: &pdfium_render::prelude::PdfDocument, out_path: &Path) -> Result<()> {
    let page0 = doc.pages().get(0)?;
    let cfg = pdfium_render::prelude::PdfRenderConfig::new().set_target_width(600);
    let img = page0.render_with_config(&cfg)?.as_image()?;
    img.save_with_format(out_path, image::ImageFormat::WebP)?;
    Ok(())
}

fn annotate_blocks_for_stage5(
    blocks: Vec<SemanticBlock>,
    profile: &vellum_core::pipeline::reflow::DocumentProfile,
) -> Vec<AnnotatedBlock> {
    let len = blocks.len();
    (0..len)
        .map(|i| {
            let cur = &blocks[i];
            let cur_a = cur.source_map().first();
            let prev_a = if i > 0 {
                blocks[i - 1].source_map().last()
            } else {
                None
            };
            let next_a = if i + 1 < len {
                blocks[i + 1].source_map().first()
            } else {
                None
            };

            let starts_new_page = match (prev_a, cur_a) {
                (None, _) => true,
                (Some(p), Some(c)) => c.page != p.page,
                _ => false,
            };
            let gap_above_norm = match (prev_a, cur_a) {
                (Some(p), Some(c)) if p.page == c.page => (c.rect.y0 - p.rect.y1).max(0.0),
                _ => profile.body_leading_norm * 3.0,
            };
            let gap_below_norm = match (cur.source_map().last(), next_a) {
                (Some(c), Some(n)) if c.page == n.page => (n.rect.y0 - c.rect.y1).max(0.0),
                _ => profile.body_leading_norm * 2.0,
            };
            let (dominant_font_pt, is_bold) = match cur {
                SemanticBlock::Heading { .. } => (profile.body_font_pt * 1.45, true),
                _ => (profile.body_font_pt, false),
            };
            AnnotatedBlock {
                block: cur.clone(),
                meta: BlockLayoutMeta {
                    dominant_font_pt,
                    is_bold,
                    line_count: ((cur.text().len() / 65) + 1).min(100) as u16,
                    starts_new_page,
                    gap_above_norm,
                    gap_below_norm,
                },
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn print_report(
    pdf_path: &Path,
    compiled: &CompiledBook,
    profile: &vellum_core::pipeline::reflow::DocumentProfile,
    timings: &StageTimings,
    total_wall: Duration,
    raw_lines: usize,
    stripped_lines: usize,
    rejoined_hyphens: usize,
    kept_compounds: usize,
    multi_col_pages: u32,
    low_text_pages: u32,
    outline_entries: usize,
    epub_info: Option<&(PathBuf, u64)>,
) {
    let m = &compiled.manifest;
    let total_blocks: usize = compiled.chapters.iter().map(|c| c.blocks.len()).sum();
    let strategy_str = match m.strategy_used {
        SplitStrategyUsed::Tier1PdfOutline => "Tier 1 (Embedded PDF Outline)",
        SplitStrategyUsed::Tier2TypographicHeadings => "Tier 2 (Typographic Heading Scoring)",
        SplitStrategyUsed::Tier3MonolithicChunks => "Tier 3 (Synthetic ~5k Word Chunks)",
    };

    println!("\n======================================================================");
    println!("  PROJECT VELLUM — REFLOW BENCHMARK & DIAGNOSTIC REPORT");
    println!("======================================================================");
    println!("  File         : {}", pdf_path.display());
    println!(
        "  Title/Author : {} — {}",
        m.title,
        m.author.as_deref().unwrap_or("Unknown")
    );
    println!(
        "  Scale        : {} pages | {} words | {} blocks | {} chapters",
        m.total_source_pages,
        m.total_words,
        total_blocks,
        m.chapters.len()
    );
    println!(
        "  TOC Strategy : {} ({} raw PDF bookmarks)",
        strategy_str, outline_entries
    );
    println!(
        "  Body Font    : {:.1} pt | Leading: {:.4} norm | Indent: {}",
        profile.body_font_pt, profile.body_leading_norm, profile.uses_first_line_indent
    );
    println!(
        "  Cleanup      : {}/{} edge lines stripped | {} soft-hyphens | {} compounds",
        stripped_lines, raw_lines, rejoined_hyphens, kept_compounds
    );
    println!(
        "  Layout Flags : {} multi-col pages | {} low-text/scan pages",
        multi_col_pages, low_text_pages
    );
    let reflow_only = timings.open_and_outline
        + timings.stage0_extract_and_group
        + timings.stage1_profile
        + timings.stage2_headers
        + timings.stage3_dehyphen
        + timings.stage4_stitch
        + timings.stage5_chapters;
    println!(
        "  Latency      : Core Reflow {:.1} ms | Disk {:.1} ms | Total Wall {:.1} ms",
        ms(reflow_only),
        ms(timings.disk_write),
        ms(total_wall)
    );
    if let (Some((path, size_bytes)), Some(ed)) = (epub_info, timings.epub_export) {
        println!(
            "  EPUB Path    : {} ({:.1} KB in {:.1} ms)",
            path.display(),
            *size_bytes as f64 / 1024.0,
            ms(ed)
        );
    }
    println!("======================================================================\n");
}

fn print_chapter_preview(compiled: &CompiledBook, one_based_ch: usize, max_blocks: usize) {
    let Some(ch) = compiled.chapters.get(one_based_ch.saturating_sub(1)) else {
        return;
    };
    println!("--- PREVIEW: Chapter {} ({}) ---", one_based_ch, ch.title);
    for blk in ch.blocks.iter().take(max_blocks) {
        println!("[#{}] {}\n", blk.id(), blk.text());
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
