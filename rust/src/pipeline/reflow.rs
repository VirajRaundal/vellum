use crate::model::{
    InlineSpan, ReflowConfig, SemanticBlock, SourceAnchor, SpanStyle, WordDictionary,
};
use crate::pipeline::stage0::{PageLines, VisualLine};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub struct ParityMargins {
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone)]
pub struct DocumentProfile {
    pub body_font_pt: f32,
    pub body_leading_norm: f32,
    pub avg_page_width_pt: f32,
    pub avg_page_height_pt: f32,
    pub even_margins: ParityMargins,
    pub odd_margins: ParityMargins,
    pub uses_first_line_indent: bool,
    pub standard_indent_norm: f32,
}

impl DocumentProfile {
    pub fn margins_for_page(&self, page_index: u32) -> ParityMargins {
        if page_index.is_multiple_of(2) {
            self.even_margins
        } else {
            self.odd_margins
        }
    }

    pub fn em_width_norm(&self) -> f32 {
        (self.body_font_pt / self.avg_page_width_pt.max(1.0)).clamp(0.008, 0.08)
    }
}

pub fn profile_document(pages: &[PageLines]) -> DocumentProfile {
    let total = pages.len();
    if total == 0 {
        return DocumentProfile {
            body_font_pt: 11.0,
            body_leading_norm: 0.022,
            avg_page_width_pt: 432.0,
            avg_page_height_pt: 648.0,
            even_margins: ParityMargins { left: 0.12, right: 0.88 },
            odd_margins: ParityMargins { left: 0.12, right: 0.88 },
            uses_first_line_indent: false,
            standard_indent_norm: 0.0,
        };
    }

    let sample_indices: Vec<usize> = if total <= 40 {
        (0..total).collect()
    } else {
        let start = (total as f32 * 0.15) as usize;
        let end = ((total as f32 * 0.85) as usize).max(start + 1);
        let span = end - start;
        (0..40).map(|i| start + (i * span) / 40).collect()
    };

    let mut font_char_weights: HashMap<i32, usize> = HashMap::new();
    let mut width_sum = 0.0f32;
    let mut height_sum = 0.0f32;

    for &idx in &sample_indices {
        let page = &pages[idx];
        width_sum += page.width_pt;
        height_sum += page.height_pt;
        for line in &page.lines {
            if line.rect.y_center() < 0.10 || line.rect.y_center() > 0.90 {
                continue;
            }
            for sp in &line.spans {
                let weight = sp.text.chars().filter(|c| !c.is_whitespace()).count();
                if weight > 0 {
                    let key = (sp.font_size_pt * 2.0).round() as i32;
                    *font_char_weights.entry(key).or_insert(0) += weight;
                }
            }
        }
    }

    let body_font_pt = font_char_weights
        .into_iter()
        .max_by_key(|&(_, w)| w)
        .map(|(k, _)| (k as f32) / 2.0)
        .unwrap_or(11.0);
    let avg_page_width_pt = width_sum / sample_indices.len() as f32;
    let avg_page_height_pt = height_sum / sample_indices.len() as f32;

    let mut leadings = Vec::new();
    let mut even_x0 = Vec::new();
    let mut even_x1 = Vec::new();
    let mut odd_x0 = Vec::new();
    let mut odd_x1 = Vec::new();

    for &idx in &sample_indices {
        let page = &pages[idx];
        let body_lines: Vec<&VisualLine> = page
            .lines
            .iter()
            .filter(|l| {
                l.rect.y_center() >= 0.10
                    && l.rect.y_center() <= 0.90
                    && (l.dominant_font_pt - body_font_pt).abs() <= body_font_pt * 0.12
                    && l.plain_text().trim().len() >= 15
            })
            .collect();

        for l in &body_lines {
            if page.page_index.is_multiple_of(2) {
                even_x0.push(l.rect.x0);
                even_x1.push(l.rect.x1);
            } else {
                odd_x0.push(l.rect.x0);
                odd_x1.push(l.rect.x1);
            }
        }
        for pair in body_lines.windows(2) {
            if pair[0].column_index == pair[1].column_index {
                let dy = pair[1].rect.y_center() - pair[0].rect.y_center();
                if dy > 0.004 && dy < 0.09 {
                    leadings.push(dy);
                }
            }
        }
    }

    let fallback_leading = (body_font_pt * 1.35) / avg_page_height_pt.max(1.0);
    let body_leading_norm = percentile(&mut leadings, 0.50).unwrap_or(fallback_leading);
    let fallback_left =
        percentile(&mut [even_x0.clone(), odd_x0.clone()].concat(), 0.05).unwrap_or(0.12);
    let fallback_right =
        percentile(&mut [even_x1.clone(), odd_x1.clone()].concat(), 0.95).unwrap_or(0.88);

    let even_margins = ParityMargins {
        left: percentile(&mut even_x0, 0.05).unwrap_or(fallback_left),
        right: percentile(&mut even_x1, 0.95).unwrap_or(fallback_right),
    };
    let odd_margins = ParityMargins {
        left: percentile(&mut odd_x0, 0.05).unwrap_or(fallback_left),
        right: percentile(&mut odd_x1, 0.95).unwrap_or(fallback_right),
    };

    let em_norm = (body_font_pt / avg_page_width_pt.max(1.0)).clamp(0.008, 0.08);
    let mut total_body_lines = 0usize;
    let mut indent_buckets: HashMap<i32, usize> = HashMap::new();

    for &idx in &sample_indices {
        let page = &pages[idx];
        let left_m = if page.page_index.is_multiple_of(2) {
            even_margins.left
        } else {
            odd_margins.left
        };
        for l in &page.lines {
            if l.rect.y_center() < 0.10
                || l.rect.y_center() > 0.90
                || (l.dominant_font_pt - body_font_pt).abs() > body_font_pt * 0.12
            {
                continue;
            }
            total_body_lines += 1;
            let shift = l.rect.x0 - left_m;
            if shift >= 0.8 * em_norm && shift <= 4.5 * em_norm {
                let bucket = (shift / 0.004).round() as i32;
                *indent_buckets.entry(bucket).or_insert(0) += 1;
            }
        }
    }

    let (best_bucket, best_count) = indent_buckets
        .into_iter()
        .max_by_key(|&(_, cnt)| cnt)
        .unwrap_or((0, 0));
    let indent_ratio = best_count as f32 / total_body_lines.max(1) as f32;
    let uses_first_line_indent = best_count >= 2 && indent_ratio >= 0.08;
    let standard_indent_norm = if uses_first_line_indent {
        (best_bucket as f32) * 0.004
    } else {
        0.0
    };

    DocumentProfile {
        body_font_pt,
        body_leading_norm,
        avg_page_width_pt,
        avg_page_height_pt,
        even_margins,
        odd_margins,
        uses_first_line_indent,
        standard_indent_norm,
    }
}

fn percentile(values: &mut [f32], q: f32) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let idx = ((values.len() - 1) as f32 * q).round() as usize;
    Some(values[idx.min(values.len() - 1)])
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ArtifactKey {
    parity: u8,
    y_bucket: i32,
    signature: String,
}

pub fn strip_headers_and_footers(
    pages: &[PageLines],
    profile: &DocumentProfile,
    config: &ReflowConfig,
) -> Vec<VisualLine> {
    let mut signature_counts: HashMap<ArtifactKey, usize> = HashMap::new();
    let total_pages = pages.len().max(1);

    if config.strip_headers_footers {
        for page in pages {
            let parity = (page.page_index % 2) as u8;
            let mut seen_on_page = HashSet::new();
            for line in &page.lines {
                if !config.crop_rect.contains_center(line.rect) {
                    continue;
                }
                let yc = line.rect.y_center();
                if !(yc < 0.11 || yc > 0.89)
                    || line.dominant_font_pt >= profile.body_font_pt * 1.35
                {
                    continue;
                }
                let sig = normalize_artifact_signature(&line.plain_text());
                if sig.is_empty() {
                    continue;
                }
                let key = ArtifactKey {
                    parity,
                    y_bucket: (yc / 0.015).round() as i32,
                    signature: sig,
                };
                if seen_on_page.insert(key.clone()) {
                    *signature_counts.entry(key).or_insert(0) += 1;
                }
            }
        }
    }

    let min_repeat_threshold = if total_pages <= 6 {
        2
    } else {
        3.max((total_pages as f32 * 0.12).ceil() as usize).min(4)
    };

    let mut unified_stream = Vec::new();
    for page in pages {
        let parity = (page.page_index % 2) as u8;
        let cropped: Vec<&VisualLine> = page
            .lines
            .iter()
            .filter(|l| config.crop_rect.contains_center(l.rect))
            .collect();

        for (idx, line) in cropped.iter().enumerate() {
            if !config.strip_headers_footers {
                unified_stream.push((*line).clone());
                continue;
            }
            let yc = line.rect.y_center();
            let in_edge_band = yc < 0.11 || yc > 0.89;
            let is_large_heading = line.dominant_font_pt >= profile.body_font_pt * 1.35;

            if in_edge_band && !is_large_heading {
                let raw_text = line.plain_text();
                let key = ArtifactKey {
                    parity,
                    y_bucket: (yc / 0.015).round() as i32,
                    signature: normalize_artifact_signature(&raw_text),
                };

                let is_repeated =
                    signature_counts.get(&key).copied().unwrap_or(0) >= min_repeat_threshold;
                let is_top_or_bottom = idx == 0 || idx + 1 == cropped.len();
                let gap = if idx == 0 && cropped.len() > 1 {
                    (cropped[1].rect.y0 - line.rect.y1).max(0.0)
                } else if idx + 1 == cropped.len() && idx > 0 {
                    (line.rect.y0 - cropped[idx - 1].rect.y1).max(0.0)
                } else {
                    profile.body_leading_norm * 2.0
                };
                let is_page_num = is_top_or_bottom
                    && is_standalone_page_number(&raw_text)
                    && gap >= profile.body_leading_norm * 0.8;
                let is_ruled_meta =
                    line.separated_by_rule && line.dominant_font_pt <= profile.body_font_pt * 0.95;

                if is_repeated || is_page_num || is_ruled_meta {
                    continue;
                }
            }
            unified_stream.push((*line).clone());
        }
    }
    unified_stream
}

fn normalize_artifact_signature(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for raw_tok in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        if is_standalone_page_number(raw_tok) {
            out.push('#');
        } else {
            let mut in_digits = false;
            for ch in raw_tok.chars() {
                if ch.is_ascii_digit() {
                    if !in_digits {
                        out.push('#');
                        in_digits = true;
                    }
                } else {
                    in_digits = false;
                    if ch.is_alphanumeric() {
                        for lc in ch.to_lowercase() {
                            out.push(lc);
                        }
                    }
                }
            }
        }
    }
    out
}

fn is_standalone_page_number(text: &str) -> bool {
    let stripped = text.trim().trim_matches(|c: char| {
        matches!(c, '-' | '—' | '–' | '•' | '|' | '.' | '[' | ']' | '(' | ')')
            || c.is_whitespace()
    });
    if stripped.is_empty() || stripped.len() > 8 {
        return false;
    }
    if stripped.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let lower = stripped.to_ascii_lowercase();
    lower.len() <= 7
        && lower
            .chars()
            .all(|c| matches!(c, 'i' | 'v' | 'x' | 'l' | 'c' | 'd' | 'm'))
}

#[derive(Debug, Clone)]
pub struct ProcessedLine {
    pub line: VisualLine,
    pub join_without_space: bool,
    pub keep_hyphen_no_space: bool,
}

const KEEP_HYPHEN_PREFIXES: &[&str] = &[
    "self", "ex", "co", "well", "all", "non", "mid", "semi", "anti", "pre", "post", "cross",
];

pub fn normalize_and_dehyphenate(
    mut lines: Vec<VisualLine>,
    dict: &dyn WordDictionary,
    enable_dehyphenation: bool,
) -> Vec<ProcessedLine> {
    for line in &mut lines {
        for sp in &mut line.spans {
            sp.text = repair_ligatures(&sp.text);
        }
    }

    let mut processed: Vec<ProcessedLine> = lines
        .into_iter()
        .map(|line| ProcessedLine {
            line,
            join_without_space: false,
            keep_hyphen_no_space: false,
        })
        .collect();

    if !enable_dehyphenation || processed.len() < 2 {
        for item in &mut processed {
            strip_all_soft_hyphens(&mut item.line);
        }
        return processed;
    }

    for i in 0..processed.len() - 1 {
        if processed[i].line.is_monospace || processed[i + 1].line.is_monospace {
            strip_all_soft_hyphens(&mut processed[i].line);
            continue;
        }
        let next_text = processed[i + 1].line.plain_text();
        let next_first_word = extract_leading_alpha_word(&next_text);
        let cur_text = processed[i].line.plain_text();
        let trimmed_end = cur_text.trim_end();

        let Some(last_ch) = trimmed_end.chars().last() else {
            continue;
        };
        let is_hyphen_end = matches!(last_ch, '-' | '\u{2010}' | '\u{2011}' | '\u{00AD}');
        if !is_hyphen_end || next_first_word.is_empty() {
            strip_all_soft_hyphens(&mut processed[i].line);
            continue;
        }

        let before = &trimmed_end[..trimmed_end.len() - last_ch.len_utf8()];
        let left_word = extract_trailing_alpha_word(before);
        if left_word.is_empty() {
            strip_all_soft_hyphens(&mut processed[i].line);
            continue;
        }

        match classify_line_break_hyphen(last_ch == '\u{00AD}', &left_word, &next_first_word, dict)
        {
            HyphenDecision::RemoveAndJoin => {
                trim_trailing_hyphen_from_line(&mut processed[i].line);
                processed[i].join_without_space = true;
            }
            HyphenDecision::KeepAndJoin => {
                replace_trailing_hyphen_ascii(&mut processed[i].line);
                processed[i].keep_hyphen_no_space = true;
            }
        }
        strip_all_soft_hyphens(&mut processed[i].line);
    }

    if let Some(last) = processed.last_mut() {
        strip_all_soft_hyphens(&mut last.line);
    }
    processed
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HyphenDecision {
    RemoveAndJoin,
    KeepAndJoin,
}

fn classify_line_break_hyphen(
    is_soft: bool,
    left: &str,
    right: &str,
    dict: &dyn WordDictionary,
) -> HyphenDecision {
    if is_soft {
        return HyphenDecision::RemoveAndJoin;
    }
    let left_lc = left.to_lowercase();
    let right_lc = right.to_lowercase();
    let joined = format!("{left_lc}{right_lc}");
    let hyphenated = format!("{left_lc}-{right_lc}");

    if right.chars().next().is_some_and(|c| c.is_uppercase()) {
        return HyphenDecision::KeepAndJoin;
    }
    if KEEP_HYPHEN_PREFIXES.contains(&left_lc.as_str())
        && dict.contains_word(&right_lc)
        && !dict.contains_word(&joined)
    {
        return HyphenDecision::KeepAndJoin;
    }

    let joined_in = dict.contains_word(&joined);
    let hyphen_in = dict.contains_word(&hyphenated);
    if joined_in && !hyphen_in {
        HyphenDecision::RemoveAndJoin
    } else if hyphen_in || (dict.contains_word(&left_lc) && dict.contains_word(&right_lc)) {
        HyphenDecision::KeepAndJoin
    } else {
        HyphenDecision::RemoveAndJoin
    }
}

fn repair_ligatures(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            _ => out.push(ch),
        }
    }
    out
}

fn strip_all_soft_hyphens(line: &mut VisualLine) {
    for sp in &mut line.spans {
        if sp.text.contains('\u{00AD}') {
            sp.text = sp.text.replace('\u{00AD}', "");
        }
    }
}

fn extract_trailing_alpha_word(s: &str) -> String {
    s.chars()
        .rev()
        .take_while(|c| c.is_alphabetic())
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

fn extract_leading_alpha_word(s: &str) -> String {
    s.trim_start()
        .chars()
        .take_while(|c| c.is_alphabetic())
        .collect()
}

fn trim_trailing_hyphen_from_line(line: &mut VisualLine) {
    for sp in line.spans.iter_mut().rev() {
        let trimmed = sp.text.trim_end();
        if let Some(last_ch) = trimmed.chars().last() {
            if matches!(last_ch, '-' | '\u{2010}' | '\u{2011}' | '\u{00AD}') {
                sp.text.truncate(trimmed.len() - last_ch.len_utf8());
            }
            return;
        }
    }
}

fn replace_trailing_hyphen_ascii(line: &mut VisualLine) {
    for sp in line.spans.iter_mut().rev() {
        let trimmed = sp.text.trim_end();
        if let Some(last_ch) = trimmed.chars().last() {
            if matches!(last_ch, '-' | '\u{2010}' | '\u{2011}' | '\u{00AD}') {
                sp.text.truncate(trimmed.len() - last_ch.len_utf8());
                sp.text.push('-');
            }
            return;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineRole {
    Heading,
    Prose,
    Blockquote,
    Code,
    SceneBreak,
}

pub fn stitch_paragraphs(
    mut stream: Vec<ProcessedLine>,
    profile: &DocumentProfile,
    config: &ReflowConfig,
) -> Vec<SemanticBlock> {
    absorb_drop_caps(&mut stream, profile);

    let mut blocks: Vec<SemanticBlock> = Vec::new();
    let mut next_block_id: u32 = 1;
    let mut acc: Option<BlockAccumulator> = None;

    for i in 0..stream.len() {
        let cur = &stream[i];
        let cur_text = cur.line.plain_text();
        let trimmed = cur_text.trim();
        if trimmed.is_empty() {
            continue;
        }

        let role = classify_line_role(&cur.line, trimmed, profile);
        if role == LineRole::SceneBreak {
            if let Some(finished) = acc.take() {
                blocks.push(finished.finalize(&mut next_block_id));
            }
            blocks.push(SemanticBlock::SceneBreak {
                id: next_block_id,
                glyph: Some(trimmed.to_string()),
            });
            next_block_id += 1;
            continue;
        }

        if let Some(ref mut active) = acc {
            let prev = &stream[active.last_stream_idx];
            match evaluate_break(prev, active.role, cur, role, profile, config) {
                BreakDecision::Merge => {
                    active.append_line(
                        i,
                        &cur.line,
                        prev.join_without_space || prev.keep_hyphen_no_space,
                    );
                }
                BreakDecision::Split => {
                    let finished = acc.take().unwrap();
                    blocks.push(finished.finalize(&mut next_block_id));
                    acc = Some(BlockAccumulator::start(i, role, &cur.line, profile));
                }
                BreakDecision::SceneBreakSplit => {
                    let finished = acc.take().unwrap();
                    blocks.push(finished.finalize(&mut next_block_id));
                    blocks.push(SemanticBlock::SceneBreak {
                        id: next_block_id,
                        glyph: None,
                    });
                    next_block_id += 1;
                    acc = Some(BlockAccumulator::start(i, role, &cur.line, profile));
                }
            }
        } else {
            acc = Some(BlockAccumulator::start(i, role, &cur.line, profile));
        }
    }

    if let Some(finished) = acc.take() {
        blocks.push(finished.finalize(&mut next_block_id));
    }
    blocks
}

fn absorb_drop_caps(stream: &mut Vec<ProcessedLine>, profile: &DocumentProfile) {
    let mut i = 0;
    while i + 1 < stream.len() {
        let is_drop_cap = {
            let cur = &stream[i].line;
            let next = &stream[i + 1].line;
            let txt = cur.plain_text();
            let trimmed = txt.trim();
            let left_m = profile.margins_for_page(cur.page_index).left;

            cur.page_index == next.page_index
                && trimmed.chars().count() == 1
                && trimmed.chars().next().is_some_and(|c| c.is_uppercase())
                && cur.dominant_font_pt >= profile.body_font_pt * 1.9
                && (cur.rect.x0 - left_m).abs() <= profile.em_width_norm() * 2.0
                && next.rect.x0 > cur.rect.x1 - 0.005
                && next.rect.y0 <= cur.rect.y1 + profile.body_leading_norm * 0.5
        };

        if is_drop_cap {
            let cap_rect = stream[i].line.rect;
            let cap_page = stream[i].line.page_index;
            let cap_char = stream[i].line.plain_text().trim().to_string();
            let left_m = profile.margins_for_page(cap_page).left;

            if let Some(first_span) = stream[i + 1].line.spans.first_mut() {
                first_span.text = format!("{}{}", cap_char, first_span.text.trim_start());
            }
            stream[i + 1].line.rect = stream[i + 1].line.rect.union(cap_rect);

            for j in (i + 1)..stream.len().min(i + 5) {
                let l = &mut stream[j].line;
                if l.page_index != cap_page || l.rect.y0 > cap_rect.y1 + 0.006 {
                    break;
                }
                if l.rect.x0 > left_m {
                    l.rect.x0 = left_m;
                }
            }
            stream.remove(i);
            continue;
        }
        i += 1;
    }
}

fn classify_line_role(line: &VisualLine, trimmed: &str, profile: &DocumentProfile) -> LineRole {
    if is_ornament_scene_break(trimmed) {
        return LineRole::SceneBreak;
    }
    if line.is_monospace {
        return LineRole::Code;
    }
    if line.dominant_font_pt >= profile.body_font_pt * 1.28 && trimmed.len() <= 120 {
        return LineRole::Heading;
    }
    let margins = profile.margins_for_page(line.page_index);
    let inset_threshold = profile.em_width_norm() * 1.6;
    if (line.rect.x0 - margins.left) >= inset_threshold
        && (margins.right - line.rect.x1) >= inset_threshold
        && trimmed.len() >= 25
    {
        return LineRole::Blockquote;
    }
    LineRole::Prose
}

fn is_ornament_scene_break(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.len() > 24 {
        return false;
    }
    let non_ws: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    !non_ws.is_empty()
        && non_ws.iter().all(|c| {
            matches!(
                *c,
                '*' | '•' | '·' | '§' | '—' | '–' | '-' | '~' | '#' | '❦' | '✦' | '✧'
            )
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BreakDecision {
    Merge,
    Split,
    SceneBreakSplit,
}

fn evaluate_break(
    prev: &ProcessedLine,
    prev_role: LineRole,
    cur: &ProcessedLine,
    cur_role: LineRole,
    profile: &DocumentProfile,
    config: &ReflowConfig,
) -> BreakDecision {
    if prev_role != cur_role {
        return BreakDecision::Split;
    }
    if cur_role == LineRole::Code {
        let same_page = prev.line.page_index == cur.line.page_index;
        let dy = cur.line.rect.y_center() - prev.line.rect.y_center();
        return if same_page && dy >= profile.body_leading_norm * 2.2 {
            BreakDecision::Split
        } else {
            BreakDecision::Merge
        };
    }

    let same_page_col = prev.line.page_index == cur.line.page_index
        && prev.line.column_index == cur.line.column_index;
    let dy = cur.line.rect.y_center() - prev.line.rect.y_center();

    if same_page_col && dy >= profile.body_leading_norm * 2.4 {
        return BreakDecision::SceneBreakSplit;
    }
    if prev.join_without_space || prev.keep_hyphen_no_space {
        return BreakDecision::Merge;
    }

    let mut score = 0.0f32;
    if same_page_col && dy >= profile.body_leading_norm * config.paragraph_gap_multiplier {
        score += 1.20;
    }

    let cur_margins = profile.margins_for_page(cur.line.page_index);
    if profile.uses_first_line_indent
        && cur_role == LineRole::Prose
        && (cur.line.rect.x0 - cur_margins.left) >= profile.standard_indent_norm * 0.70
    {
        score += 0.95;
    }

    let prev_text = prev.line.plain_text();
    let prev_trimmed = prev_text.trim_end();
    let cur_text = cur.line.plain_text();
    let cur_trimmed = cur_text.trim_start();

    let prev_margins = profile.margins_for_page(prev.line.page_index);
    let prev_chars = prev_trimmed.chars().count().max(1) as f32;
    let avg_char_w = (prev.line.rect.width() / prev_chars)
        .clamp(profile.em_width_norm() * 0.35, profile.em_width_norm() * 0.80);
    let next_first_w = cur_trimmed
        .split_whitespace()
        .next()
        .map(|w| w.chars().count())
        .unwrap_or(5) as f32
        * avg_char_w;
    if (prev_margins.right - prev.line.rect.x1) >= next_first_w + (profile.em_width_norm() * 1.5) {
        score += 0.75;
    }

    if ends_with_terminal_punctuation(prev_trimmed) {
        score += 0.30;
    }

    let ends_cont = prev_trimmed
        .chars()
        .last()
        .is_some_and(|c| matches!(c, ',' | ';' | '—' | '–'));
    let starts_lower = cur_trimmed.chars().next().is_some_and(|c| c.is_lowercase());
    if ends_cont || starts_lower {
        score -= 0.85;
    }

    if score >= 1.0 {
        BreakDecision::Split
    } else {
        BreakDecision::Merge
    }
}

fn ends_with_terminal_punctuation(trimmed: &str) -> bool {
    let cleaned = trimmed
        .trim_end_matches(['"', '\'', '”', '’', ')', ']', '»']);
    cleaned
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | ':' | '…'))
}

struct BlockAccumulator {
    role: LineRole,
    last_stream_idx: usize,
    indent: bool,
    text: String,
    utf16_cursor: u32,
    spans: Vec<InlineSpan>,
    source_map: Vec<SourceAnchor>,
}

impl BlockAccumulator {
    fn start(stream_idx: usize, role: LineRole, line: &VisualLine, profile: &DocumentProfile) -> Self {
        let margins = profile.margins_for_page(line.page_index);
        let indent = role == LineRole::Prose
            && profile.uses_first_line_indent
            && (line.rect.x0 - margins.left) >= profile.standard_indent_norm * 0.70;
        let mut acc = Self {
            role,
            last_stream_idx: stream_idx,
            indent,
            text: String::new(),
            utf16_cursor: 0,
            spans: Vec::new(),
            source_map: Vec::new(),
        };
        acc.append_line(stream_idx, line, true);
        acc
    }

    fn append_line(&mut self, stream_idx: usize, line: &VisualLine, suppress_sep: bool) {
        self.last_stream_idx = stream_idx;
        if let Some(last) = self.source_map.last_mut() {
            if last.page == line.page_index {
                last.rect = last.rect.union(line.rect);
            } else {
                self.source_map.push(SourceAnchor {
                    page: line.page_index,
                    rect: line.rect,
                });
            }
        } else {
            self.source_map.push(SourceAnchor {
                page: line.page_index,
                rect: line.rect,
            });
        }

        if !self.text.is_empty() && !suppress_sep {
            let sep = if self.role == LineRole::Code { "\n" } else { " " };
            if !self.text.ends_with(sep) {
                self.text.push_str(sep);
                self.utf16_cursor += sep.encode_utf16().count() as u32;
            }
        }

        for (idx, sp) in line.spans.iter().enumerate() {
            let slice = if idx == 0 && self.role != LineRole::Code {
                sp.text.trim_start()
            } else {
                sp.text.as_str()
            };
            if slice.is_empty() {
                continue;
            }
            let start = self.utf16_cursor;
            let len_u16 = slice.encode_utf16().count() as u32;
            self.text.push_str(slice);
            self.utf16_cursor += len_u16;
            let end = self.utf16_cursor;

            if sp.style != SpanStyle::Normal {
                if let Some(last) = self.spans.last_mut() {
                    if last.style == sp.style && last.end == start {
                        last.end = end;
                        continue;
                    }
                }
                self.spans.push(InlineSpan {
                    start,
                    end,
                    style: sp.style.clone(),
                });
            }
        }
    }

    fn finalize(self, next_id: &mut u32) -> SemanticBlock {
        let id = *next_id;
        *next_id += 1;
        let trimmed = if self.role == LineRole::Code {
            self.text
        } else {
            self.text.trim_end().to_string()
        };
        match self.role {
            LineRole::Heading => SemanticBlock::Heading {
                id,
                level: 1,
                text: trimmed,
                source_map: self.source_map,
            },
            LineRole::Prose => SemanticBlock::Paragraph {
                id,
                text: trimmed,
                spans: self.spans,
                indent: self.indent,
                source_map: self.source_map,
            },
            LineRole::Blockquote => SemanticBlock::Blockquote {
                id,
                text: trimmed,
                spans: self.spans,
                source_map: self.source_map,
            },
            LineRole::Code => SemanticBlock::CodeBlock {
                id,
                text: trimmed,
                preserve_newlines: true,
                source_map: self.source_map,
            },
            LineRole::SceneBreak => SemanticBlock::SceneBreak { id, glyph: None },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NormRect;
    use crate::pipeline::stage0::VisualSpan;

    fn vline(
        page_index: u32,
        text: &str,
        rect: [f32; 4],
        font_pt: f32,
        style: SpanStyle,
    ) -> VisualLine {
        let [x0, y0, x1, y1] = rect;
        VisualLine {
            page_index,
            column_index: 0,
            rect: NormRect::new_clamped(x0, y0, x1, y1),
            dominant_font_pt: font_pt,
            is_monospace: matches!(style, SpanStyle::Monospace),
            is_bold: matches!(style, SpanStyle::Bold | SpanStyle::BoldItalic),
            spans: vec![VisualSpan {
                text: text.to_string(),
                rect: NormRect::new_clamped(x0, y0, x1, y1),
                font_size_pt: font_pt,
                style,
            }],
            separated_by_rule: false,
        }
    }

    fn test_dict() -> HashSet<String> {
        ["algorithm", "self", "aware", "reading"]
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn strips_alternating_headers_and_page_numbers() {
        let pages = vec![
            PageLines {
                page_index: 0,
                width_pt: 432.0,
                height_pt: 648.0,
                lines: vec![
                    vline(0, "Vellum Guide", [0.12, 0.04, 0.35, 0.06], 9.0, SpanStyle::Normal),
                    vline(0, "Body line one on page zero.", [0.12, 0.20, 0.88, 0.22], 11.0, SpanStyle::Normal),
                    vline(0, "1", [0.49, 0.94, 0.51, 0.96], 9.0, SpanStyle::Normal),
                ],
            },
            PageLines {
                page_index: 1,
                width_pt: 432.0,
                height_pt: 648.0,
                lines: vec![
                    vline(1, "Chapter One", [0.65, 0.04, 0.88, 0.06], 9.0, SpanStyle::Normal),
                    vline(1, "Body line one on page one.", [0.12, 0.20, 0.88, 0.22], 11.0, SpanStyle::Normal),
                    vline(1, "2", [0.49, 0.94, 0.51, 0.96], 9.0, SpanStyle::Normal),
                ],
            },
            PageLines {
                page_index: 2,
                width_pt: 432.0,
                height_pt: 648.0,
                lines: vec![
                    vline(2, "Vellum Guide", [0.12, 0.04, 0.35, 0.06], 9.0, SpanStyle::Normal),
                    vline(2, "Body line two on page two.", [0.12, 0.20, 0.88, 0.22], 11.0, SpanStyle::Normal),
                    vline(2, "3", [0.49, 0.94, 0.51, 0.96], 9.0, SpanStyle::Normal),
                ],
            },
            PageLines {
                page_index: 3,
                width_pt: 432.0,
                height_pt: 648.0,
                lines: vec![
                    vline(3, "Chapter One", [0.65, 0.04, 0.88, 0.06], 9.0, SpanStyle::Normal),
                    vline(3, "Body line two on page three.", [0.12, 0.20, 0.88, 0.22], 11.0, SpanStyle::Normal),
                    vline(3, "4", [0.49, 0.94, 0.51, 0.96], 9.0, SpanStyle::Normal),
                ],
            },
        ];

        let profile = profile_document(&pages);
        let stripped = strip_headers_and_footers(&pages, &profile, &ReflowConfig::default());
        let texts: Vec<String> = stripped.iter().map(VisualLine::plain_text).collect();
        assert_eq!(
            texts,
            vec![
                "Body line one on page zero.",
                "Body line one on page one.",
                "Body line two on page two.",
                "Body line two on page three.",
            ]
        );
    }

    #[test]
    fn repairs_ligatures_dehyphenates_and_absorbs_drop_cap_and_scene_break() {
        let dict = test_dict();
        let profile = DocumentProfile {
            body_font_pt: 11.0,
            body_leading_norm: 0.022,
            avg_page_width_pt: 432.0,
            avg_page_height_pt: 648.0,
            even_margins: ParityMargins { left: 0.12, right: 0.88 },
            odd_margins: ParityMargins { left: 0.12, right: 0.88 },
            uses_first_line_indent: false,
            standard_indent_norm: 0.0,
        };

        let lines = vec![
            // Drop cap "T" + first line with ligature + soft/hard hyphens spanning across pages 0 -> 1
            vline(0, "T", [0.12, 0.20, 0.16, 0.25], 24.0, SpanStyle::Normal),
            vline(0, "he \u{FB01}rst algo-", [0.17, 0.20, 0.88, 0.22], 11.0, SpanStyle::Normal),
            vline(0, "rithm is self-", [0.17, 0.222, 0.88, 0.242], 11.0, SpanStyle::Normal),
            vline(1, "aware and \u{FB02}uid.", [0.12, 0.20, 0.60, 0.22], 11.0, SpanStyle::Normal),
            vline(1, "* * *", [0.45, 0.26, 0.55, 0.28], 11.0, SpanStyle::Normal),
            // Emoji + italic span to verify UTF-16 offsets
            VisualLine {
                page_index: 1,
                column_index: 0,
                rect: NormRect::new_clamped(0.12, 0.30, 0.60, 0.32),
                dominant_font_pt: 11.0,
                is_monospace: false,
                is_bold: false,
                spans: vec![
                    VisualSpan {
                        text: "📖 ".to_string(),
                        rect: NormRect::new_clamped(0.12, 0.30, 0.16, 0.32),
                        font_size_pt: 11.0,
                        style: SpanStyle::Normal,
                    },
                    VisualSpan {
                        text: "Vellum".to_string(),
                        rect: NormRect::new_clamped(0.16, 0.30, 0.30, 0.32),
                        font_size_pt: 11.0,
                        style: SpanStyle::Italic,
                    },
                ],
                separated_by_rule: false,
            },
        ];

        let processed = normalize_and_dehyphenate(lines, &dict, true);
        let blocks = stitch_paragraphs(processed, &profile, &ReflowConfig::default());

        assert_eq!(blocks.len(), 3);
        match &blocks[0] {
            SemanticBlock::Paragraph { text, source_map, .. } => {
                assert_eq!(text, "The first algorithm is self-aware and fluid.");
                assert_eq!(source_map.len(), 2);
                assert_eq!(source_map[0].page, 0);
                assert_eq!(source_map[1].page, 1);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        }
        assert!(matches!(
            &blocks[1],
            SemanticBlock::SceneBreak { glyph: Some(g), .. } if g == "* * *"
        ));
        match &blocks[2] {
            SemanticBlock::Paragraph { text, spans, .. } => {
                assert_eq!(text, "📖 Vellum");
                assert_eq!(spans.len(), 1);
                // "📖 " is 2 UTF-16 code units for the surrogate pair + 1 space = 3
                assert_eq!(spans[0].start, 3);
                assert_eq!(spans[0].end, 9);
                let utf16: Vec<u16> = text.encode_utf16().collect();
                assert_eq!(
                    String::from_utf16(&utf16[spans[0].start as usize..spans[0].end as usize]).unwrap(),
                    "Vellum"
                );
            }
            other => panic!("expected Paragraph, got {other:?}"),
        }
    }
}
