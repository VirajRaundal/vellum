use crate::model::{ChapterDoc, InlineSpan, SemanticBlock, SpanStyle};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;

pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn utf16_to_utf8_map(s: &str) -> Vec<usize> {
    let mut map = Vec::with_capacity(s.len() + 1);
    for (byte_idx, ch) in s.char_indices() {
        for _ in 0..ch.len_utf16() {
            map.push(byte_idx);
        }
    }
    map.push(s.len());
    map
}

pub fn render_inline_xhtml(text: &str, spans: &[InlineSpan]) -> String {
    if spans.is_empty() {
        return escape_xml(text);
    }

    let u16_map = utf16_to_utf8_map(text);
    let max_u16 = (u16_map.len() - 1) as u32;

    let mut cuts = BTreeSet::new();
    cuts.insert(0u32);
    cuts.insert(max_u16);
    for sp in spans {
        cuts.insert(sp.start.min(max_u16));
        cuts.insert(sp.end.min(max_u16));
    }

    let cut_vec: Vec<u32> = cuts.into_iter().collect();
    let mut out = String::with_capacity(text.len() + spans.len() * 24);

    for pair in cut_vec.windows(2) {
        let (seg_start, seg_end) = (pair[0], pair[1]);
        if seg_start >= seg_end {
            continue;
        }

        let escaped = escape_xml(&text[u16_map[seg_start as usize]..u16_map[seg_end as usize]]);
        let (mut bold, mut italic, mut mono, mut sup) = (false, false, false, false);
        let mut footnote_id: Option<&str> = None;

        for sp in spans {
            if sp.start <= seg_start && sp.end >= seg_end {
                match &sp.style {
                    SpanStyle::Bold => bold = true,
                    SpanStyle::Italic => italic = true,
                    SpanStyle::BoldItalic => {
                        bold = true;
                        italic = true;
                    }
                    SpanStyle::Monospace => mono = true,
                    SpanStyle::Superscript => sup = true,
                    SpanStyle::FootnoteRef { footnote_id: fid } => footnote_id = Some(fid.as_str()),
                    SpanStyle::Normal => {}
                }
            }
        }

        if let Some(fid) = footnote_id {
            let _ = write!(
                out,
                "<a epub:type=\"noteref\" role=\"doc-noteref\" class=\"noteref\" id=\"ref_{0}\" href=\"#{0}\"><sup>",
                escape_xml(fid)
            );
        } else if sup {
            out.push_str("<sup>");
        }
        if bold {
            out.push_str("<strong>");
        }
        if italic {
            out.push_str("<em>");
        }
        if mono {
            out.push_str("<code>");
        }
        out.push_str(&escaped);
        if mono {
            out.push_str("</code>");
        }
        if italic {
            out.push_str("</em>");
        }
        if bold {
            out.push_str("</strong>");
        }
        if footnote_id.is_some() {
            out.push_str("</sup></a>");
        } else if sup {
            out.push_str("</sup>");
        }
    }
    out
}

pub fn render_chapter_xhtml(
    chapter: &ChapterDoc,
    book_lang: &str,
    asset_href_map: &HashMap<String, String>,
) -> String {
    let mut html = String::with_capacity(chapter.word_count as usize * 8);
    let _ = write!(
        html,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="{lang}" lang="{lang}">
<head>
  <meta charset="UTF-8" />
  <title>{title}</title>
  <link rel="stylesheet" type="text/css" href="../styles/vellum.css" />
</head>
<body>
<section epub:type="chapter" role="doc-chapter">
"#,
        lang = escape_xml(book_lang),
        title = escape_xml(&chapter.title)
    );

    for block in &chapter.blocks {
        match block {
            SemanticBlock::Heading {
                id, level, text, ..
            } => {
                let tag = match level {
                    1 => "h1",
                    2 => "h2",
                    _ => "h3",
                };
                let _ = writeln!(html, "  <{tag} id=\"blk_{id}\">{}</{tag}>", escape_xml(text));
            }
            SemanticBlock::Paragraph {
                id,
                text,
                spans,
                indent,
                ..
            } => {
                let cls = if *indent { "indent" } else { "noindent" };
                let _ = writeln!(
                    html,
                    "  <p id=\"blk_{id}\" class=\"{cls}\">{}</p>",
                    render_inline_xhtml(text, spans)
                );
            }
            SemanticBlock::Blockquote {
                id, text, spans, ..
            } => {
                let _ = writeln!(
                    html,
                    "  <blockquote id=\"blk_{id}\"><p>{}</p></blockquote>",
                    render_inline_xhtml(text, spans)
                );
            }
            SemanticBlock::CodeBlock { id, text, .. } => {
                let _ = writeln!(
                    html,
                    "  <pre id=\"blk_{id}\"><code>{}</code></pre>",
                    escape_xml(text)
                );
            }
            SemanticBlock::HybridFigure {
                id,
                source_page,
                invert_in_dark_mode,
                caption,
                ..
            } => {
                let key = format!("fig_{id}_p{source_page}");
                if let Some(href) = asset_href_map.get(&key) {
                    let cls = if *invert_in_dark_mode {
                        "figure diagram"
                    } else {
                        "figure photo"
                    };
                    let alt = caption.as_deref().unwrap_or("Book figure");
                    let _ = writeln!(html, "  <figure id=\"blk_{id}\" class=\"{cls}\">");
                    let _ = writeln!(
                        html,
                        "    <img src=\"{}\" alt=\"{}\" />",
                        escape_xml(href),
                        escape_xml(alt)
                    );
                    if let Some(cap) = caption {
                        let _ = writeln!(html, "    <figcaption>{}</figcaption>", escape_xml(cap));
                    }
                    html.push_str("  </figure>\n");
                } else if let Some(cap) = caption {
                    let _ = writeln!(
                        html,
                        "  <figure id=\"blk_{id}\" class=\"figure\"><figcaption>{}</figcaption></figure>",
                        escape_xml(cap)
                    );
                }
            }
            SemanticBlock::SceneBreak { id, glyph } => {
                if let Some(g) = glyph {
                    let _ = writeln!(
                        html,
                        "  <p id=\"blk_{id}\" class=\"scene-break\" aria-hidden=\"true\">{}</p>",
                        escape_xml(g)
                    );
                } else {
                    let _ = writeln!(html, "  <hr id=\"blk_{id}\" class=\"scene-break\" />");
                }
            }
        }
    }

    if !chapter.footnotes.is_empty() {
        html.push_str(
            "  <section epub:type=\"footnotes\" role=\"doc-endnotes\" class=\"footnotes\">\n",
        );
        let mut entries: Vec<_> = chapter.footnotes.iter().collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        for (fid, payload) in entries {
            let _ = writeln!(
                html,
                "    <aside epub:type=\"footnote\" role=\"doc-footnote\" id=\"{id}\"><p><a href=\"#ref_{id}\" class=\"fn-back\">{marker}.</a> {body}</p></aside>",
                id = escape_xml(fid),
                marker = escape_xml(&payload.marker),
                body = escape_xml(&payload.text),
            );
        }
        html.push_str("  </section>\n");
    }

    html.push_str("</section>\n</body>\n</html>\n");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FootnotePayload;

    #[test]
    fn escapes_xml_and_strips_control_chars() {
        assert_eq!(
            escape_xml("A & B <tag> \"quote\" 's'\u{0007}\n"),
            "A &amp; B &lt;tag&gt; &quot;quote&quot; &#39;s&#39;\n"
        );
    }

    #[test]
    fn renders_utf16_inline_spans_and_chapter_footnotes() {
        // "📖 Hello & 1" -> 📖 is 2 UTF-16 code units, " " is 1, "Hello" is 5 (3..8), " & " is 3, "1" is 1 (11..12)
        let text = "📖 Hello & 1";
        let spans = vec![
            InlineSpan {
                start: 3,
                end: 8,
                style: SpanStyle::BoldItalic,
            },
            InlineSpan {
                start: 11,
                end: 12,
                style: SpanStyle::FootnoteRef {
                    footnote_id: "fn_p0_1".to_string(),
                },
            },
        ];
        let inline = render_inline_xhtml(text, &spans);
        assert_eq!(
            inline,
            "📖 <strong><em>Hello</em></strong> &amp; <a epub:type=\"noteref\" role=\"doc-noteref\" class=\"noteref\" id=\"ref_fn_p0_1\" href=\"#fn_p0_1\"><sup>1</sup></a>"
        );

        let mut footnotes = HashMap::new();
        footnotes.insert(
            "fn_p0_1".to_string(),
            FootnotePayload {
                marker: "1".to_string(),
                text: "Archival citation <note>".to_string(),
                source_page: 0,
            },
        );
        let doc = ChapterDoc {
            chapter_index: 0,
            title: "Chapter <1>".to_string(),
            word_count: 5,
            blocks: vec![SemanticBlock::Paragraph {
                id: 1,
                text: text.to_string(),
                spans,
                indent: true,
                source_map: Vec::new(),
            }],
            footnotes,
        };
        let xhtml = render_chapter_xhtml(&doc, "en", &HashMap::new());
        assert!(xhtml.contains("<title>Chapter &lt;1&gt;</title>"));
        assert!(xhtml.contains("<p id=\"blk_1\" class=\"indent\">"));
        assert!(xhtml.contains("id=\"fn_p0_1\""));
        assert!(xhtml.contains("Archival citation &lt;note&gt;"));
    }
}
