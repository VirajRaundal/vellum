use crate::model::{
    BookManifest, ChapterDoc, ChapterMeta, FootnotePayload, OutlineEntry, ReflowConfig,
    SemanticBlock, SplitStrategyUsed, TocNode,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct BlockLayoutMeta {
    pub dominant_font_pt: f32,
    pub is_bold: bool,
    pub line_count: u16,
    pub starts_new_page: bool,
    pub gap_above_norm: f32,
    pub gap_below_norm: f32,
}

#[derive(Debug, Clone)]
pub struct AnnotatedBlock {
    pub block: SemanticBlock,
    pub meta: BlockLayoutMeta,
}

#[derive(Debug, Clone)]
pub struct ProfileHints {
    pub body_font_pt: f32,
    pub body_leading_norm: f32,
    pub page_center_x: f32,
}

#[derive(Debug, Clone)]
pub struct ChapterSplitConfig {
    pub min_chapter_words: u32,
    pub target_chunk_words: u32,
    pub max_chapter_words: u32,
}

impl Default for ChapterSplitConfig {
    fn default() -> Self {
        Self {
            min_chapter_words: 150,
            target_chunk_words: 5_000,
            max_chapter_words: 12_000,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BookMetadataInput {
    pub book_id: String,
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    pub total_source_pages: u32,
}

#[derive(Debug, Clone)]
pub struct CompiledBook {
    pub manifest: BookManifest,
    pub chapters: Vec<ChapterDoc>,
}

#[derive(Debug, Clone)]
struct HeadingMarker {
    block_idx: usize,
    title: String,
    level: u8,
    starts_chapter: bool,
}

pub fn compile_chapters_and_manifest(
    meta: BookMetadataInput,
    mut annotated: Vec<AnnotatedBlock>,
    outline: &[OutlineEntry],
    all_footnotes: &HashMap<String, FootnotePayload>,
    profile: &ProfileHints,
    config: &ChapterSplitConfig,
) -> CompiledBook {
    if annotated.is_empty() {
        let placeholder = ChapterDoc {
            chapter_index: 0,
            title: meta.title.clone(),
            word_count: 0,
            blocks: vec![SemanticBlock::Paragraph {
                id: 1,
                text: "Preparing readable text for this PDF...\n\nIf this PDF is scanned, vector-outlined, or copy-protected, offline text recognition will extract readable pages automatically in the background. You can also two-finger tap anywhere to open X-Ray Source Peek and view the original PDF pages immediately.".to_string(),
                spans: Vec::new(),
                indent: false,
                source_map: Vec::new(),
            }],
            footnotes: HashMap::new(),
        };
        return CompiledBook {
            manifest: BookManifest {
                schema_version: 1,
                book_id: meta.book_id,
                title: meta.title,
                author: meta.author,
                language: meta.language,
                total_source_pages: meta.total_source_pages,
                total_words: 0,
                strategy_used: SplitStrategyUsed::Tier3MonolithicChunks,
                reflow_config: ReflowConfig::default(),
                toc: Vec::new(),
                chapters: vec![ChapterMeta {
                    chapter_index: 0,
                    title: "Preparing Book".to_string(),
                    word_count: 0,
                    start_source_page: 0,
                    file_name: "ch_0001.json.zst".to_string(),
                }],
            },
            chapters: vec![placeholder],
        };
    }

    let (strategy_used, mut markers) =
        if let Some(t1) = try_tier1_pdf_outline(outline, &annotated, meta.total_source_pages) {
            (SplitStrategyUsed::Tier1PdfOutline, t1)
        } else {
            let t2 = run_tier2_heading_detector(&annotated, profile);
            if t2.iter().any(|m| m.starts_chapter) {
                (SplitStrategyUsed::Tier2TypographicHeadings, t2)
            } else {
                (SplitStrategyUsed::Tier3MonolithicChunks, Vec::new())
            }
        };

    for m in &markers {
        if let Some(ab) = annotated.get_mut(m.block_idx) {
            ab.block.promote_to_heading(m.level);
        }
    }

    let blocks: Vec<SemanticBlock> = annotated.into_iter().map(|a| a.block).collect();
    let mut raw_slices = if strategy_used == SplitStrategyUsed::Tier3MonolithicChunks {
        slice_monolithic_chunks(&blocks, config.target_chunk_words)
    } else {
        slice_by_markers(&blocks, &markers)
    };

    raw_slices = merge_short_divider_slices(raw_slices, config.min_chapter_words);
    raw_slices = enforce_max_chapter_ceiling(
        raw_slices,
        &blocks,
        config.max_chapter_words,
        config.target_chunk_words,
    );

    let mut block_location_map: HashMap<usize, (u32, u32)> = HashMap::new();
    let mut chapters = Vec::with_capacity(raw_slices.len());
    let mut chapter_metas = Vec::with_capacity(raw_slices.len());
    let mut total_words: u32 = 0;

    for (ch_i, slice) in raw_slices.into_iter().enumerate() {
        let chapter_index = ch_i as u32;
        let mut ch_blocks = Vec::with_capacity(slice.block_indices.len());
        let mut ch_footnotes = HashMap::new();
        let mut ch_words: u32 = 0;
        let mut start_source_page = slice.start_source_page;

        for (local_i, orig_idx) in slice.block_indices.into_iter().enumerate() {
            let local_id = (local_i + 1) as u32;
            let mut blk = blocks[orig_idx].clone();
            blk.set_id(local_id);

            if start_source_page == 0 {
                if let Some(p) = blk.first_source_page() {
                    start_source_page = p;
                }
            }
            for fid in blk.referenced_footnote_ids() {
                if let Some(payload) = all_footnotes.get(fid) {
                    ch_footnotes.insert(fid.to_string(), payload.clone());
                }
            }

            ch_words += blk.word_count();
            block_location_map.insert(orig_idx, (chapter_index, local_id));
            ch_blocks.push(blk);
        }

        total_words += ch_words;
        chapter_metas.push(ChapterMeta {
            chapter_index,
            title: slice.title.clone(),
            word_count: ch_words,
            start_source_page,
            file_name: format!("chapters/ch_{:04}.json.zst", chapter_index + 1),
        });
        chapters.push(ChapterDoc {
            chapter_index,
            title: slice.title,
            word_count: ch_words,
            blocks: ch_blocks,
            footnotes: ch_footnotes,
        });
    }

    let toc = if markers.is_empty() {
        chapter_metas
            .iter()
            .map(|cm| TocNode {
                title: cm.title.clone(),
                level: 1,
                chapter_index: cm.chapter_index,
                target_block_id: 1,
                children: Vec::new(),
            })
            .collect()
    } else {
        markers.sort_by_key(|m| m.block_idx);
        build_toc_tree(&markers, &block_location_map)
    };

    CompiledBook {
        manifest: BookManifest {
            schema_version: 1,
            book_id: meta.book_id,
            title: meta.title,
            author: meta.author,
            language: meta.language,
            total_source_pages: meta.total_source_pages,
            total_words,
            strategy_used,
            reflow_config: ReflowConfig::default(),
            toc,
            chapters: chapter_metas,
        },
        chapters,
    }
}

fn try_tier1_pdf_outline(
    outline: &[OutlineEntry],
    annotated: &[AnnotatedBlock],
    total_source_pages: u32,
) -> Option<Vec<HeadingMarker>> {
    let valid: Vec<&OutlineEntry> = outline
        .iter()
        .filter(|e| !e.title.trim().is_empty() && e.page_index < total_source_pages.max(1))
        .collect();
    if valid.len() < 2 {
        return None;
    }

    let distinct_pages: HashSet<u32> = valid.iter().map(|e| e.page_index).collect();
    if distinct_pages.len() < 2 {
        return None;
    }

    let min_p = *distinct_pages.iter().min().unwrap();
    let max_p = *distinct_pages.iter().max().unwrap();
    if ((max_p - min_p) as f32 / total_source_pages.max(1) as f32) < 0.50 {
        return None;
    }

    let min_level = valid.iter().map(|e| e.level).min().unwrap_or(1);
    let l1_cnt = valid.iter().filter(|e| e.level == min_level).count();
    let l2_cnt = valid.iter().filter(|e| e.level == min_level + 1).count();
    let split_max_level = if l1_cnt <= 3 && l2_cnt >= 3 {
        min_level + 1
    } else {
        min_level
    };

    let mut markers: Vec<HeadingMarker> = Vec::new();
    let mut min_block_idx = 0usize;

    for entry in valid {
        if let Some(matched) = find_best_block_for_outline(entry, annotated, min_block_idx) {
            if markers.last().is_some_and(|m| m.block_idx == matched) {
                continue;
            }
            let norm_level = (entry.level.saturating_sub(min_level) + 1).clamp(1, 3);
            markers.push(HeadingMarker {
                block_idx: matched,
                title: entry.title.trim().to_string(),
                level: norm_level,
                starts_chapter: entry.level <= split_max_level,
            });
            min_block_idx = matched + 1;
        }
    }

    if markers.iter().filter(|m| m.starts_chapter).count() >= 2 {
        Some(markers)
    } else {
        None
    }
}

fn find_best_block_for_outline(
    entry: &OutlineEntry,
    annotated: &[AnnotatedBlock],
    min_block_idx: usize,
) -> Option<usize> {
    let target_norm = normalize_title_tokens(&entry.title);
    let mut best: Option<(usize, f32)> = None;

    for (idx, ab) in annotated.iter().enumerate().skip(min_block_idx) {
        let Some(blk_page) = ab.block.first_source_page() else {
            continue;
        };
        if blk_page > entry.page_index + 1 {
            break;
        }
        if blk_page + 1 < entry.page_index {
            continue;
        }

        let mut score = if blk_page == entry.page_index {
            0.50
        } else {
            0.10
        };
        let blk_norm = normalize_title_tokens(ab.block.text());
        score += token_similarity(&target_norm, &blk_norm) * 1.50;

        if let (Some(dest_y), Some(anc)) = (entry.dest_y_norm, ab.block.source_map().first()) {
            score += (1.0 - (anc.rect.y0 - dest_y).abs().min(1.0)) * 0.60;
        }
        if matches!(ab.block, SemanticBlock::Heading { .. }) {
            score += 0.35;
        } else if ab.block.text().len() <= 120 {
            score += 0.15;
        }

        if best.is_none_or(|(_, s)| score > s) {
            best = Some((idx, score));
        }
    }
    best.map(|(idx, _)| idx)
}

fn normalize_title_tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase())
        .collect()
}

fn token_similarity(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let sa: HashSet<&str> = a.iter().map(String::as_str).collect();
    let sb: HashSet<&str> = b.iter().map(String::as_str).collect();
    let jaccard = sa.intersection(&sb).count() as f32 / sa.union(&sb).count().max(1) as f32;
    let ja = a.join(" ");
    let jb = b.join(" ");
    let boost = if jb.contains(&ja) || ja.contains(&jb) {
        0.35
    } else {
        0.0
    };
    (jaccard + boost).min(1.0)
}

struct ScoredHeadingCandidate {
    block_idx: usize,
    title: String,
    font_pt: f32,
    score: f32,
}

fn run_tier2_heading_detector(
    annotated: &[AnnotatedBlock],
    profile: &ProfileHints,
) -> Vec<HeadingMarker> {
    let mut candidates = Vec::new();
    for (idx, ab) in annotated.iter().enumerate() {
        if matches!(
            ab.block,
            SemanticBlock::CodeBlock { .. } | SemanticBlock::SceneBreak { .. }
        ) {
            continue;
        }
        let trimmed = ab.block.text().trim();
        if trimmed.is_empty() || trimmed.len() > 120 || ab.meta.line_count > 3 {
            continue;
        }

        let mut score = 0.0f32;
        let ratio = ab.meta.dominant_font_pt / profile.body_font_pt.max(1.0);
        if ratio >= 1.60 {
            score += 0.90;
        } else if ratio >= 1.28 {
            score += 0.60;
        }

        let top_halo =
            ab.meta.starts_new_page || ab.meta.gap_above_norm >= profile.body_leading_norm * 2.5;
        let bot_halo = ab.meta.gap_below_norm >= profile.body_leading_norm * 1.5;
        if top_halo && bot_halo {
            score += 0.40;
        }

        let (centered, top_third) = ab
            .block
            .source_map()
            .first()
            .map(|a| {
                (
                    (a.rect.x_center() - profile.page_center_x).abs() <= 0.05,
                    a.rect.y0 <= 0.35,
                )
            })
            .unwrap_or((false, false));

        if matches_structural_heading_pattern(trimmed, centered && top_third) {
            score += 0.70;
        }
        if ab.meta.is_bold || is_mostly_uppercase(trimmed) {
            score += 0.25;
        }
        if centered {
            score += 0.20;
        }

        let bad_end = trimmed
            .chars()
            .last()
            .is_some_and(|c| matches!(c, ',' | ';' | '—'));
        let bad_start = trimmed.chars().next().is_some_and(|c| c.is_lowercase());
        if bad_end || bad_start {
            score -= 0.80;
        }

        if score >= 1.0 {
            candidates.push(ScoredHeadingCandidate {
                block_idx: idx,
                title: trimmed.to_string(),
                font_pt: ab.meta.dominant_font_pt,
                score,
            });
        }
    }

    if candidates.is_empty() {
        return Vec::new();
    }

    let mut sizes: Vec<f32> = candidates.iter().map(|c| c.font_pt).collect();
    sizes.sort_by(|a, b| b.total_cmp(a));
    let mut centers: Vec<f32> = Vec::new();
    for sz in sizes {
        if centers.last().is_none_or(|&p| (p - sz).abs() > 1.0) {
            centers.push(sz);
        }
    }

    candidates
        .into_iter()
        .map(|c| {
            let level = centers
                .iter()
                .position(|&ctr| (ctr - c.font_pt).abs() <= 1.0)
                .map(|i| (i as u8 + 1).clamp(1, 3))
                .unwrap_or(1);
            HeadingMarker {
                block_idx: c.block_idx,
                title: c.title,
                level,
                starts_chapter: level == 1 || (level == 2 && c.score >= 1.55),
            }
        })
        .collect()
}

fn matches_structural_heading_pattern(trimmed: &str, centered_top: bool) -> bool {
    let lower = trimmed.to_lowercase();
    const WORDS: &[&str] = &[
        "chapter",
        "part",
        "book",
        "section",
        "prologue",
        "epilogue",
        "preface",
        "introduction",
        "foreword",
        "afterword",
        "appendix",
        "conclusion",
        "acknowledgments",
        "acknowledgements",
    ];
    for w in WORDS {
        if lower == *w {
            return true;
        }
        if let Some(rest) = lower.strip_prefix(w) {
            if rest
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || matches!(c, ':' | '.' | '-' | '—'))
            {
                return true;
            }
        }
    }
    if centered_top && trimmed.len() <= 8 {
        let s = trimmed.trim_matches(|c: char| matches!(c, '.' | '-' | '—' | ' '));
        let arabic = !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        let roman = !s.is_empty()
            && s.chars()
                .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M'));
        if arabic || roman {
            return true;
        }
    }
    false
}

fn is_mostly_uppercase(s: &str) -> bool {
    let (mut alpha, mut upper) = (0usize, 0usize);
    for ch in s.chars() {
        if ch.is_alphabetic() {
            alpha += 1;
            if ch.is_uppercase() {
                upper += 1;
            }
        }
    }
    alpha >= 3 && upper * 10 >= alpha * 8
}

#[derive(Debug, Clone)]
struct RawChapterSlice {
    title: String,
    block_indices: Vec<usize>,
    word_count: u32,
    start_source_page: u32,
}

fn slice_by_markers(blocks: &[SemanticBlock], markers: &[HeadingMarker]) -> Vec<RawChapterSlice> {
    let splits: Vec<&HeadingMarker> = markers.iter().filter(|m| m.starts_chapter).collect();
    if splits.is_empty() {
        return slice_monolithic_chunks(blocks, 5_000);
    }

    let mut slices = Vec::new();
    if splits[0].block_idx > 0 {
        slices.push(make_slice(
            "Front Matter".into(),
            (0..splits[0].block_idx).collect(),
            blocks,
        ));
    }
    for (i, m) in splits.iter().enumerate() {
        let end = splits.get(i + 1).map(|n| n.block_idx).unwrap_or(blocks.len());
        if m.block_idx < end {
            slices.push(make_slice(
                m.title.clone(),
                (m.block_idx..end).collect(),
                blocks,
            ));
        }
    }
    slices
}

fn merge_short_divider_slices(
    mut slices: Vec<RawChapterSlice>,
    min_words: u32,
) -> Vec<RawChapterSlice> {
    if slices.len() <= 1 || min_words == 0 {
        return slices;
    }
    let mut merged: Vec<RawChapterSlice> = Vec::with_capacity(slices.len());
    let mut pending_idx = Vec::new();
    let mut pending_words = 0u32;
    let total = slices.len();

    for (i, mut slice) in slices.drain(..).enumerate() {
        if !pending_idx.is_empty() {
            let mut combined = std::mem::take(&mut pending_idx);
            combined.extend(slice.block_indices);
            slice.block_indices = combined;
            slice.word_count += pending_words;
            pending_words = 0;
        }
        if slice.word_count < min_words {
            if i + 1 < total {
                pending_idx.extend(slice.block_indices);
                pending_words += slice.word_count;
            } else if let Some(prev) = merged.last_mut() {
                prev.block_indices.extend(slice.block_indices);
                prev.word_count += slice.word_count;
            } else {
                merged.push(slice);
            }
        } else {
            merged.push(slice);
        }
    }
    merged
}

fn slice_monolithic_chunks(blocks: &[SemanticBlock], target_words: u32) -> Vec<RawChapterSlice> {
    let target = target_words.max(1);
    let mut slices = Vec::new();
    let mut cur = Vec::new();
    let mut cur_w = 0u32;

    for (idx, blk) in blocks.iter().enumerate() {
        let w = blk.word_count();
        if !cur.is_empty() && cur_w + w > target && cur_w >= (target * 7) / 10 {
            slices.push(make_slice(
                format!("Section {}", slices.len() + 1),
                std::mem::take(&mut cur),
                blocks,
            ));
            cur_w = 0;
        }
        cur.push(idx);
        cur_w += w;
    }
    if !cur.is_empty() {
        slices.push(make_slice(
            format!("Section {}", slices.len() + 1),
            cur,
            blocks,
        ));
    }
    slices
}

fn enforce_max_chapter_ceiling(
    slices: Vec<RawChapterSlice>,
    blocks: &[SemanticBlock],
    max_chapter_words: u32,
    target_chunk_words: u32,
) -> Vec<RawChapterSlice> {
    let mut out = Vec::with_capacity(slices.len());
    for slice in slices {
        if slice.word_count <= max_chapter_words || slice.block_indices.len() <= 2 {
            out.push(slice);
            continue;
        }
        let num_parts = ((slice.word_count as f32 / target_chunk_words.max(1) as f32).ceil()
            as u32)
            .max(2);
        let per_part = (slice.word_count / num_parts).max(1);
        let mut part_num = 1u32;
        let mut cur = Vec::new();
        let mut cur_w = 0u32;

        for blk_idx in slice.block_indices {
            let w = blocks[blk_idx].word_count();
            if !cur.is_empty() && cur_w + w > per_part && part_num < num_parts {
                let title = if part_num == 1 {
                    slice.title.clone()
                } else {
                    format!("{} (Part {})", slice.title, part_num)
                };
                out.push(make_slice(title, std::mem::take(&mut cur), blocks));
                part_num += 1;
                cur_w = 0;
            }
            cur.push(blk_idx);
            cur_w += w;
        }
        if !cur.is_empty() {
            out.push(make_slice(
                format!("{} (Part {})", slice.title, part_num),
                cur,
                blocks,
            ));
        }
    }
    out
}

fn make_slice(
    title: String,
    block_indices: Vec<usize>,
    blocks: &[SemanticBlock],
) -> RawChapterSlice {
    let word_count = block_indices.iter().map(|&i| blocks[i].word_count()).sum();
    let start_source_page = block_indices
        .iter()
        .find_map(|&i| blocks[i].first_source_page())
        .unwrap_or(0);
    RawChapterSlice {
        title,
        block_indices,
        word_count,
        start_source_page,
    }
}

fn build_toc_tree(
    markers: &[HeadingMarker],
    loc_map: &HashMap<usize, (u32, u32)>,
) -> Vec<TocNode> {
    let mut roots = Vec::new();
    for m in markers {
        let Some(&(chapter_index, target_block_id)) = loc_map.get(&m.block_idx) else {
            continue;
        };
        insert_toc_node(
            &mut roots,
            TocNode {
                title: m.title.clone(),
                level: m.level,
                chapter_index,
                target_block_id,
                children: Vec::new(),
            },
        );
    }
    roots
}

fn insert_toc_node(siblings: &mut Vec<TocNode>, node: TocNode) {
    if let Some(last) = siblings.last_mut() {
        if node.level > last.level {
            insert_toc_node(&mut last.children, node);
            return;
        }
    }
    siblings.push(node);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{InlineSpan, NormRect, SourceAnchor, SpanStyle};

    fn para(id: u32, text: &str, page: u32, y0: f32, font_pt: f32, fn_id: Option<&str>) -> AnnotatedBlock {
        let spans = match fn_id {
            Some(fid) => vec![InlineSpan {
                start: 0,
                end: 1,
                style: SpanStyle::FootnoteRef {
                    footnote_id: fid.to_string(),
                },
            }],
            None => Vec::new(),
        };
        AnnotatedBlock {
            block: SemanticBlock::Paragraph {
                id,
                text: text.to_string(),
                spans,
                indent: false,
                source_map: vec![SourceAnchor {
                    page,
                    rect: NormRect::new_clamped(0.15, y0, 0.85, y0 + 0.03),
                }],
            },
            meta: BlockLayoutMeta {
                dominant_font_pt: font_pt,
                is_bold: font_pt > 12.0,
                line_count: 1,
                starts_new_page: y0 < 0.20,
                gap_above_norm: 0.05,
                gap_below_norm: 0.04,
            },
        }
    }

    fn words_text(prefix: &str, count: usize) -> String {
        (0..count)
            .map(|i| format!("{prefix}{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn tier1_absorbs_short_part_divider_and_routes_footnotes() {
        let meta = BookMetadataInput {
            book_id: "b1".into(),
            title: "Test Book".into(),
            author: None,
            language: "en".into(),
            total_source_pages: 10,
        };

        let outline = vec![
            OutlineEntry { title: "PART I".into(), level: 1, page_index: 1, dest_y_norm: Some(0.12) },
            OutlineEntry { title: "Chapter One".into(), level: 2, page_index: 2, dest_y_norm: Some(0.12) },
            OutlineEntry { title: "Chapter Two".into(), level: 2, page_index: 6, dest_y_norm: Some(0.12) },
            OutlineEntry { title: "Chapter Three".into(), level: 2, page_index: 9, dest_y_norm: Some(0.12) },
        ];

        let annotated = vec![
            para(1, "PART I", 1, 0.12, 20.0, None),
            para(2, "Chapter One", 2, 0.12, 16.0, None),
            para(3, &words_text("alpha", 180), 2, 0.25, 11.0, Some("fn_p2_1")),
            para(4, "Chapter Two", 6, 0.12, 16.0, None),
            para(5, &words_text("beta", 180), 6, 0.25, 11.0, None),
            para(6, "Chapter Three", 9, 0.12, 16.0, None),
            para(7, &words_text("gamma", 180), 9, 0.25, 11.0, None),
        ];

        let mut footnotes = HashMap::new();
        footnotes.insert(
            "fn_p2_1".to_string(),
            FootnotePayload {
                marker: "1".into(),
                text: "Archival note".into(),
                source_page: 2,
            },
        );

        let compiled = compile_chapters_and_manifest(
            meta,
            annotated,
            &outline,
            &footnotes,
            &ProfileHints {
                body_font_pt: 11.0,
                body_leading_norm: 0.022,
                page_center_x: 0.5,
            },
            &ChapterSplitConfig::default(),
        );

        assert_eq!(compiled.manifest.strategy_used, SplitStrategyUsed::Tier1PdfOutline);
        // Short "PART I" divider (<150 words) is merged forward into Chapter One -> 3 chapters total
        assert_eq!(compiled.chapters.len(), 3);
        assert_eq!(compiled.chapters[0].title, "Chapter One");
        assert!(compiled.chapters[0].footnotes.contains_key("fn_p2_1"));
        assert!(compiled.chapters[1].footnotes.is_empty());
        // Nested TOC keeps PART I (level 1) with Chapter One..Three (level 2) as children
        assert_eq!(compiled.manifest.toc.len(), 1);
        assert_eq!(compiled.manifest.toc[0].title, "PART I");
        assert_eq!(compiled.manifest.toc[0].children.len(), 3);
    }

    #[test]
    fn tier2_detects_heading_hierarchy_without_outline() {
        let meta = BookMetadataInput {
            book_id: "b2".into(),
            title: "No Outline".into(),
            author: None,
            language: "en".into(),
            total_source_pages: 6,
        };

        let annotated = vec![
            para(1, "CHAPTER 1", 0, 0.12, 19.0, None),
            para(2, "Background", 0, 0.22, 14.5, None),
            para(3, &words_text("ch1", 170), 1, 0.25, 11.0, None),
            para(4, "CHAPTER 2", 3, 0.12, 19.0, None),
            para(5, &words_text("ch2", 170), 4, 0.25, 11.0, None),
        ];

        let compiled = compile_chapters_and_manifest(
            meta,
            annotated,
            &[],
            &HashMap::new(),
            &ProfileHints {
                body_font_pt: 11.0,
                body_leading_norm: 0.022,
                page_center_x: 0.5,
            },
            &ChapterSplitConfig::default(),
        );

        assert_eq!(compiled.manifest.strategy_used, SplitStrategyUsed::Tier2TypographicHeadings);
        assert_eq!(compiled.chapters.len(), 2);
        assert_eq!(compiled.chapters[0].title, "CHAPTER 1");
        assert_eq!(compiled.chapters[1].title, "CHAPTER 2");
        assert_eq!(compiled.manifest.toc.len(), 2);
        assert_eq!(compiled.manifest.toc[0].children.len(), 1);
        assert_eq!(compiled.manifest.toc[0].children[0].title, "Background");
    }

    #[test]
    fn tier3_chunks_monolithic_books_and_enforces_ceiling() {
        let meta = BookMetadataInput {
            book_id: "b3".into(),
            title: "Monolith".into(),
            author: None,
            language: "en".into(),
            total_source_pages: 4,
        };

        let annotated = (0..6)
            .map(|i| para(i + 1, &words_text("word", 100), i / 2, 0.30, 11.0, None))
            .collect();

        let compiled = compile_chapters_and_manifest(
            meta,
            annotated,
            &[],
            &HashMap::new(),
            &ProfileHints {
                body_font_pt: 11.0,
                body_leading_norm: 0.022,
                page_center_x: 0.5,
            },
            &ChapterSplitConfig {
                min_chapter_words: 50,
                target_chunk_words: 250,
                max_chapter_words: 400,
            },
        );

        assert_eq!(compiled.manifest.strategy_used, SplitStrategyUsed::Tier3MonolithicChunks);
        assert_eq!(compiled.chapters.len(), 3);
        assert_eq!(compiled.chapters[0].title, "Section 1");
        assert_eq!(compiled.chapters[1].title, "Section 2");
        assert_eq!(compiled.chapters[2].title, "Section 3");
        assert_eq!(compiled.manifest.total_words, 600);

        // Verify max_chapter_words ceiling splits an oversized single chapter into Parts
        let oversized = vec![
            para(1, "CHAPTER 1", 0, 0.12, 19.0, None),
            para(2, &words_text("w", 200), 0, 0.25, 11.0, None),
            para(3, &words_text("x", 200), 1, 0.25, 11.0, None),
            para(4, &words_text("y", 200), 2, 0.25, 11.0, None),
        ];
        let ceiling_book = compile_chapters_and_manifest(
            BookMetadataInput {
                book_id: "b4".into(),
                title: "Oversized".into(),
                author: None,
                language: "en".into(),
                total_source_pages: 3,
            },
            oversized,
            &[],
            &HashMap::new(),
            &ProfileHints {
                body_font_pt: 11.0,
                body_leading_norm: 0.022,
                page_center_x: 0.5,
            },
            &ChapterSplitConfig {
                min_chapter_words: 50,
                target_chunk_words: 250,
                max_chapter_words: 400,
            },
        );
        assert_eq!(ceiling_book.chapters.len(), 3);
        assert_eq!(ceiling_book.chapters[0].title, "CHAPTER 1");
        assert_eq!(ceiling_book.chapters[1].title, "CHAPTER 1 (Part 2)");
        assert_eq!(ceiling_book.chapters[2].title, "CHAPTER 1 (Part 3)");

        let empty_compiled = compile_chapters_and_manifest(
            BookMetadataInput {
                book_id: "empty-bk".into(),
                title: "Scanned Book".into(),
                author: None,
                language: "en".into(),
                total_source_pages: 4,
            },
            Vec::new(),
            &[],
            &HashMap::new(),
            &ProfileHints {
                body_font_pt: 11.0,
                body_leading_norm: 0.022,
                page_center_x: 0.5,
            },
            &ChapterSplitConfig::default(),
        );
        assert_eq!(empty_compiled.chapters.len(), 1);
        assert_eq!(empty_compiled.manifest.chapters.len(), 1);
        assert_eq!(empty_compiled.manifest.total_words, 0);
    }
}
