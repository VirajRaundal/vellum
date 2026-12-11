use crate::model::{RawTextSpan, WordDictionary};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageTriage {
    DigitalClean,
    ScannedImageOnly,
    CorruptedEncoding,
    LowQualityEmbeddedOcr,
}

pub struct TriageMetrics {
    pub non_ws_chars: usize,
    pub bad_glyph_ratio: f32,
    pub mid_word_mutation_ratio: f32,
    pub vowel_ratio: f32,
    pub dict_hit_ratio: Option<f32>,
}

pub fn should_queue_ocr(
    raw_page: &crate::model::RawPage,
    decryption_failed: bool,
    dict: &dyn WordDictionary,
) -> bool {
    if decryption_failed {
        return true;
    }
    let total_img_area: f32 = raw_page.images.iter().map(|i| i.rect.area()).sum();
    let effective_img_cov = raw_page.max_image_coverage.max(total_img_area.min(1.0));
    let only_invisible = !raw_page.spans.is_empty() && raw_page.spans.iter().all(|s| s.is_invisible);
    let triage = classify_page(&raw_page.spans, effective_img_cov, only_invisible, dict);
    if matches!(
        triage,
        PageTriage::ScannedImageOnly
            | PageTriage::CorruptedEncoding
            | PageTriage::LowQualityEmbeddedOcr
    ) {
        return true;
    }
    let non_ws_chars: usize = raw_page
        .spans
        .iter()
        .map(|s| s.text.chars().filter(|c| !c.is_whitespace()).count())
        .sum();
    non_ws_chars < 15 && (effective_img_cov >= 0.35 || raw_page.paths.len() >= 25)
}

pub fn classify_page(
    spans: &[RawTextSpan],
    max_image_coverage: f32,
    has_only_invisible_text: bool,
    dict: &dyn WordDictionary,
) -> PageTriage {
    let mut full_text = String::new();
    for s in spans {
        full_text.push_str(&s.text);
        full_text.push(' ');
    }

    let non_ws: Vec<char> = full_text.chars().filter(|c| !c.is_whitespace()).collect();
    if non_ws.len() < 15 {
        return if max_image_coverage >= 0.55 {
            PageTriage::ScannedImageOnly
        } else {
            PageTriage::DigitalClean
        };
    }

    let metrics = compute_triage_metrics(&full_text, &non_ws, dict);
    let mut corruption_score = 0.0f32;

    if metrics.bad_glyph_ratio >= 0.08 {
        corruption_score += 1.5;
    }
    if metrics.mid_word_mutation_ratio >= 0.14 {
        corruption_score += 0.85;
    }

    let latin_ratio =
        non_ws.iter().filter(|c| c.is_ascii_alphabetic()).count() as f32 / non_ws.len() as f32;

    if latin_ratio >= 0.65 && non_ws.len() >= 60 {
        if metrics.vowel_ratio < 0.16 || metrics.vowel_ratio > 0.68 {
            corruption_score += 0.70;
        }
        if let Some(hit_rate) = metrics.dict_hit_ratio {
            if hit_rate < 0.15 {
                corruption_score += 0.90;
            } else if hit_rate < 0.35 && has_only_invisible_text {
                corruption_score += 0.75;
            }
        }
    }

    if corruption_score >= 1.0 {
        if has_only_invisible_text && max_image_coverage >= 0.75 {
            PageTriage::LowQualityEmbeddedOcr
        } else {
            PageTriage::CorruptedEncoding
        }
    } else {
        PageTriage::DigitalClean
    }
}

fn compute_triage_metrics(
    text: &str,
    non_ws: &[char],
    dict: &dyn WordDictionary,
) -> TriageMetrics {
    let mut bad_glyphs = 0usize;
    let mut latin_letters = 0usize;
    let mut latin_vowels = 0usize;

    for &ch in non_ws {
        let cp = ch as u32;
        if ch == '\u{FFFD}'
            || (0xE000..=0xF8FF).contains(&cp)
            || (cp < 0x20 && ch != '\n' && ch != '\r' && ch != '\t')
        {
            bad_glyphs += 1;
        }
        if ch.is_ascii_alphabetic() {
            latin_letters += 1;
            if matches!(ch.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y') {
                latin_vowels += 1;
            }
        }
    }

    let mut total_words = 0usize;
    let mut mutated_words = 0usize;
    let mut dict_candidates = 0usize;
    let mut dict_hits = 0usize;

    for raw_tok in text.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| !c.is_alphanumeric());
        let chars: Vec<char> = tok.chars().collect();
        if chars.len() < 3 {
            continue;
        }
        total_words += 1;

        let interior = &chars[1..chars.len() - 1];
        let starts_lower = chars[0].is_ascii_lowercase();
        let has_interior_junk = interior.iter().any(|c| {
            (!c.is_alphanumeric() && *c != '-' && *c != '\'')
                || (starts_lower && c.is_ascii_uppercase())
        });
        if has_interior_junk {
            mutated_words += 1;
        }

        if dict.is_available() && chars.iter().all(|c| c.is_ascii_alphabetic()) {
            dict_candidates += 1;
            if dict.contains_word(&tok.to_ascii_lowercase()) {
                dict_hits += 1;
            }
        }
    }

    TriageMetrics {
        non_ws_chars: non_ws.len(),
        bad_glyph_ratio: bad_glyphs as f32 / non_ws.len().max(1) as f32,
        mid_word_mutation_ratio: mutated_words as f32 / total_words.max(1) as f32,
        vowel_ratio: latin_vowels as f32 / latin_letters.max(1) as f32,
        dict_hit_ratio: if dict.is_available() && dict_candidates >= 20 {
            Some(dict_hits as f32 / dict_candidates as f32)
        } else {
            None
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NormRect;
    use std::collections::HashSet;

    fn make_span(text: &str, invisible: bool) -> RawTextSpan {
        RawTextSpan {
            text: text.to_string(),
            rect: NormRect::new_clamped(0.1, 0.2, 0.9, 0.24),
            font_size_pt: 11.0,
            font_name: "Literata".to_string(),
            is_bold: false,
            is_italic: false,
            is_monospace: false,
            is_invisible: invisible,
            rotation_deg: 0.0,
        }
    }

    fn clean_dict() -> HashSet<String> {
        [
            "the", "quick", "brown", "fox", "jumps", "over", "lazy", "dog", "every", "morning",
            "readers", "enjoy", "clear", "typography", "offline", "books", "without", "network",
            "distractions", "across", "many", "chapters",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    }

    #[test]
    fn triage_classifies_clean_scanned_pua_and_caesar_shift() {
        let dict = clean_dict();

        // 1. Clean digital English page (>=20 dict words)
        let clean_text = "The quick brown fox jumps over the lazy dog every morning and readers enjoy clear typography for offline books without network distractions across many chapters";
        assert_eq!(
            classify_page(&[make_span(clean_text, false)], 0.0, false, &dict),
            PageTriage::DigitalClean
        );

        // 2. Scanned image-only page (<15 non-ws chars, high image coverage)
        assert_eq!(
            classify_page(&[make_span("12", false)], 0.85, false, &dict),
            PageTriage::ScannedImageOnly
        );

        // 3. PUA gibberish (bad glyph ratio >= 0.08)
        let pua_text = "\u{E001}\u{E002}\u{E003}\u{E004}\u{FFFD} hello world text sample";
        assert_eq!(
            classify_page(&[make_span(pua_text, false)], 0.0, false, &dict),
            PageTriage::CorruptedEncoding
        );

        // 4. Caesar-shifted encoding (+25 / -1 CMap offset: 0% dict hits + abnormal vowel ratio < 0.16)
        let shifted = clean_text
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    ((((c as u8 - b'a') + 25) % 26) + b'a') as char
                } else {
                    c
                }
            })
            .collect::<String>();
        assert_eq!(
            classify_page(&[make_span(&shifted, false)], 0.0, false, &dict),
            PageTriage::CorruptedEncoding
        );
        // Embedded OCR layer with invisible text + full-page scan -> LowQualityEmbeddedOcr
        assert_eq!(
            classify_page(&[make_span(&shifted, true)], 0.90, true, &dict),
            PageTriage::LowQualityEmbeddedOcr
        );

        // 5. Unavailable FST dictionary must not mark clean digital text corrupted
        struct UnavailableDict;
        impl WordDictionary for UnavailableDict {
            fn is_available(&self) -> bool {
                false
            }
            fn contains_word(&self, _: &str) -> bool {
                false
            }
        }
        assert_eq!(
            classify_page(&[make_span(clean_text, false)], 0.0, false, &UnavailableDict),
            PageTriage::DigitalClean
        );
    }
}
