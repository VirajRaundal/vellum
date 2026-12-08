use crate::model::{NormRect, PageOrigin, RawPage, RawTextSpan};

#[derive(Debug, Clone)]
pub struct OcrWordBox {
    pub text: String,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub confidence: f32,
}

#[derive(Debug, Clone)]
pub struct OcrPageInput {
    pub page_index: u32,
    pub page_width_pt: f32,
    pub page_height_pt: f32,
    pub words: Vec<OcrWordBox>,
}

pub fn synthesize_raw_page_from_ocr(input: OcrPageInput) -> RawPage {
    let page_w = input.page_width_pt.max(1.0);
    let page_h = input.page_height_pt.max(1.0);

    // 1. Filter empty strings and low-confidence single-character dust speckles
    let mut boxes: Vec<OcrWordBox> = input
        .words
        .into_iter()
        .filter_map(|mut w| {
            let trimmed = w.text.trim().to_string();
            if trimmed.is_empty() {
                return None;
            }
            let box_h = (w.y1 - w.y0).abs();
            if trimmed.chars().count() == 1 && w.confidence < 0.45 && box_h < 0.008 {
                return None;
            }
            w.text = trimmed;
            Some(w)
        })
        .collect();

    if boxes.is_empty() {
        return RawPage {
            page_index: input.page_index,
            width_pt: page_w,
            height_pt: page_h,
            spans: Vec::new(),
            horizontal_rules: Vec::new(),
            images: Vec::new(),
            paths: Vec::new(),
            max_image_coverage: 0.0,
            origin: PageOrigin::OfflineOcr,
        };
    }

    // 2. De-skew tilted scan boxes when median line slope sits in [0.005, 0.12] radians
    let lines = cluster_rough_lines(&boxes);
    let mut slopes: Vec<f32> = lines
        .iter()
        .filter(|line| line.len() >= 3)
        .filter_map(|line| {
            let first = &boxes[line[0]];
            let last = &boxes[*line.last()?];
            let dx = ((last.x0 + last.x1) * 0.5) - ((first.x0 + first.x1) * 0.5);
            let dy = ((last.y0 + last.y1) * 0.5) - ((first.y0 + first.y1) * 0.5);
            if dx > 0.15 {
                Some(dy / dx)
            } else {
                None
            }
        })
        .collect();

    if !slopes.is_empty() {
        slopes.sort_by(f32::total_cmp);
        let median_slope = slopes[slopes.len() / 2];
        let abs_slope = median_slope.abs();
        if (0.005..=0.12).contains(&abs_slope) {
            let angle = -median_slope.atan();
            let (sin_a, cos_a) = angle.sin_cos();
            for b in &mut boxes {
                let cx = (b.x0 + b.x1) * 0.5 - 0.5;
                let cy = (b.y0 + b.y1) * 0.5 - 0.5;
                let rx = cx * cos_a - cy * sin_a + 0.5;
                let ry = cx * sin_a + cy * cos_a + 0.5;
                let hw = (b.x1 - b.x0).abs() * 0.5;
                let hh = (b.y1 - b.y0).abs() * 0.5;
                b.x0 = (rx - hw).clamp(0.0, 1.0);
                b.x1 = (rx + hw).clamp(0.0, 1.0);
                b.y0 = (ry - hh).clamp(0.0, 1.0);
                b.y1 = (ry + hh).clamp(0.0, 1.0);
            }
        }
    }

    // 3. Re-cluster rough lines & compute 75th-percentile line height -> synthetic 0.5pt font size
    let final_lines = cluster_rough_lines(&boxes);
    let mut line_heights: Vec<f32> = final_lines
        .iter()
        .map(|indices| {
            let mut word_hs: Vec<f32> = indices
                .iter()
                .map(|&i| (boxes[i].y1 - boxes[i].y0).abs().max(0.004))
                .collect();
            word_hs.sort_by(f32::total_cmp);
            let idx = ((word_hs.len().saturating_sub(1)) as f32 * 0.75).round() as usize;
            word_hs[idx]
        })
        .collect();

    line_heights.sort_by(f32::total_cmp);
    let p75_idx = ((line_heights.len().saturating_sub(1)) as f32 * 0.75).round() as usize;
    let p75_h = line_heights.get(p75_idx).copied().unwrap_or(0.020);
    let raw_pt = (p75_h * page_h * 0.78).clamp(6.0, 48.0);
    let synthetic_font_pt = (raw_pt * 2.0).round() / 2.0;

    let spans = boxes
        .into_iter()
        .map(|b| RawTextSpan {
            text: b.text,
            rect: NormRect::new_clamped(b.x0, b.y0, b.x1, b.y1),
            font_size_pt: synthetic_font_pt,
            font_name: "OCR-Synthetic".to_string(),
            is_bold: false,
            is_italic: false,
            is_monospace: false,
            is_invisible: false,
            rotation_deg: 0.0,
        })
        .collect();

    RawPage {
        page_index: input.page_index,
        width_pt: page_w,
        height_pt: page_h,
        spans,
        horizontal_rules: Vec::new(),
        images: Vec::new(),
        paths: Vec::new(),
        max_image_coverage: 0.0,
        origin: PageOrigin::OfflineOcr,
    }
}

fn cluster_rough_lines(boxes: &[OcrWordBox]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        let ya = (boxes[a].y0 + boxes[a].y1) * 0.5;
        let yb = (boxes[b].y0 + boxes[b].y1) * 0.5;
        ya.total_cmp(&yb).then_with(|| boxes[a].x0.total_cmp(&boxes[b].x0))
    });

    let mut lines: Vec<(f32, f32, Vec<usize>)> = Vec::new();
    for idx in order {
        let b = &boxes[idx];
        let matched = lines.iter_mut().rev().take(6).find(|(y0, y1, _)| {
            let overlap = (y1.min(b.y1) - y0.max(b.y0)).max(0.0);
            let min_h = (*y1 - *y0).min(b.y1 - b.y0).max(0.0001);
            (overlap / min_h) > 0.45
        });
        if let Some((y0, y1, vec_idx)) = matched {
            *y0 = y0.min(b.y0);
            *y1 = y1.max(b.y1);
            vec_idx.push(idx);
        } else {
            lines.push((b.y0, b.y1, vec![idx]));
        }
    }

    lines
        .into_iter()
        .map(|(_, _, mut idxs)| {
            idxs.sort_by(|&a, &b| boxes[a].x0.total_cmp(&boxes[b].x0));
            idxs
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_dust_speckles_deskews_tilted_scans_and_quantizes_font_pt() {
        // 4 tilted words along a +0.04 slope plus 1 low-confidence dust speckle
        let slope = 0.04f32;
        let words = vec![
            OcrWordBox {
                text: ".".into(),
                x0: 0.05,
                y0: 0.10,
                x1: 0.053,
                y1: 0.104,
                confidence: 0.25,
            },
            OcrWordBox {
                text: "Scanned".into(),
                x0: 0.10,
                y0: 0.20 + 0.10 * slope,
                x1: 0.22,
                y1: 0.22 + 0.10 * slope,
                confidence: 0.94,
            },
            OcrWordBox {
                text: "text".into(),
                x0: 0.25,
                y0: 0.20 + 0.25 * slope,
                x1: 0.34,
                y1: 0.22 + 0.25 * slope,
                confidence: 0.92,
            },
            OcrWordBox {
                text: "is".into(),
                x0: 0.37,
                y0: 0.20 + 0.37 * slope,
                x1: 0.41,
                y1: 0.22 + 0.37 * slope,
                confidence: 0.95,
            },
            OcrWordBox {
                text: "clean".into(),
                x0: 0.44,
                y0: 0.20 + 0.44 * slope,
                x1: 0.56,
                y1: 0.22 + 0.44 * slope,
                confidence: 0.96,
            },
        ];

        let raw = synthesize_raw_page_from_ocr(OcrPageInput {
            page_index: 2,
            page_width_pt: 612.0,
            page_height_pt: 792.0,
            words,
        });

        assert_eq!(raw.origin, PageOrigin::OfflineOcr);
        assert_eq!(raw.spans.len(), 4);
        assert!(raw.spans.iter().all(|s| s.text != "."));

        // After de-skew, first and last word centers should be closely aligned horizontally
        let y_diff = (raw.spans[0].rect.y_center() - raw.spans[3].rect.y_center()).abs();
        assert!(y_diff < 0.005, "expected deskewed y_diff < 0.005, got {y_diff}");

        // Font size quantized to 0.5pt increments: ~0.02 * 792 * 0.78 = 12.35 -> 12.5pt
        let pt = raw.spans[0].font_size_pt;
        assert!(((pt * 2.0) - (pt * 2.0).round()).abs() < 1e-6);
        assert!((pt - 12.5).abs() <= 0.5, "got {pt}");
    }
}
