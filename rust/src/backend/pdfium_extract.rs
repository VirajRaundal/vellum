use crate::backend::pdfium::get_pdfium;
use crate::model::{
    NormRect, PageOrigin, RawHorizontalRule, RawImageObj, RawPage, RawPathObj, RawTextSpan,
};
use anyhow::Result;
use pdfium_render::prelude::*;
use std::collections::HashMap;

pub type ImageBlankCache = HashMap<(u32, u32, usize, u64), bool>;

pub fn extract_raw_page_from_pdfium(pdf_path: &str, page_index: u32) -> Result<RawPage> {
    let pdfium = get_pdfium()?;
    let document = pdfium.load_pdf_from_file(pdf_path, None)?;
    extract_raw_page_from_document(&document, page_index, None)
}

pub fn extract_raw_page_from_document(
    document: &PdfDocument,
    page_index: u32,
    mut blank_cache: Option<&mut ImageBlankCache>,
) -> Result<RawPage> {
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
                let pixel_width = img_obj.width().map(|v| v as u32).unwrap_or(0);
                let pixel_height = img_obj.height().map(|v| v as u32).unwrap_or(0);
                if is_blank_background_image(
                    img_obj,
                    pixel_width,
                    pixel_height,
                    blank_cache.as_deref_mut(),
                ) {
                    continue;
                }
                max_image_coverage = max_image_coverage.max(norm.area());
                images.push(RawImageObj {
                    rect: norm,
                    pixel_width,
                    pixel_height,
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

fn is_blank_background_image(
    img_obj: &PdfPageImageObject,
    pixel_w: u32,
    pixel_h: u32,
    cache: Option<&mut ImageBlankCache>,
) -> bool {
    let raw_data = match img_obj.get_raw_image_data() {
        Ok(data) if !data.is_empty() => data,
        _ => return false,
    };
    let key = (pixel_w, pixel_h, raw_data.len(), sample_fnv1a(&raw_data));
    if let Some(c) = cache.as_ref() {
        if let Some(&cached) = c.get(&key) {
            return cached;
        }
    }

    let is_blank = img_obj
        .get_raw_bitmap()
        .ok()
        .map(|bmp| is_bitmap_uniform_blank(&bmp.as_rgba_bytes()))
        .unwrap_or(false);

    if let Some(c) = cache {
        c.insert(key, is_blank);
    }
    is_blank
}

fn is_bitmap_uniform_blank(rgba: &[u8]) -> bool {
    let total_pixels = rgba.len() / 4;
    if total_pixels == 0 {
        return true;
    }
    let step = (total_pixels / 64).max(1);
    let mut min_r = 255u8;
    let mut min_g = 255u8;
    let mut min_b = 255u8;
    let mut min_a = 255u8;
    let mut max_r = 0u8;
    let mut max_g = 0u8;
    let mut max_b = 0u8;
    let mut max_a = 0u8;

    let mut p = 0usize;
    while p < total_pixels {
        let i = p * 4;
        let (r, g, b, a) = (rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]);
        min_r = min_r.min(r);
        min_g = min_g.min(g);
        min_b = min_b.min(b);
        min_a = min_a.min(a);
        max_r = max_r.max(r);
        max_g = max_g.max(g);
        max_b = max_b.max(b);
        max_a = max_a.max(a);
        p += step;
    }

    let uniform = (max_r - min_r) <= 6
        && (max_g - min_g) <= 6
        && (max_b - min_b) <= 6
        && (max_a - min_a) <= 6;
    if !uniform {
        return false;
    }
    max_a <= 8 || (min_r >= 235 && min_g >= 235 && min_b >= 235)
}

fn sample_fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let step = (bytes.len() / 128).max(1);
    let mut i = 0usize;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x100000001b3);
        i += step;
    }
    h ^= (bytes.len() as u64).wrapping_mul(0x9e3779b97f4a7c15);
    h
}
