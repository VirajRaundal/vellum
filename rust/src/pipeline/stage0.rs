use crate::model::{NormRect, RawHorizontalRule, RawPage, RawTextSpan, SpanStyle};
use std::cmp::Ordering;

#[derive(Debug, Clone)]
pub struct VisualSpan {
    pub text: String,
    pub rect: NormRect,
    pub font_size_pt: f32,
    pub style: SpanStyle,
}

#[derive(Debug, Clone)]
pub struct VisualLine {
    pub page_index: u32,
    pub column_index: u8,
    pub rect: NormRect,
    pub dominant_font_pt: f32,
    pub is_monospace: bool,
    pub is_bold: bool,
    pub spans: Vec<VisualSpan>,
    pub separated_by_rule: bool,
}

impl VisualLine {
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for sp in &self.spans {
            out.push_str(&sp.text);
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct PageLines {
    pub page_index: u32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub lines: Vec<VisualLine>,
}

#[derive(Debug, Clone)]
pub struct Stage0Config {
    pub max_watermark_rotation_deg: f32,
    pub allow_multi_column: bool,
    pub min_gutter_width_norm: f32,
    pub min_gutter_vertical_cov: f32,
    pub space_gap_em_ratio: f32,
}

impl Default for Stage0Config {
    fn default() -> Self {
        Self {
            max_watermark_rotation_deg: 10.0,
            allow_multi_column: true,
            min_gutter_width_norm: 0.020,
            min_gutter_vertical_cov: 0.65,
            space_gap_em_ratio: 0.22,
        }
    }
}

pub fn process_raw_page(mut page: RawPage, config: &Stage0Config) -> PageLines {
    page.spans.retain(|sp| {
        !sp.is_invisible
            && !sp.text.trim().is_empty()
            && sp.rect.x1 > 0.0
            && sp.rect.x0 < 1.0
            && sp.rect.y1 > 0.0
            && sp.rect.y0 < 1.0
            && sp.rect.width() > 0.0
            && sp.rect.height() > 0.0
    });

    if page.spans.is_empty() {
        return PageLines {
            page_index: page.page_index,
            width_pt: page.width_pt,
            height_pt: page.height_pt,
            lines: Vec::new(),
        };
    }

    normalize_sideways_page(&mut page);

    page.spans.retain(|sp| {
        let deg = normalize_angle_180(sp.rotation_deg).abs();
        deg <= config.max_watermark_rotation_deg
    });

    let zones = if config.allow_multi_column {
        segment_page_into_ordered_zones(&page.spans, config)
    } else {
        vec![ReadingZone {
            column_index: 0,
            spans: page.spans.clone(),
        }]
    };

    let mut lines = Vec::new();
    for zone in zones {
        let mut zone_lines = group_zone_into_visual_lines(
            page.page_index,
            zone.column_index,
            zone.spans,
            page.width_pt,
            &page.horizontal_rules,
            config,
        );
        lines.append(&mut zone_lines);
    }

    PageLines {
        page_index: page.page_index,
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        lines,
    }
}

fn normalize_angle_180(deg: f32) -> f32 {
    let mut a = deg % 360.0;
    if a > 180.0 {
        a -= 360.0;
    } else if a < -180.0 {
        a += 360.0;
    }
    a
}

fn normalize_sideways_page(page: &mut RawPage) {
    let mut total_chars = 0usize;
    let mut rot_pos90_chars = 0usize;
    let mut rot_neg90_chars = 0usize;

    for sp in &page.spans {
        let w = sp.text.chars().filter(|c| !c.is_whitespace()).count();
        total_chars += w;
        let deg = normalize_angle_180(sp.rotation_deg);
        if (deg - 90.0).abs() <= 10.0 {
            rot_pos90_chars += w;
        } else if (deg + 90.0).abs() <= 10.0 {
            rot_neg90_chars += w;
        }
    }

    if total_chars == 0 {
        return;
    }

    let ratio_pos = rot_pos90_chars as f32 / total_chars as f32;
    let ratio_neg = rot_neg90_chars as f32 / total_chars as f32;

    if ratio_pos >= 0.70 {
        std::mem::swap(&mut page.width_pt, &mut page.height_pt);
        for sp in &mut page.spans {
            let r = sp.rect;
            sp.rect = NormRect::new_clamped(r.y0, 1.0 - r.x1, r.y1, 1.0 - r.x0);
            sp.rotation_deg = normalize_angle_180(sp.rotation_deg - 90.0);
        }
        page.horizontal_rules.clear();
    } else if ratio_neg >= 0.70 {
        std::mem::swap(&mut page.width_pt, &mut page.height_pt);
        for sp in &mut page.spans {
            let r = sp.rect;
            sp.rect = NormRect::new_clamped(1.0 - r.y1, r.x0, 1.0 - r.y0, r.x1);
            sp.rotation_deg = normalize_angle_180(sp.rotation_deg + 90.0);
        }
        page.horizontal_rules.clear();
    }
}

#[derive(Debug)]
struct ReadingZone {
    column_index: u8,
    spans: Vec<RawTextSpan>,
}

const PROJECTION_BINS: usize = 200;

fn segment_page_into_ordered_zones(
    spans: &[RawTextSpan],
    config: &Stage0Config,
) -> Vec<ReadingZone> {
    let body_spans: Vec<&RawTextSpan> = spans
        .iter()
        .filter(|s| s.rect.y_center() >= 0.12 && s.rect.y_center() <= 0.88)
        .collect();

    let col_candidates: Vec<&RawTextSpan> = body_spans
        .iter()
        .copied()
        .filter(|s| s.rect.width() <= 0.52)
        .collect();

    if col_candidates.len() < 6 {
        return vec![ReadingZone {
            column_index: 0,
            spans: spans.to_vec(),
        }];
    }

    let split_xs = detect_column_gutters(&col_candidates, config);
    if split_xs.is_empty() {
        return vec![ReadingZone {
            column_index: 0,
            spans: spans.to_vec(),
        }];
    }

    let mut sorted_all: Vec<RawTextSpan> = spans.to_vec();
    sorted_all.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0));

    let mut zones: Vec<ReadingZone> = Vec::new();
    let mut current_col_buckets: Vec<Vec<RawTextSpan>> = vec![Vec::new(); split_xs.len() + 1];

    let flush_columns = |buckets: &mut Vec<Vec<RawTextSpan>>, out: &mut Vec<ReadingZone>| {
        for (col_idx, bucket) in buckets.iter_mut().enumerate() {
            if !bucket.is_empty() {
                out.push(ReadingZone {
                    column_index: col_idx as u8,
                    spans: std::mem::take(bucket),
                });
            }
        }
    };

    for sp in sorted_all {
        let crosses_gutter = split_xs
            .iter()
            .any(|&gx| sp.rect.x0 < gx - 0.008 && sp.rect.x1 > gx + 0.008);
        let in_header_footer_edge = sp.rect.y_center() < 0.11 || sp.rect.y_center() > 0.89;

        if crosses_gutter || in_header_footer_edge {
            flush_columns(&mut current_col_buckets, &mut zones);

            let merge_with_prev = zones.last().is_some_and(|z| {
                z.column_index == 0
                    && z.spans.last().is_some_and(|prev| {
                        let same_edge = (prev.rect.y_center() < 0.11) == (sp.rect.y_center() < 0.11)
                            && (prev.rect.y_center() > 0.89) == (sp.rect.y_center() > 0.89);
                        same_edge && (sp.rect.y0 - prev.rect.y1).abs() < 0.06
                    })
            });

            if merge_with_prev {
                zones.last_mut().unwrap().spans.push(sp);
            } else {
                zones.push(ReadingZone {
                    column_index: 0,
                    spans: vec![sp],
                });
            }
        } else {
            let cx = sp.rect.x_center();
            let col_idx = split_xs
                .iter()
                .position(|&gx| cx < gx)
                .unwrap_or(split_xs.len());
            current_col_buckets[col_idx].push(sp);
        }
    }

    flush_columns(&mut current_col_buckets, &mut zones);
    zones
}

fn detect_column_gutters(candidates: &[&RawTextSpan], config: &Stage0Config) -> Vec<f32> {
    let mut bins = [0u32; PROJECTION_BINS];
    let mut active_y_min = 1.0f32;
    let mut active_y_max = 0.0f32;

    for sp in candidates {
        active_y_min = active_y_min.min(sp.rect.y0);
        active_y_max = active_y_max.max(sp.rect.y1);

        let b0 = ((sp.rect.x0 * PROJECTION_BINS as f32).floor() as usize).min(PROJECTION_BINS - 1);
        let b1 = ((sp.rect.x1 * PROJECTION_BINS as f32).ceil() as usize).min(PROJECTION_BINS);
        for bin in &mut bins[b0..b1.max(b0 + 1).min(PROJECTION_BINS)] {
            *bin += 1;
        }
    }

    let active_body_height = (active_y_max - active_y_min).max(0.001);
    let min_valley_bins = (config.min_gutter_width_norm * PROJECTION_BINS as f32).ceil() as usize;

    let scan_start = (0.28 * PROJECTION_BINS as f32) as usize;
    let scan_end = (0.72 * PROJECTION_BINS as f32) as usize;

    let mut valleys: Vec<(usize, usize)> = Vec::new();
    let mut cur_start: Option<usize> = None;

    for (b, &count) in bins.iter().enumerate().take(scan_end).skip(scan_start) {
        if count == 0 {
            if cur_start.is_none() {
                cur_start = Some(b);
            }
        } else if let Some(s) = cur_start.take() {
            if b - s >= min_valley_bins {
                valleys.push((s, b));
            }
        }
    }
    if let Some(s) = cur_start {
        if scan_end - s >= min_valley_bins {
            valleys.push((s, scan_end));
        }
    }

    let mut confirmed_splits = Vec::new();
    for (v_start, v_end) in valleys {
        let gutter_center = ((v_start + v_end) as f32 * 0.5) / PROJECTION_BINS as f32;
        if confirmed_splits
            .last()
            .is_some_and(|&prev: &f32| (gutter_center - prev).abs() < 0.18)
        {
            continue;
        }

        let (left_cov, left_cnt) = vertical_coverage_on_side(candidates, 0.0, gutter_center);
        let (right_cov, right_cnt) = vertical_coverage_on_side(candidates, gutter_center, 1.0);

        if left_cnt >= 3
            && right_cnt >= 3
            && (left_cov / active_body_height) >= config.min_gutter_vertical_cov
            && (right_cov / active_body_height) >= config.min_gutter_vertical_cov
        {
            confirmed_splits.push(gutter_center);
        }
    }

    if confirmed_splits.len() > 2 {
        confirmed_splits.truncate(2);
    }
    confirmed_splits
}

fn vertical_coverage_on_side(candidates: &[&RawTextSpan], x_min: f32, x_max: f32) -> (f32, usize) {
    let mut y_min = 1.0f32;
    let mut y_max = 0.0f32;
    let mut count = 0usize;
    for sp in candidates {
        let cx = sp.rect.x_center();
        if cx >= x_min && cx <= x_max {
            y_min = y_min.min(sp.rect.y0);
            y_max = y_max.max(sp.rect.y1);
            count += 1;
        }
    }
    if count == 0 {
        (0.0, 0)
    } else {
        ((y_max - y_min).max(0.0), count)
    }
}

struct LineCluster {
    rect: NormRect,
    spans: Vec<RawTextSpan>,
    dominant_font_pt: f32,
}

impl LineCluster {
    fn new(sp: RawTextSpan) -> Self {
        Self {
            rect: sp.rect,
            dominant_font_pt: sp.font_size_pt,
            spans: vec![sp],
        }
    }

    fn push(&mut self, sp: RawTextSpan) {
        self.rect = self.rect.union(sp.rect);
        self.spans.push(sp);
        let mut best_pt = self.dominant_font_pt;
        let mut best_weight = 0usize;
        for s in &self.spans {
            let w = s.text.chars().filter(|c| !c.is_whitespace()).count();
            if w > best_weight {
                best_weight = w;
                best_pt = s.font_size_pt;
            }
        }
        self.dominant_font_pt = best_pt;
    }

    fn total_chars(&self) -> usize {
        self.spans.iter().map(|s| s.text.trim().chars().count()).sum()
    }
}

fn group_zone_into_visual_lines(
    page_index: u32,
    column_index: u8,
    mut spans: Vec<RawTextSpan>,
    page_width_pt: f32,
    horizontal_rules: &[RawHorizontalRule],
    config: &Stage0Config,
) -> Vec<VisualLine> {
    if spans.is_empty() {
        return Vec::new();
    }

    spans.sort_by(|a, b| {
        a.rect
            .y_center()
            .total_cmp(&b.rect.y_center())
            .then_with(|| a.rect.x0.total_cmp(&b.rect.x0))
    });

    let mut clusters: Vec<LineCluster> = Vec::new();
    for sp in spans {
        let mut matched_idx: Option<usize> = None;
        for (idx, cluster) in clusters.iter().enumerate().rev().take(6) {
            let overlap =
                (cluster.rect.y1.min(sp.rect.y1) - cluster.rect.y0.max(sp.rect.y0)).max(0.0);
            let min_h = cluster.rect.height().min(sp.rect.height()).max(0.0001);
            if (overlap / min_h) > 0.50 {
                matched_idx = Some(idx);
                break;
            }
        }
        if let Some(idx) = matched_idx {
            clusters[idx].push(sp);
        } else {
            clusters.push(LineCluster::new(sp));
        }
    }

    // Attach elevated superscripts/subscripts within 0.45 * line_height
    let absorbed = attach_superscript_clusters(&mut clusters);

    let mut final_lines = Vec::with_capacity(clusters.len());
    for (idx, mut cluster) in clusters.into_iter().enumerate() {
        if absorbed[idx] || cluster.spans.is_empty() {
            continue;
        }
        cluster.spans.sort_by(|a, b| a.rect.x0.total_cmp(&b.rect.x0));

        let host_yc = cluster.rect.y_center();
        let host_h = cluster.rect.height().max(0.004);
        let dom_pt = cluster.dominant_font_pt;

        let mut visual_spans: Vec<VisualSpan> = Vec::new();
        let mut mono_chars = 0usize;
        let mut bold_chars = 0usize;
        let mut total_chars = 0usize;

        for (s_idx, sp) in cluster.spans.iter().enumerate() {
            let is_elevated_sup =
                sp.font_size_pt <= dom_pt * 0.80 && sp.rect.y_center() < host_yc - (0.15 * host_h);

            let style = if is_elevated_sup {
                SpanStyle::Superscript
            } else if sp.is_monospace {
                SpanStyle::Monospace
            } else if sp.is_bold && sp.is_italic {
                SpanStyle::BoldItalic
            } else if sp.is_bold {
                SpanStyle::Bold
            } else if sp.is_italic {
                SpanStyle::Italic
            } else {
                SpanStyle::Normal
            };

            let weight = sp.text.chars().filter(|c| !c.is_whitespace()).count();
            total_chars += weight;
            if sp.is_monospace {
                mono_chars += weight;
            }
            if sp.is_bold {
                bold_chars += weight;
            }

            let mut insert_space = false;
            if s_idx > 0 {
                let prev = &cluster.spans[s_idx - 1];
                let gap_norm = sp.rect.x0 - prev.rect.x1;
                let ref_em_norm =
                    (prev.font_size_pt.min(sp.font_size_pt) / page_width_pt.max(1.0)).max(0.004);
                if !prev.text.ends_with(char::is_whitespace)
                    && !sp.text.starts_with(char::is_whitespace)
                    && !is_elevated_sup
                    && gap_norm > config.space_gap_em_ratio * ref_em_norm
                {
                    insert_space = true;
                }
            }

            if let Some(last) = visual_spans.last_mut() {
                if last.style == style {
                    if insert_space {
                        last.text.push(' ');
                    }
                    last.text.push_str(&sp.text);
                    last.rect = last.rect.union(sp.rect);
                    continue;
                } else if insert_space {
                    last.text.push(' ');
                }
            }

            visual_spans.push(VisualSpan {
                text: sp.text.clone(),
                rect: sp.rect,
                font_size_pt: sp.font_size_pt,
                style,
            });
        }

        let separated_by_rule = is_separated_by_horizontal_rule(cluster.rect, horizontal_rules);

        final_lines.push(VisualLine {
            page_index,
            column_index,
            rect: cluster.rect,
            dominant_font_pt: dom_pt,
            is_monospace: total_chars > 0 && mono_chars * 10 >= total_chars * 7,
            is_bold: total_chars > 0 && bold_chars * 10 >= total_chars * 7,
            spans: visual_spans,
            separated_by_rule,
        });
    }

    final_lines.sort_by(|a, b| {
        a.rect
            .y_center()
            .total_cmp(&b.rect.y_center())
            .then(Ordering::Equal)
    });
    final_lines
}

fn attach_superscript_clusters(clusters: &mut [LineCluster]) -> Vec<bool> {
    let mut absorbed = vec![false; clusters.len()];
    for i in 0..clusters.len() {
        if absorbed[i] || clusters[i].total_chars() > 5 {
            continue;
        }
        let tiny_rect = clusters[i].rect;
        let tiny_pt = clusters[i].dominant_font_pt;
        let best_host = (0..clusters.len())
            .filter(|&j| i != j && !absorbed[j] && clusters[j].total_chars() > 5)
            .filter_map(|j| {
                let host = &clusters[j];
                if tiny_pt > host.dominant_font_pt * 0.80 {
                    return None;
                }
                let h = host.rect.height().max(0.004);
                let yc = tiny_rect.y_center();
                let within_v = yc >= host.rect.y0 - 0.45 * h && yc <= host.rect.y1 + 0.45 * h;
                let horiz_prox =
                    tiny_rect.x1 >= host.rect.x0 - 0.02 && tiny_rect.x0 <= host.rect.x1 + 0.03;
                (within_v && horiz_prox).then(|| (j, (yc - host.rect.y_center()).abs()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));

        if let Some((host_idx, _)) = best_host {
            let moved = std::mem::take(&mut clusters[i].spans);
            for sp in moved {
                clusters[host_idx].spans.push(sp);
                clusters[host_idx].rect = clusters[host_idx].rect.union(tiny_rect);
            }
            absorbed[i] = true;
        }
    }
    absorbed
}

fn is_separated_by_horizontal_rule(line_rect: NormRect, rules: &[RawHorizontalRule]) -> bool {
    let yc = line_rect.y_center();
    let in_top = yc < 0.12;
    let in_bottom = yc > 0.88;
    if !in_top && !in_bottom {
        return false;
    }
    rules.iter().any(|rule| {
        if (rule.x1 - rule.x0) < 0.40 {
            return false;
        }
        if in_top {
            rule.y >= line_rect.y1 - 0.004 && rule.y <= line_rect.y1 + 0.030
        } else {
            rule.y <= line_rect.y0 + 0.004 && rule.y >= line_rect.y0 - 0.030
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PageOrigin;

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

    fn base_page(spans: Vec<RawTextSpan>, rules: Vec<RawHorizontalRule>) -> RawPage {
        RawPage {
            page_index: 0,
            width_pt: 612.0,
            height_pt: 792.0,
            spans,
            horizontal_rules: rules,
            images: Vec::new(),
            paths: Vec::new(),
            max_image_coverage: 0.0,
            origin: PageOrigin::DigitalPdf,
        }
    }

    #[test]
    fn filters_invisible_offpage_and_rotated_watermarks() {
        let mut invisible = span("HIDDEN OCR", 0.1, 0.3, 0.4, 0.32);
        invisible.is_invisible = true;

        let mut watermark = span("CONFIDENTIAL", 0.2, 0.4, 0.8, 0.5);
        watermark.rotation_deg = 45.0;

        let offpage = span("OFFPAGE", 1.05, 0.2, 1.2, 0.22);
        let body = span("Visible body text", 0.1, 0.2, 0.5, 0.22);

        let result = process_raw_page(
            base_page(vec![invisible, watermark, offpage, body], Vec::new()),
            &Stage0Config::default(),
        );
        assert_eq!(result.lines.len(), 1);
        assert_eq!(result.lines[0].plain_text(), "Visible body text");
    }

    #[test]
    fn orders_two_columns_with_spanning_title_and_footer() {
        let mut title = span("Paper Abstract Title", 0.15, 0.14, 0.85, 0.17);
        title.font_size_pt = 16.0;
        title.is_bold = true;

        let mut spans = vec![title];
        // 4 rows in left column (x: 0.08..0.44) and right column (x: 0.56..0.92)
        for row in 0..4 {
            let y0 = 0.24 + row as f32 * 0.14;
            let y1 = y0 + 0.025;
            spans.push(span(&format!("Left line {}", row + 1), 0.08, y0, 0.44, y1));
            spans.push(span(&format!("Right line {}", row + 1), 0.56, y0, 0.92, y1));
        }
        spans.push(span("Page 1 Footer", 0.40, 0.92, 0.60, 0.94));

        let result = process_raw_page(base_page(spans, Vec::new()), &Stage0Config::default());
        let texts: Vec<String> = result.lines.iter().map(VisualLine::plain_text).collect();

        assert_eq!(
            texts,
            vec![
                "Paper Abstract Title",
                "Left line 1",
                "Left line 2",
                "Left line 3",
                "Left line 4",
                "Right line 1",
                "Right line 2",
                "Right line 3",
                "Right line 4",
                "Page 1 Footer",
            ]
        );
        assert_eq!(result.lines[1].column_index, 0);
        assert_eq!(result.lines[5].column_index, 1);
    }

    #[test]
    fn handles_micro_kerning_synthetic_spaces_superscripts_and_rules() {
        let header = span("Running Header", 0.1, 0.05, 0.35, 0.07);
        // Tight kerning: "Hel" + "lo" (gap 0.001 < 0.22 * (11/612)=0.00395) -> "Hello"
        let s1 = span("Hel", 0.100, 0.200, 0.130, 0.220);
        let s2 = span("lo", 0.131, 0.200, 0.150, 0.220);
        // Word gap: "world" (gap 0.015 > 0.00395) -> "Hello world"
        let s3 = span("world", 0.165, 0.200, 0.215, 0.220);
        // Elevated superscript "1" on the same host line
        let mut sup = span("1", 0.216, 0.194, 0.223, 0.206);
        sup.font_size_pt = 7.0;

        let rule = RawHorizontalRule {
            x0: 0.08,
            x1: 0.92,
            y: 0.085,
        };

        let result = process_raw_page(
            base_page(vec![header, s1, s2, s3, sup], vec![rule]),
            &Stage0Config::default(),
        );
        assert_eq!(result.lines.len(), 2);

        // Header is separated by the horizontal rule
        assert_eq!(result.lines[0].plain_text(), "Running Header");
        assert!(result.lines[0].separated_by_rule);

        // Body line combines micro-kerned spans, inserts synthetic space, and preserves superscript
        assert_eq!(result.lines[1].plain_text(), "Hello world1");
        assert!(!result.lines[1].separated_by_rule);
        assert_eq!(result.lines[1].spans.len(), 2);
        assert_eq!(result.lines[1].spans[0].text, "Hello world");
        assert_eq!(result.lines[1].spans[0].style, SpanStyle::Normal);
        assert_eq!(result.lines[1].spans[1].text, "1");
        assert_eq!(result.lines[1].spans[1].style, SpanStyle::Superscript);
    }

    #[test]
    fn normalizes_sideways_90_degree_pages() {
        // +90° clockwise page: larger x in raw coordinates maps to smaller y (top) after rotation.
        let mut s1 = span("Rotated Heading", 0.70, 0.15, 0.73, 0.45);
        s1.rotation_deg = 90.0;
        let mut s2 = span("Rotated Body", 0.60, 0.15, 0.63, 0.45);
        s2.rotation_deg = 90.0;

        let result = process_raw_page(
            base_page(vec![s1, s2], Vec::new()),
            &Stage0Config::default(),
        );
        assert_eq!(result.width_pt, 792.0);
        assert_eq!(result.height_pt, 612.0);
        assert_eq!(result.lines.len(), 2);
        assert_eq!(result.lines[0].plain_text(), "Rotated Heading");
        assert_eq!(result.lines[1].plain_text(), "Rotated Body");
    }
}
