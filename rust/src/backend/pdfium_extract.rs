use crate::backend::pdfium::get_pdfium;
use crate::model::{
    NormRect, PageOrigin, RawHorizontalRule, RawImageObj, RawPage, RawPathObj, RawTextSpan,
};
use anyhow::Result;
use pdfium_render::prelude::*;

pub fn extract_raw_page_from_pdfium(pdf_path: &str, page_index: u32) -> Result<RawPage> {
    let pdfium = get_pdfium()?;
    let document = pdfium.load_pdf_from_file(pdf_path, None)?;
    let page = document.pages().get(page_index as PdfPageIndex)?;

    let width_pt = page.width().value.max(1.0);
    let height_pt = page.height().value.max(1.0);

    // 1. Extract glyph stream and coalesce into compact style-consistent RawTextSpans
    let mut spans: Vec<RawTextSpan> = Vec::with_capacity(256);
    let page_text = page.text()?;

    for ch in page_text.chars().iter() {
        let Some(unicode) = ch.unicode_char() else {
            continue;
        };
        if unicode == '\r' || unicode == '\n' {
            continue;
        }

        let Ok(bounds) = ch.tight_bounds().or_else(|_| ch.loose_bounds()) else {
            continue;
        };

        let rect = pdf_rect_to_norm(bounds, width_pt, height_pt);
        let font_size_pt = ch.scaled_font_size().value;
        let font_name = ch.font_name();
        let is_bold = ch
            .font_weight()
            .is_some_and(|w| {
                matches!(
                    w,
                    PdfFontWeight::Weight600
                        | PdfFontWeight::Weight700Bold
                        | PdfFontWeight::Weight800
                        | PdfFontWeight::Weight900
                ) || matches!(w, PdfFontWeight::Custom(v) if v >= 600)
            })
            || font_name.to_ascii_lowercase().contains("bold");
        let is_italic = ch.font_is_italic()
            || font_name.to_ascii_lowercase().contains("italic")
            || font_name.to_ascii_lowercase().contains("oblique");
        let is_monospace = ch.font_is_fixed_pitch() || is_known_mono_font(&font_name);
        let rotation_deg = ch.get_rotation_clockwise_degrees();

        let is_invisible = ch
            .fill_color()
            .map(|c| c.alpha() < 8 || (c.red() > 250 && c.green() > 250 && c.blue() > 250))
            .unwrap_or(false);

        let can_coalesce = spans.last().is_some_and(|prev| {
            let same_style = prev.is_bold == is_bold
                && prev.is_italic == is_italic
                && prev.is_monospace == is_monospace
                && prev.is_invisible == is_invisible
                && (prev.font_size_pt - font_size_pt).abs() < 0.25
                && (prev.rotation_deg - rotation_deg).abs() < 1.5;

            let same_baseline =
                (prev.rect.y_center() - rect.y_center()).abs() <= (font_size_pt / height_pt) * 0.35;
            let em_x = (font_size_pt / width_pt).max(0.004);
            let tight_kerning =
                rect.x0 >= prev.rect.x1 - (0.15 * em_x) && rect.x0 <= prev.rect.x1 + (0.20 * em_x);

            same_style && same_baseline && tight_kerning && !unicode.is_whitespace()
        });

        if can_coalesce {
            let last = spans.last_mut().unwrap();
            last.text.push(unicode);
            last.rect = last.rect.union(rect);
        } else if !unicode.is_whitespace() {
            spans.push(RawTextSpan {
                text: unicode.to_string(),
                rect,
                font_size_pt,
                font_name,
                is_bold,
                is_italic,
                is_monospace,
                is_invisible,
                rotation_deg,
            });
        }
    }

    // 2. Extract visual primitives (horizontal rules, paths, and raster images)
    let mut horizontal_rules = Vec::new();
    let mut images = Vec::new();
    let mut paths = Vec::new();
    let mut max_image_coverage = 0.0f32;

    for obj in page.objects().iter() {
        if let Some(img_obj) = obj.as_image_object() {
            if let Ok(quad) = obj.bounds() {
                let norm = pdf_rect_to_norm(quad.to_rect(), width_pt, height_pt);
                max_image_coverage = max_image_coverage.max(norm.area());
                images.push(RawImageObj {
                    rect: norm,
                    pixel_width: img_obj.width().map(|v| v as u32).unwrap_or(0),
                    pixel_height: img_obj.height().map(|v| v as u32).unwrap_or(0),
                });
            }
        } else if let Some(path_obj) = obj.as_path_object() {
            if let Ok(quad) = obj.bounds() {
                let norm = pdf_rect_to_norm(quad.to_rect(), width_pt, height_pt);
                let is_h = norm.height() <= 0.004 && norm.width() >= 0.025;
                let is_v = norm.width() <= 0.004 && norm.height() >= 0.025;
                if is_h {
                    horizontal_rules.push(RawHorizontalRule {
                        x0: norm.x0,
                        x1: norm.x1,
                        y: norm.y_center(),
                    });
                }
                paths.push(RawPathObj {
                    rect: norm,
                    is_stroked: path_obj.is_stroked().unwrap_or(false),
                    is_filled: matches!(
                        path_obj.fill_mode(),
                        Ok(mode) if !matches!(mode, PdfPathFillMode::None)
                    ),
                    is_horizontal_rule: is_h,
                    is_vertical_rule: is_v,
                    segment_count: path_obj.segments().len(),
                });
            }
        }
    }

    Ok(RawPage {
        page_index,
        width_pt,
        height_pt,
        spans,
        horizontal_rules,
        images,
        paths,
        max_image_coverage,
        origin: PageOrigin::DigitalPdf,
    })
}

#[inline]
fn pdf_rect_to_norm(r: PdfRect, page_w: f32, page_h: f32) -> NormRect {
    let x0 = r.left().value / page_w;
    let x1 = r.right().value / page_w;
    let y0 = 1.0 - (r.top().value / page_h);
    let y1 = 1.0 - (r.bottom().value / page_h);
    NormRect::new_clamped(x0, y0, x1, y1)
}

fn is_known_mono_font(name: &str) -> bool {
    let lc = name.to_ascii_lowercase();
    lc.contains("mono")
        || lc.contains("courier")
        || lc.contains("consolas")
        || lc.contains("menlo")
        || lc.contains("fira")
        || lc.contains("inconsolata")
        || lc.contains("cmtt")
}
