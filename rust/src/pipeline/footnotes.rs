use crate::model::{FootnotePayload, SpanStyle};
use crate::pipeline::stage0::PageLines;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Extracts bottom-of-page footnote clusters (font <= 0.85 * body_font_pt with a
/// leading marker), removes those lines from `pages`, emits `FootnotePayload`s,
/// and rewrites matching inline `SpanStyle::Superscript` spans on the same page
/// to `SpanStyle::FootnoteRef { footnote_id }`.
pub fn extract_and_link_footnotes(
    pages: &mut [PageLines],
    body_font_pt: f32,
) -> HashMap<String, FootnotePayload> {
    let mut all_footnotes = HashMap::new();
    let max_fn_pt = body_font_pt * 0.85;

    for page in pages {
        let mut fn_line_indices = Vec::new();
        let mut active: Option<(String, String)> = None;
        let mut page_markers: Vec<(String, String)> = Vec::new();

        for (idx, line) in page.lines.iter().enumerate() {
            let yc = line.rect.y_center();
            if yc < 0.62 || line.dominant_font_pt > max_fn_pt {
                continue;
            }

            let raw = line.plain_text();
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }

            if let Some((marker, rest)) = parse_footnote_start(trimmed) {
                if let Some((prev_m, prev_t)) = active.take() {
                    let id = format!("fn_p{}_{}", page.page_index, prev_m);
                    all_footnotes.insert(
                        id.clone(),
                        FootnotePayload {
                            marker: prev_m.clone(),
                            text: prev_t.trim().to_string(),
                            source_page: page.page_index,
                        },
                    );
                    page_markers.push((prev_m, id));
                }
                active = Some((marker, rest.to_string()));
                fn_line_indices.push(idx);
            } else if let Some((_, ref mut body)) = active {
                // Avoid swallowing bottom-edge standalone page numbers
                if yc > 0.89 && trimmed.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if !body.is_empty() {
                    body.push(' ');
                }
                body.push_str(trimmed);
                fn_line_indices.push(idx);
            }
        }

        if let Some((prev_m, prev_t)) = active.take() {
            let id = format!("fn_p{}_{}", page.page_index, prev_m);
            all_footnotes.insert(
                id.clone(),
                FootnotePayload {
                    marker: prev_m.clone(),
                    text: prev_t.trim().to_string(),
                    source_page: page.page_index,
                },
            );
            page_markers.push((prev_m, id));
        }

        if fn_line_indices.is_empty() {
            continue;
        }

        let mut remove_flags = vec![false; page.lines.len()];
        for idx in fn_line_indices {
            remove_flags[idx] = true;
        }
        let mut cur = 0usize;
        page.lines.retain(|_| {
            let keep = !remove_flags[cur];
            cur += 1;
            keep
        });

        for line in &mut page.lines {
            for sp in &mut line.spans {
                if sp.style != SpanStyle::Superscript {
                    continue;
                }
                let cleaned = sp
                    .text
                    .trim()
                    .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '.'));
                if let Some((_, fn_id)) = page_markers.iter().find(|(m, _)| m == cleaned) {
                    sp.style = SpanStyle::FootnoteRef {
                        footnote_id: fn_id.clone(),
                    };
                }
            }
        }
    }

    all_footnotes
}

fn parse_footnote_start(trimmed: &str) -> Option<(String, &str)> {
    static FN_RE: OnceLock<Regex> = OnceLock::new();
    let re = FN_RE.get_or_init(|| {
        Regex::new(r"^[\(\[]?(\d{1,3}|[*†‡])[\)\].]?\s+(.+)$").unwrap()
    });
    let caps = re.captures(trimmed)?;
    let marker = caps.get(1)?.as_str().to_string();
    let rest = caps.get(2)?.as_str().trim();
    if rest.len() < 4 {
        return None;
    }
    Some((marker, rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NormRect;
    use crate::pipeline::stage0::{VisualLine, VisualSpan};

    #[test]
    fn extracts_footnotes_and_links_inline_superscripts() {
        let mut pages = vec![PageLines {
            page_index: 4,
            width_pt: 612.0,
            height_pt: 792.0,
            lines: vec![
                VisualLine {
                    page_index: 4,
                    column_index: 0,
                    rect: NormRect::new_clamped(0.12, 0.25, 0.88, 0.27),
                    dominant_font_pt: 11.0,
                    is_monospace: false,
                    is_bold: false,
                    spans: vec![
                        VisualSpan {
                            text: "See primary source".to_string(),
                            rect: NormRect::new_clamped(0.12, 0.25, 0.40, 0.27),
                            font_size_pt: 11.0,
                            style: SpanStyle::Normal,
                        },
                        VisualSpan {
                            text: "1".to_string(),
                            rect: NormRect::new_clamped(0.40, 0.245, 0.41, 0.26),
                            font_size_pt: 7.5,
                            style: SpanStyle::Superscript,
                        },
                    ],
                    separated_by_rule: false,
                },
                VisualLine {
                    page_index: 4,
                    column_index: 0,
                    rect: NormRect::new_clamped(0.12, 0.82, 0.88, 0.84),
                    dominant_font_pt: 8.5,
                    is_monospace: false,
                    is_bold: false,
                    spans: vec![VisualSpan {
                        text: "1. First archival edition,".to_string(),
                        rect: NormRect::new_clamped(0.12, 0.82, 0.88, 0.84),
                        font_size_pt: 8.5,
                        style: SpanStyle::Normal,
                    }],
                    separated_by_rule: true,
                },
                VisualLine {
                    page_index: 4,
                    column_index: 0,
                    rect: NormRect::new_clamped(0.12, 0.845, 0.60, 0.865),
                    dominant_font_pt: 8.5,
                    is_monospace: false,
                    is_bold: false,
                    spans: vec![VisualSpan {
                        text: "London 1923.".to_string(),
                        rect: NormRect::new_clamped(0.12, 0.845, 0.60, 0.865),
                        font_size_pt: 8.5,
                        style: SpanStyle::Normal,
                    }],
                    separated_by_rule: false,
                },
            ],
        }];

        let notes = extract_and_link_footnotes(&mut pages, 11.0);
        assert_eq!(notes.len(), 1);
        let payload = notes.get("fn_p4_1").expect("missing fn_p4_1");
        assert_eq!(payload.marker, "1");
        assert_eq!(payload.text, "First archival edition, London 1923.");
        assert_eq!(payload.source_page, 4);

        assert_eq!(pages[0].lines.len(), 1);
        assert_eq!(
            pages[0].lines[0].spans[1].style,
            SpanStyle::FootnoteRef {
                footnote_id: "fn_p4_1".to_string()
            }
        );
    }
}
