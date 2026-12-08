use crate::backend::PdfBackend;
use crate::model::{
    HybridKind, NormRect, RawHorizontalRule, RawPage, RawPathObj, RawTextSpan, WordDictionary,
};
use anyhow::Result;
use image::{DynamicImage, ImageFormat, RgbaImage};
use regex::Regex;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub struct HybridRegion {
    pub kind: HybridKind,
    pub rect: NormRect,
    pub caption_rect: Option<NormRect>,
    pub caption_text: Option<String>,
    pub invert_in_dark_mode: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedHybridFigure {
    pub region: HybridRegion,
    pub asset_path: String,
    pub aspect_ratio: f32,
}

/// Detects tables, display equations, and figures/diagrams on `page`,
/// pairs captions, and masks all claimed spans out of `page.spans`.
pub fn detect_hybrid_regions(page: &mut RawPage, dict: &dyn WordDictionary) -> Vec<HybridRegion> {
    let valid_images: Vec<NormRect> = page
        .images
        .iter()
        .map(|i| i.rect)
        .filter(|r| !is_noise_rect(*r))
        .collect();

    let valid_paths: Vec<&RawPathObj> = page
        .paths
        .iter()
        .filter(|p| !is_noise_rect(p.rect))
        .collect();

    let body_h_rules: Vec<RawHorizontalRule> = page
        .horizontal_rules
        .iter()
        .copied()
        .filter(|r| r.y >= 0.12 && r.y <= 0.88 && (r.x1 - r.x0) >= 0.025)
        .collect();

    let mut regions: Vec<HybridRegion> = Vec::new();
    let mut claimed_spans = vec![false; page.spans.len()];
    let mut claimed_paths = vec![false; valid_paths.len()];
    let mut claimed_images = vec![false; valid_images.len()];

    // 1. Tables (ruled grids / booktabs + borderless multi-column gap alignment)
    for rect in detect_ruled_tables(&body_h_rules, &valid_paths, &mut claimed_paths) {
        mask_spans_in_rect(&page.spans, rect, &mut claimed_spans);
        mark_contained(&valid_images, rect, &mut claimed_images);
        mark_contained_paths(&valid_paths, rect, &mut claimed_paths);
        regions.push(HybridRegion {
            kind: HybridKind::Table,
            rect,
            caption_rect: None,
            caption_text: None,
            invert_in_dark_mode: false,
        });
    }

    for rect in detect_borderless_tables(&page.spans, &claimed_spans, page.width_pt) {
        mask_spans_in_rect(&page.spans, rect, &mut claimed_spans);
        regions.push(HybridRegion {
            kind: HybridKind::Table,
            rect,
            caption_rect: None,
            caption_text: None,
            invert_in_dark_mode: false,
        });
    }

    // 2. Display Equations
    for rect in detect_display_equations(&page.spans, &claimed_spans, &valid_paths, dict) {
        mask_spans_in_rect(&page.spans, rect, &mut claimed_spans);
        mark_contained_paths(&valid_paths, rect, &mut claimed_paths);
        regions.push(HybridRegion {
            kind: HybridKind::Equation,
            rect,
            caption_rect: None,
            caption_text: None,
            invert_in_dark_mode: true,
        });
    }

    // 3. Figures & Diagrams (Union-Find clustering + Callout Box Guard)
    for rect in detect_figure_clusters(
        &valid_images,
        &claimed_images,
        &valid_paths,
        &claimed_paths,
        &page.spans,
        &claimed_spans,
        dict,
    ) {
        mask_spans_in_rect(&page.spans, expand_rect(rect, 0.015, 0.015), &mut claimed_spans);
        regions.push(HybridRegion {
            kind: HybridKind::Figure,
            rect,
            caption_rect: None,
            caption_text: None,
            invert_in_dark_mode: false,
        });
    }

    // Pair captions and mask caption spans so they don't duplicate as body paragraphs
    pair_captions(&page.spans, &mut claimed_spans, &mut regions);

    // Mask out all claimed spans
    let mut keep_idx = 0usize;
    page.spans.retain(|_| {
        let keep = !claimed_spans[keep_idx];
        keep_idx += 1;
        keep
    });

    regions.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0));
    regions
}

pub fn extract_hybrid_regions_for_page(
    backend: &dyn PdfBackend,
    page: &mut RawPage,
    book_dir: &Path,
    dict: &dyn WordDictionary,
) -> Result<Vec<ExtractedHybridFigure>> {
    let mut regions = detect_hybrid_regions(page, dict);
    if regions.is_empty() {
        return Ok(Vec::new());
    }

    let assets_dir = book_dir.join("assets");
    fs::create_dir_all(&assets_dir)?;

    let mut extracted = Vec::with_capacity(regions.len());
    for (idx, mut region) in regions.drain(..).enumerate() {
        let rendered = backend.render_page_region(page.page_index, Some(region.rect), 240)?;
        let (trimmed, w, h, found_foreground) =
            trim_white_borders(&rendered.bytes, rendered.width, rendered.height, 8);
        if !found_foreground {
            continue;
        }
        region.invert_in_dark_mode = should_invert_in_dark_mode(&trimmed, w, h, region.kind);

        let rel_path = format!("assets/fig_p{}_{idx}.webp", page.page_index);
        let out_path = book_dir.join(&rel_path);
        let rgba_img = RgbaImage::from_raw(w, h, trimmed)
            .ok_or_else(|| anyhow::anyhow!("Invalid RGBA buffer dimensions {w}x{h}"))?;
        let mut writer = BufWriter::new(File::create(&out_path)?);
        DynamicImage::ImageRgba8(rgba_img).write_to(&mut writer, ImageFormat::WebP)?;

        extracted.push(ExtractedHybridFigure {
            region,
            asset_path: rel_path,
            aspect_ratio: w as f32 / h.max(1) as f32,
        });
    }

    Ok(extracted)
}

pub fn should_invert_in_dark_mode(rgba: &[u8], width: u32, height: u32, kind: HybridKind) -> bool {
    if matches!(kind, HybridKind::Equation) {
        return true;
    }

    let mut border_total = 0u32;
    let mut border_light = 0u32;
    let mut fg_pixels = 0u32;
    let mut chroma_pixels = 0u32;

    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let idx = ((y * width + x) * 4) as usize;
            let (r, g, b, a) = (rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]);
            if a < 16 {
                continue;
            }
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let luma = ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8;

            let is_border = x < 8 || y < 8 || x + 8 >= width || y + 8 >= height;
            if is_border {
                border_total += 1;
                if luma > 232 {
                    border_light += 1;
                }
            }

            if luma < 225 {
                fg_pixels += 1;
                if (max_c - min_c) > 28 {
                    chroma_pixels += 1;
                }
            }
        }
    }

    let light_bg = border_total > 0 && (border_light as f32 / border_total as f32) > 0.80;
    let low_chroma = fg_pixels == 0 || (chroma_pixels as f32 / fg_pixels as f32) < 0.08;
    light_bg && low_chroma
}

fn is_noise_rect(r: NormRect) -> bool {
    (r.width() > 0.88 && r.height() > 0.88) || (r.width() < 0.006 && r.height() < 0.006)
}

fn expand_rect(r: NormRect, dx: f32, dy: f32) -> NormRect {
    NormRect::new_clamped(r.x0 - dx, r.y0 - dy, r.x1 + dx, r.y1 + dy)
}

fn rects_overlap_dilated(a: NormRect, b: NormRect, dx: f32, dy: f32) -> bool {
    a.x0 - dx <= b.x1 && a.x1 + dx >= b.x0 && a.y0 - dy <= b.y1 && a.y1 + dy >= b.y0
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

fn detect_ruled_tables(
    h_rules: &[RawHorizontalRule],
    valid_paths: &[&RawPathObj],
    claimed_paths: &mut [bool],
) -> Vec<NormRect> {
    let v_indices: Vec<usize> = valid_paths
        .iter()
        .enumerate()
        .filter(|(_, p)| p.is_vertical_rule && p.rect.y_center() >= 0.10 && p.rect.y_center() <= 0.90)
        .map(|(i, _)| i)
        .collect();

    let h_count = h_rules.len();
    let total_nodes = h_count + v_indices.len();
    let mut uf = UnionFind::new(total_nodes);
    let tol = 0.012;

    for (hi, h) in h_rules.iter().enumerate() {
        for (vi_pos, &path_idx) in v_indices.iter().enumerate() {
            let v = valid_paths[path_idx].rect;
            let vx = v.x_center();
            if vx >= h.x0 - tol && vx <= h.x1 + tol && h.y >= v.y0 - tol && h.y <= v.y1 + tol {
                uf.union(hi, h_count + vi_pos);
            }
        }
    }

    let mut tables = Vec::new();
    let mut used_h = vec![false; h_count];

    for root in 0..total_nodes {
        let mut comp_h = Vec::new();
        let mut comp_v = Vec::new();
        for hi in 0..h_count {
            if uf.find(hi) == root {
                comp_h.push(hi);
            }
        }
        for vi_pos in 0..v_indices.len() {
            if uf.find(h_count + vi_pos) == root {
                comp_v.push(vi_pos);
            }
        }
        if comp_h.len() >= 2 && comp_v.len() >= 2 {
            let mut bbox = valid_paths[v_indices[comp_v[0]]].rect;
            for &hi in &comp_h {
                used_h[hi] = true;
                let h = h_rules[hi];
                bbox = bbox.union(NormRect::new_clamped(h.x0, h.y, h.x1, h.y));
            }
            for &vi_pos in &comp_v {
                let path_idx = v_indices[vi_pos];
                claimed_paths[path_idx] = true;
                bbox = bbox.union(valid_paths[path_idx].rect);
            }
            tables.push(expand_rect(bbox, 0.005, 0.008));
        }
    }

    // Booktabs fallback: >=3 stacked horizontal rules with overlapping X intervals
    let mut rem_h: Vec<usize> = (0..h_count).filter(|&i| !used_h[i]).collect();
    rem_h.sort_by(|&a, &b| h_rules[a].y.total_cmp(&h_rules[b].y));

    let mut group: Vec<usize> = Vec::new();
    for &idx in &rem_h {
        let cur = h_rules[idx];
        let compatible = group.last().is_some_and(|&prev_idx| {
            let prev = h_rules[prev_idx];
            let x_overlap = (cur.x1.min(prev.x1) - cur.x0.max(prev.x0)).max(0.0);
            let min_w = (cur.x1 - cur.x0).min(prev.x1 - prev.x0).max(0.001);
            x_overlap / min_w >= 0.50 && (cur.y - prev.y) <= 0.45
        });
        if compatible {
            group.push(idx);
        } else {
            if group.len() >= 3 {
                let bbox = booktabs_bbox(&group, h_rules);
                if bbox.height() <= 0.75 {
                    tables.push(expand_rect(bbox, 0.005, 0.008));
                }
            }
            group.clear();
            group.push(idx);
        }
    }
    if group.len() >= 3 {
        let bbox = booktabs_bbox(&group, h_rules);
        if bbox.height() <= 0.75 {
            tables.push(expand_rect(bbox, 0.005, 0.008));
        }
    }

    tables
}

fn booktabs_bbox(indices: &[usize], h_rules: &[RawHorizontalRule]) -> NormRect {
    let first = h_rules[indices[0]];
    let mut bbox = NormRect::new_clamped(first.x0, first.y, first.x1, first.y);
    for &idx in &indices[1..] {
        let h = h_rules[idx];
        bbox = bbox.union(NormRect::new_clamped(h.x0, h.y, h.x1, h.y));
    }
    bbox
}

fn detect_borderless_tables(
    spans: &[RawTextSpan],
    claimed: &[bool],
    page_width_pt: f32,
) -> Vec<NormRect> {
    let mut active: Vec<&RawTextSpan> = spans
        .iter()
        .enumerate()
        .filter(|(i, s)| !claimed[*i] && !s.is_invisible && !s.text.trim().is_empty())
        .map(|(_, s)| s)
        .collect();
    if active.len() < 9 {
        return Vec::new();
    }

    active.sort_by(|a, b| a.rect.y_center().total_cmp(&b.rect.y_center()));
    let mut sizes: Vec<f32> = active.iter().map(|s| s.font_size_pt).collect();
    sizes.sort_by(f32::total_cmp);
    let s_body = (sizes[sizes.len() / 2] / page_width_pt.max(1.0)).max(0.005);
    let min_gap = 2.2 * s_body;

    // Group into Y-rows
    let mut rows: Vec<(NormRect, Vec<&RawTextSpan>)> = Vec::new();
    for sp in active {
        let matched = rows.last_mut().filter(|(row_rect, _)| {
            let overlap = (row_rect.y1.min(sp.rect.y1) - row_rect.y0.max(sp.rect.y0)).max(0.0);
            let min_h = row_rect.height().min(sp.rect.height()).max(0.001);
            overlap / min_h > 0.50
        });
        if let Some((row_rect, row_spans)) = matched {
            *row_rect = row_rect.union(sp.rect);
            row_spans.push(sp);
        } else {
            rows.push((sp.rect, vec![sp]));
        }
    }

    let row_gaps: Vec<Vec<f32>> = rows
        .iter_mut()
        .map(|(_, row_spans)| {
            row_spans.sort_by(|a, b| a.rect.x0.total_cmp(&b.rect.x0));
            let mut centers = Vec::new();
            for pair in row_spans.windows(2) {
                let gap = pair[1].rect.x0 - pair[0].rect.x1;
                if gap > min_gap {
                    centers.push((pair[0].rect.x1 + pair[1].rect.x0) * 0.5);
                }
            }
            centers
        })
        .collect();

    let mut tables = Vec::new();
    let mut start = 0usize;
    while start < rows.len() {
        if row_gaps[start].len() < 2 {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < rows.len() {
            let dy = rows[end].0.y0 - rows[end - 1].0.y1;
            if row_gaps[end].len() >= 2 && dy <= 0.045 {
                end += 1;
            } else {
                break;
            }
        }
        if end - start >= 3 && interior_gaps_align(&row_gaps[start..end]) {
            let mut bbox = rows[start].0;
            for (r, _) in &rows[start + 1..end] {
                bbox = bbox.union(*r);
            }
            tables.push(expand_rect(bbox, 0.004, 0.006));
        }
        start = end;
    }

    tables
}

fn interior_gaps_align(slice: &[Vec<f32>]) -> bool {
    let anchors = &slice[0];
    let mut total_gaps = 0usize;
    let mut aligned_gaps = 0usize;

    for row_centers in slice {
        for &gx in row_centers {
            total_gaps += 1;
            if anchors.iter().any(|&ax| (ax - gx).abs() <= 0.025) {
                aligned_gaps += 1;
            }
        }
    }
    total_gaps > 0 && (aligned_gaps as f32 / total_gaps as f32) >= 0.80
}

fn detect_display_equations(
    spans: &[RawTextSpan],
    claimed: &[bool],
    valid_paths: &[&RawPathObj],
    dict: &dyn WordDictionary,
) -> Vec<NormRect> {
    let mut body_spans: Vec<&RawTextSpan> = spans
        .iter()
        .enumerate()
        .filter(|(i, s)| !claimed[*i] && !s.is_invisible && !s.text.trim().is_empty())
        .filter(|(_, s)| s.rect.y_center() >= 0.10 && s.rect.y_center() <= 0.90)
        .map(|(_, s)| s)
        .collect();

    if body_spans.is_empty() {
        return Vec::new();
    }

    // Cluster vertically close spans into candidate equation blocks (allowing wide gap to right-aligned eq numbers)
    body_spans.sort_by(|a, b| a.rect.y_center().total_cmp(&b.rect.y_center()));
    let mut clusters: Vec<(NormRect, Vec<&RawTextSpan>)> = Vec::new();
    for sp in body_spans {
        let attach = clusters.last_mut().filter(|(r, _)| {
            sp.rect.y0 <= r.y1 + 0.014 && rects_overlap_dilated(*r, sp.rect, 0.45, 0.014)
        });
        if let Some((r, vec_sp)) = attach {
            *r = r.union(sp.rect);
            vec_sp.push(sp);
        } else {
            clusters.push((sp.rect, vec![sp]));
        }
    }

    let fraction_bars: Vec<NormRect> = valid_paths
        .iter()
        .filter(|p| p.is_horizontal_rule && p.rect.width() >= 0.015 && p.rect.width() <= 0.45)
        .map(|p| p.rect)
        .collect();

    let mut eq_rects = Vec::new();
    for (bbox, cluster_spans) in clusters {
        let eq_num_present = has_eq_number(&cluster_spans);
        // Ignore full-width multi-line prose paragraphs
        if bbox.width() > 0.72 && cluster_spans.len() > 8 && !eq_num_present {
            continue;
        }

        let mut score = 0.0f32;
        let mut total_chars = 0usize;
        let mut math_font_chars = 0usize;
        let mut math_sym_chars = 0usize;
        let mut dict_words = 0usize;
        let mut dict_hits = 0usize;
        let mut body_bbox: Option<NormRect> = None;

        for sp in &cluster_spans {
            if !is_eq_number_span(sp) {
                body_bbox = Some(body_bbox.map_or(sp.rect, |b| b.union(sp.rect)));
            }
            let non_ws: Vec<char> = sp.text.chars().filter(|c| !c.is_whitespace()).collect();
            total_chars += non_ws.len();
            if is_math_font(&sp.font_name) {
                math_font_chars += non_ws.len();
            }
            math_sym_chars += non_ws.iter().filter(|&&c| is_math_symbol(c)).count();

            for raw in sp.text.split_whitespace() {
                let w = raw.trim_matches(|c: char| !c.is_ascii_alphabetic());
                if w.len() >= 3 && w.chars().all(|c| c.is_ascii_alphabetic()) {
                    dict_words += 1;
                    if dict.contains_word(&w.to_ascii_lowercase()) {
                        dict_hits += 1;
                    }
                }
            }
        }

        if total_chars == 0 {
            continue;
        }
        if math_font_chars * 2 > total_chars {
            score += 0.65;
        }
        if (math_sym_chars as f32 / total_chars as f32) > 0.22 {
            score += 0.50;
        }

        let has_fraction = fraction_bars.iter().any(|bar| {
            bar.x0 >= bbox.x0 - 0.02
                && bar.x1 <= bbox.x1 + 0.02
                && cluster_spans.iter().any(|s| s.rect.y_center() < bar.y_center())
                && cluster_spans.iter().any(|s| s.rect.y_center() > bar.y_center())
        });
        if has_fraction {
            score += 0.60;
        }

        let center_box = body_bbox.unwrap_or(bbox);
        let is_centered = (center_box.x_center() - 0.50).abs() < 0.14 && center_box.x0 > 0.18;
        if is_centered && eq_num_present {
            score += 0.45;
        }

        let distinct_baselines = count_distinct_baselines(&cluster_spans);
        if distinct_baselines >= 3 {
            score += 0.35;
        }

        let dict_prose = if dict.is_available() {
            dict_words >= 4 && (dict_hits as f32 / dict_words as f32) >= 0.55
        } else {
            looks_like_natural_prose(&cluster_spans.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), 6)
                && math_font_chars == 0
                && math_sym_chars == 0
        };
        if dict_prose {
            score -= 0.80;
        }

        if score >= 1.0 {
            eq_rects.push(expand_rect(bbox, 0.008, 0.008));
        }
    }

    eq_rects
}

fn count_distinct_baselines(spans: &[&RawTextSpan]) -> usize {
    let mut ys: Vec<f32> = spans.iter().map(|s| s.rect.y_center()).collect();
    ys.sort_by(f32::total_cmp);
    let mut count = 0usize;
    let mut last_y = -1.0f32;
    for y in ys {
        if last_y < 0.0 || (y - last_y) > 0.008 {
            count += 1;
            last_y = y;
        }
    }
    count
}

fn is_eq_number_span(sp: &RawTextSpan) -> bool {
    static EQ_NUM_RE: OnceLock<Regex> = OnceLock::new();
    let re = EQ_NUM_RE.get_or_init(|| Regex::new(r"^[\(\[]\d+(?:\.\d+)*[\)\]]$").unwrap());
    sp.rect.x1 >= 0.65 && re.is_match(sp.text.trim())
}

fn has_eq_number(spans: &[&RawTextSpan]) -> bool {
    spans.iter().any(|s| is_eq_number_span(s))
}

fn is_math_font(name: &str) -> bool {
    let lc = name.to_ascii_lowercase();
    lc.contains("math")
        || lc.contains("cmmi")
        || lc.contains("cmsy")
        || lc.contains("cmex")
        || lc.contains("cmr")
        || lc.contains("msam")
        || lc.contains("msbm")
        || lc.contains("stix")
        || lc.contains("symbol")
        || lc.contains("euclid")
}

fn is_math_symbol(ch: char) -> bool {
    matches!(
        ch,
        '=' | '+' | '-' | '−' | '×' | '÷' | '±' | '∓' | '≈' | '≠' | '≤' | '≥' | '<' | '>'
            | '∑' | '∏' | '∫' | '∂' | '∇' | '√' | '∞' | '∈' | '∉' | '∀' | '∃' | '→' | '←'
            | '↔' | '⇒' | '⇔' | '∧' | '∨' | '^' | '_' | '/' | '|' | '(' | ')' | '[' | ']'
            | '{' | '}'
    ) || ('\u{0391}'..='\u{03C9}').contains(&ch)
        || ('\u{2200}'..='\u{22FF}').contains(&ch)
}

fn detect_figure_clusters(
    images: &[NormRect],
    claimed_images: &[bool],
    valid_paths: &[&RawPathObj],
    claimed_paths: &[bool],
    spans: &[RawTextSpan],
    claimed_spans: &[bool],
    dict: &dyn WordDictionary,
) -> Vec<NormRect> {
    struct Prim {
        rect: NormRect,
        is_image: bool,
    }

    let mut prims: Vec<Prim> = Vec::new();
    for (i, &r) in images.iter().enumerate() {
        if !claimed_images[i] {
            prims.push(Prim { rect: r, is_image: true });
        }
    }
    for (i, p) in valid_paths.iter().enumerate() {
        if !claimed_paths[i] && !p.is_horizontal_rule && !p.is_vertical_rule {
            prims.push(Prim {
                rect: p.rect,
                is_image: false,
            });
        } else if !claimed_paths[i] && (p.is_horizontal_rule || p.is_vertical_rule) && p.rect.width() <= 0.80 {
            // Rectangular border segments can belong to vector diagrams or callout boxes
            prims.push(Prim {
                rect: p.rect,
                is_image: false,
            });
        }
    }

    if prims.is_empty() {
        return Vec::new();
    }

    let mut uf = UnionFind::new(prims.len());
    for i in 0..prims.len() {
        for j in (i + 1)..prims.len() {
            if rects_overlap_dilated(prims[i].rect, prims[j].rect, 0.018, 0.015) {
                uf.union(i, j);
            }
        }
    }

    let mut seen_roots = HashSet::new();
    let mut figures = Vec::new();

    for idx in 0..prims.len() {
        let root = uf.find(idx);
        if !seen_roots.insert(root) {
            continue;
        }
        let mut bbox = prims[idx].rect;
        let mut img_count = 0usize;
        let mut path_count = 0usize;
        for (k, p) in prims.iter().enumerate() {
            if uf.find(k) == root {
                bbox = bbox.union(p.rect);
                if p.is_image {
                    img_count += 1;
                } else {
                    path_count += 1;
                }
            }
        }

        // Absorb interior / axis label spans
        let mut absorbed_texts: Vec<&str> = Vec::new();
        let search_box = expand_rect(bbox, 0.025, 0.020);
        for (si, sp) in spans.iter().enumerate() {
            if claimed_spans[si] || sp.is_invisible {
                continue;
            }
            let inside = expand_rect(bbox, 0.010, 0.010).contains_center(sp.rect);
            let axis_label = search_box.contains_center(sp.rect) && sp.text.trim().chars().count() <= 24;
            if inside || axis_label {
                bbox = bbox.union(sp.rect);
                absorbed_texts.push(&sp.text);
            }
        }

        // Full-page / tiled-background cluster guard: never turn a page-wide cluster containing text into a screenshot
        if bbox.width() > 0.85 && bbox.height() > 0.85 && !absorbed_texts.is_empty() {
            continue;
        }

        // Callout Box Guard: reject clusters with 0 images, <= 4 rectangular paths, and normal body prose
        if img_count == 0 && path_count <= 4 && looks_like_body_prose(&absorbed_texts, dict) {
            continue;
        }

        // Tiled/watermarked background image guard: reject large image clusters enclosing dense flowing body prose
        if img_count > 0
            && (bbox.area() >= 0.30 || absorbed_texts.len() >= 10)
            && looks_like_body_prose_with_min(&absorbed_texts, dict, 14)
        {
            continue;
        }

        if bbox.area() >= 0.002 {
            figures.push(bbox);
        }
    }

    figures
}

fn looks_like_body_prose(texts: &[&str], dict: &dyn WordDictionary) -> bool {
    looks_like_body_prose_with_min(texts, dict, 8)
}

fn looks_like_body_prose_with_min(
    texts: &[&str],
    dict: &dyn WordDictionary,
    min_words: usize,
) -> bool {
    if !dict.is_available() {
        return looks_like_natural_prose(texts, min_words);
    }
    let mut words = 0usize;
    let mut hits = 0usize;
    for t in texts {
        for raw in t.split_whitespace() {
            let clean = raw.trim_matches(|c: char| !c.is_ascii_alphabetic());
            if clean.len() >= 3 && clean.chars().all(|c| c.is_ascii_alphabetic()) {
                words += 1;
                if dict.contains_word(&clean.to_ascii_lowercase()) {
                    hits += 1;
                }
            }
        }
    }
    words >= min_words && (hits as f32 / words as f32) >= 0.45
}

fn looks_like_natural_prose(texts: &[&str], min_words: usize) -> bool {
    let mut alpha_words = 0usize;
    let mut total_chars = 0usize;
    let mut alpha_chars = 0usize;
    let mut vowel_chars = 0usize;
    for t in texts {
        for raw in t.split_whitespace() {
            let trimmed = raw.trim_matches(|c: char| !c.is_alphanumeric());
            if trimmed.is_empty() {
                continue;
            }
            for ch in trimmed.chars() {
                total_chars += 1;
                if ch.is_alphabetic() {
                    alpha_chars += 1;
                    if matches!(ch.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y') {
                        vowel_chars += 1;
                    }
                }
            }
            let clean = raw.trim_matches(|c: char| !c.is_alphabetic());
            if clean.chars().count() >= 3 && clean.chars().all(|c| c.is_alphabetic()) {
                alpha_words += 1;
            }
        }
    }
    if alpha_words < min_words || alpha_chars == 0 || total_chars == 0 {
        return false;
    }
    let alpha_ratio = alpha_chars as f32 / total_chars as f32;
    let vowel_ratio = vowel_chars as f32 / alpha_chars as f32;
    alpha_ratio >= 0.75 && (0.20..=0.60).contains(&vowel_ratio)
}

fn pair_captions(spans: &[RawTextSpan], claimed: &mut [bool], regions: &mut [HybridRegion]) {
    static CAPTION_RE: OnceLock<Regex> = OnceLock::new();
    let re = CAPTION_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:Fig\.?|Figure|Table|Tab\.?|Chart|Diagram|Plate|Scheme|Listing)\s+(?:\d+|[A-Z]\.\d+)")
            .unwrap()
    });

    for region in regions {
        let mut best_start: Option<(usize, f32)> = None;
        for (i, sp) in spans.iter().enumerate() {
            if claimed[i] || sp.is_invisible || !re.is_match(sp.text.trim()) {
                continue;
            }
            let horiz_overlap =
                sp.rect.x1 >= region.rect.x0 - 0.08 && sp.rect.x0 <= region.rect.x1 + 0.08;
            if !horiz_overlap {
                continue;
            }
            let dist = if sp.rect.y0 >= region.rect.y1 - 0.005 {
                sp.rect.y0 - region.rect.y1
            } else if region.rect.y0 >= sp.rect.y1 - 0.005 {
                region.rect.y0 - sp.rect.y1
            } else {
                continue;
            };
            if dist <= 0.06 && best_start.is_none_or(|(_, d)| dist < d) {
                best_start = Some((i, dist));
            }
        }

        let Some((first_idx, _)) = best_start else {
            continue;
        };

        let mut cap_rect = spans[first_idx].rect;
        let mut cap_parts = vec![spans[first_idx].text.trim().to_string()];
        claimed[first_idx] = true;
        let base_pt = spans[first_idx].font_size_pt;

        // Gather wrapped continuation lines directly below the caption start
        let mut cont: Vec<usize> = spans
            .iter()
            .enumerate()
            .filter(|(i, s)| {
                !claimed[*i]
                    && !s.is_invisible
                    && (s.font_size_pt - base_pt).abs() <= 1.2
                    && s.rect.y0 >= cap_rect.y0
                    && s.rect.y0 <= cap_rect.y1 + 0.025
                    && s.rect.x0 >= cap_rect.x0 - 0.03
                    && s.rect.x1 <= region.rect.x1 + 0.12
            })
            .map(|(i, _)| i)
            .collect();
        cont.sort_by(|&a, &b| spans[a].rect.y0.total_cmp(&spans[b].rect.y0));

        for ci in cont {
            if spans[ci].rect.y0 <= cap_rect.y1 + 0.018 {
                cap_rect = cap_rect.union(spans[ci].rect);
                cap_parts.push(spans[ci].text.trim().to_string());
                claimed[ci] = true;
            }
        }

        region.caption_rect = Some(cap_rect);
        region.caption_text = Some(cap_parts.join(" "));
    }
}

fn mask_spans_in_rect(spans: &[RawTextSpan], rect: NormRect, claimed: &mut [bool]) {
    for (i, sp) in spans.iter().enumerate() {
        if rect.contains_center(sp.rect) {
            claimed[i] = true;
        }
    }
}

fn mark_contained(rects: &[NormRect], container: NormRect, marked: &mut [bool]) {
    for (i, &r) in rects.iter().enumerate() {
        if container.contains_center(r) {
            marked[i] = true;
        }
    }
}

fn mark_contained_paths(paths: &[&RawPathObj], container: NormRect, marked: &mut [bool]) {
    for (i, p) in paths.iter().enumerate() {
        if container.contains_center(p.rect) {
            marked[i] = true;
        }
    }
}

fn trim_white_borders(rgba: &[u8], width: u32, height: u32, padding: u32) -> (Vec<u8>, u32, u32, bool) {
    if width == 0 || height == 0 || rgba.len() < (width * height * 4) as usize {
        return (rgba.to_vec(), width, height, false);
    }

    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let (r, g, b, a) = (rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]);
            if a >= 16 && (r <= 245 || g <= 245 || b <= 245) {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                found = true;
            }
        }
    }

    if !found {
        return (rgba.to_vec(), width, height, false);
    }

    let x0 = min_x.saturating_sub(padding);
    let y0 = min_y.saturating_sub(padding);
    let x1 = (max_x + 1 + padding).min(width);
    let y1 = (max_y + 1 + padding).min(height);
    let out_w = x1 - x0;
    let out_h = y1 - y0;

    let mut out = Vec::with_capacity((out_w * out_h * 4) as usize);
    for y in y0..y1 {
        let row_start = ((y * width + x0) * 4) as usize;
        let row_end = row_start + (out_w * 4) as usize;
        out.extend_from_slice(&rgba[row_start..row_end]);
    }
    (out, out_w, out_h, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PageOrigin, RawImageObj};

    fn make_rgba(w: u32, h: u32, bg: [u8; 4], fg: Option<(u32, u32, [u8; 4])>) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let px = if let Some((fx0, fx1, color)) = fg {
                    if x >= fx0 && x < fx1 && y >= 12 && y < h.saturating_sub(12) {
                        color
                    } else {
                        bg
                    }
                } else {
                    bg
                };
                buf[idx..idx + 4].copy_from_slice(&px);
            }
        }
        buf
    }

    fn span(text: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> RawTextSpan {
        RawTextSpan {
            text: text.to_string(),
            rect: NormRect::new_clamped(x0, y0, x1, y1),
            font_size_pt: 11.0,
            font_name: "Literata".to_string(),
            is_bold: false,
            is_italic: false,
            is_monospace: false,
            is_invisible: false,
            rotation_deg: 0.0,
        }
    }

    fn test_dict() -> HashSet<String> {
        [
            "note", "that", "offline", "reading", "works", "without", "any", "network",
            "access", "whatsoever", "this", "callout", "explains", "important", "details",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    }

    #[test]
    fn classifies_dark_mode_inversion() {
        // Equations always invert
        let eq_rgba = make_rgba(40, 40, [0, 0, 0, 255], None);
        assert!(should_invert_in_dark_mode(&eq_rgba, 40, 40, HybridKind::Equation));

        // Monochrome diagram on white background -> invert
        let diagram = make_rgba(40, 40, [255, 255, 255, 255], Some((14, 26, [20, 20, 20, 255])));
        assert!(should_invert_in_dark_mode(&diagram, 40, 40, HybridKind::Figure));

        // Colorful chart/photo on white background -> do NOT invert
        let photo = make_rgba(40, 40, [255, 255, 255, 255], Some((12, 28, [220, 40, 40, 255])));
        assert!(!should_invert_in_dark_mode(&photo, 40, 40, HybridKind::Figure));
    }

    #[test]
    fn callout_box_guard_rejects_prose_boxes_and_keeps_diagrams() {
        let dict = test_dict();
        let mut page = RawPage {
            page_index: 0,
            width_pt: 612.0,
            height_pt: 792.0,
            spans: vec![
                span("Note that offline reading works without any network", 0.12, 0.22, 0.88, 0.24),
                span("access whatsoever this callout explains important details", 0.12, 0.25, 0.88, 0.27),
                span("Figure 1: System Diagram", 0.20, 0.72, 0.55, 0.74),
            ],
            horizontal_rules: Vec::new(),
            images: vec![RawImageObj {
                rect: NormRect::new_clamped(0.20, 0.50, 0.80, 0.70),
                pixel_width: 400,
                pixel_height: 200,
            }],
            paths: vec![RawPathObj {
                rect: NormRect::new_clamped(0.10, 0.20, 0.90, 0.30),
                is_stroked: true,
                is_filled: false,
                is_horizontal_rule: false,
                is_vertical_rule: false,
                segment_count: 4,
            }],
            max_image_coverage: 0.12,
            origin: PageOrigin::DigitalPdf,
        };

        let regions = detect_hybrid_regions(&mut page, &dict);
        // Callout box was rejected (its 2 prose spans remain in page.spans),
        // while the raster figure + paired caption were extracted and masked.
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].kind, HybridKind::Figure);
        assert_eq!(regions[0].caption_text.as_deref(), Some("Figure 1: System Diagram"));
        assert_eq!(page.spans.len(), 2);
    }

    #[test]
    fn detects_ruled_table_borderless_table_and_equation() {
        let dict = test_dict();
        let mut eq_span = span("∫ f(x) dx = ∑ a_n", 0.36, 0.42, 0.58, 0.45);
        eq_span.font_name = "CMMI10".to_string();
        let eq_num = span("(1.2)", 0.80, 0.425, 0.86, 0.445);

        let mut page = RawPage {
            page_index: 2,
            width_pt: 612.0,
            height_pt: 792.0,
            spans: vec![
                // Borderless 3x3 table rows
                span("Name", 0.10, 0.15, 0.18, 0.17),
                span("Value", 0.40, 0.15, 0.48, 0.17),
                span("Unit", 0.70, 0.15, 0.78, 0.17),
                span("Alpha", 0.10, 0.18, 0.18, 0.20),
                span("12.4", 0.40, 0.18, 0.47, 0.20),
                span("ms", 0.70, 0.18, 0.75, 0.20),
                span("Beta", 0.10, 0.21, 0.17, 0.23),
                span("98.6", 0.40, 0.21, 0.47, 0.23),
                span("Hz", 0.70, 0.21, 0.75, 0.23),
                // Display equation
                eq_span,
                eq_num,
                // Ruled table cell
                span("Cell", 0.18, 0.62, 0.25, 0.64),
            ],
            horizontal_rules: vec![
                RawHorizontalRule { x0: 0.15, x1: 0.85, y: 0.60 },
                RawHorizontalRule { x0: 0.15, x1: 0.85, y: 0.70 },
            ],
            images: Vec::new(),
            paths: vec![
                RawPathObj {
                    rect: NormRect::new_clamped(0.15, 0.60, 0.151, 0.70),
                    is_stroked: true,
                    is_filled: false,
                    is_horizontal_rule: false,
                    is_vertical_rule: true,
                    segment_count: 1,
                },
                RawPathObj {
                    rect: NormRect::new_clamped(0.85, 0.60, 0.851, 0.70),
                    is_stroked: true,
                    is_filled: false,
                    is_horizontal_rule: false,
                    is_vertical_rule: true,
                    segment_count: 1,
                },
            ],
            max_image_coverage: 0.0,
            origin: PageOrigin::DigitalPdf,
        };

        let regions = detect_hybrid_regions(&mut page, &dict);
        assert_eq!(regions.len(), 3);
        assert_eq!(regions[0].kind, HybridKind::Table);
        assert_eq!(regions[1].kind, HybridKind::Equation);
        assert!(regions[1].invert_in_dark_mode);
        assert_eq!(regions[2].kind, HybridKind::Table);
        assert!(page.spans.is_empty());
    }

    #[test]
    fn crops_trims_and_encodes_webp_asset_at_240_dpi() -> Result<()> {
        use crate::backend::RgbaBuffer;
        use crate::model::OutlineEntry;

        struct MockBackend;
        impl PdfBackend for MockBackend {
            fn page_count(&self) -> Result<u32> { Ok(1) }
            fn extract_outline(&self) -> Result<Vec<OutlineEntry>> { Ok(Vec::new()) }
            fn extract_page_geometry(&self, _: u32) -> Result<RawPage> { unreachable!() }
            fn render_page_region(&self, _: u32, _: Option<NormRect>, dpi: u16) -> Result<RgbaBuffer> {
                assert_eq!(dpi, 240);
                // 64x64 white canvas with a 20x20 dark monochrome box in the center
                let mut bytes = vec![255u8; 64 * 64 * 4];
                for y in 22..42 {
                    for x in 22..42 {
                        let i = (y * 64 + x) * 4;
                        bytes[i] = 10;
                        bytes[i + 1] = 10;
                        bytes[i + 2] = 10;
                    }
                }
                Ok(RgbaBuffer { width: 64, height: 64, bytes })
            }
        }

        let test_dir = std::env::temp_dir().join(format!("vellum_hybrid_test_{}", std::process::id()));
        if test_dir.exists() {
            fs::remove_dir_all(&test_dir)?;
        }

        let mut page = RawPage {
            page_index: 3,
            width_pt: 612.0,
            height_pt: 792.0,
            spans: Vec::new(),
            horizontal_rules: Vec::new(),
            images: vec![RawImageObj {
                rect: NormRect::new_clamped(0.2, 0.3, 0.8, 0.6),
                pixel_width: 300,
                pixel_height: 200,
            }],
            paths: Vec::new(),
            max_image_coverage: 0.18,
            origin: PageOrigin::DigitalPdf,
        };

        let out = extract_hybrid_regions_for_page(&MockBackend, &mut page, &test_dir, &test_dict())?;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].asset_path, "assets/fig_p3_0.webp");
        assert!(out[0].region.invert_in_dark_mode);
        let webp_bytes = fs::read(test_dir.join(&out[0].asset_path))?;
        assert_eq!(&webp_bytes[0..4], b"RIFF");
        // Trimmed 20x20 + 8px padding on each side => 36x36 (aspect ratio 1.0)
        assert!((out[0].aspect_ratio - 1.0).abs() < 0.01);

        fs::remove_dir_all(&test_dir)?;
        Ok(())
    }

    #[test]
    fn tiled_background_images_never_turn_book_prose_or_headings_into_screenshots() {
        struct UnloadedDict;
        impl WordDictionary for UnloadedDict {
            fn is_available(&self) -> bool {
                false
            }
            fn contains_word(&self, _: &str) -> bool {
                false
            }
        }

        // Simulate a Quartz/Kindle PDF page with 3x3 tiled white background images
        // covering [0..1, 0..1], a chapter heading, and body prose paragraphs.
        let mut tiles = Vec::new();
        let xs = [(0.0, 0.90), (0.90, 1.0)];
        let ys = [(0.0, 0.70), (0.70, 1.0)];
        for (x0, x1) in xs {
            for (y0, y1) in ys {
                tiles.push(RawImageObj {
                    rect: NormRect::new_clamped(x0, y0, x1, y1),
                    pixel_width: 512,
                    pixel_height: 512,
                });
            }
        }

        let mut page = RawPage {
            page_index: 6,
            width_pt: 612.0,
            height_pt: 792.0,
            spans: vec![
                span("Lispenard Street", 0.30, 0.18, 0.70, 0.22),
                span("The eleventh apartment had only one closet, but it did have", 0.12, 0.32, 0.88, 0.34),
                span("a sliding glass door that opened onto a small balcony.", 0.12, 0.35, 0.88, 0.37),
            ],
            horizontal_rules: Vec::new(),
            images: tiles,
            paths: Vec::new(),
            max_image_coverage: 0.63,
            origin: PageOrigin::DigitalPdf,
        };

        let regions = detect_hybrid_regions(&mut page, &UnloadedDict);
        assert!(regions.is_empty(), "expected 0 screenshots, got {:?}", regions.len());
        assert_eq!(page.spans.len(), 3, "all text spans must remain intact for reflow");
    }
}
