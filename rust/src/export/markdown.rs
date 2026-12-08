use crate::model::SourceAnchor;
use crate::storage::catalog::{BookCatalogItem, StoredHighlight};
use crate::storage::db::AnnotationKind;
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkdownStyle {
    Standard,
    ObsidianCallouts,
}

#[derive(Debug, Clone)]
pub struct MarkdownExportOptions {
    pub style: MarkdownStyle,
    pub include_frontmatter: bool,
    pub include_bookmarks: bool,
    pub include_pdf_page_numbers: bool,
    pub color_filter: Option<Vec<String>>,
}

impl Default for MarkdownExportOptions {
    fn default() -> Self {
        Self {
            style: MarkdownStyle::Standard,
            include_frontmatter: true,
            include_bookmarks: true,
            include_pdf_page_numbers: true,
            color_filter: None,
        }
    }
}

pub fn export_book_highlights_markdown(
    book: &BookCatalogItem,
    annotations: &[StoredHighlight],
    chapter_titles: &HashMap<u32, String>,
    options: &MarkdownExportOptions,
) -> String {
    let exported_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let mut out = String::new();

    if options.include_frontmatter {
        let _ = writeln!(out, "---");
        let _ = writeln!(out, "title: \"{}\"", book.title.replace('"', "\\\""));
        if let Some(author) = &book.author {
            let _ = writeln!(out, "author: \"{}\"", author.replace('"', "\\\""));
        }
        let _ = writeln!(out, "book_id: \"{}\"", book.book_id);
        let _ = writeln!(out, "source_pages: {}", book.total_source_pages);
        let _ = writeln!(out, "exported_at: \"{exported_at}\"");
        if !book.tags.is_empty() {
            let _ = writeln!(out, "tags: [{}]", book.tags.join(", "));
        }
        let _ = writeln!(out, "---\n");
    }
    let _ = writeln!(out, "# {}\n", book.title);

    let filtered: Vec<&StoredHighlight> = annotations
        .iter()
        .filter(|ann| {
            if !options.include_bookmarks && ann.kind == AnnotationKind::Bookmark {
                return false;
            }
            if let Some(colors) = &options.color_filter {
                if !colors.iter().any(|c| c.eq_ignore_ascii_case(&ann.color_token)) {
                    return false;
                }
            }
            true
        })
        .collect();

    let mut current_ch: Option<u32> = None;
    for ann in filtered {
        if current_ch != Some(ann.chapter_index) {
            current_ch = Some(ann.chapter_index);
            let ch_title = chapter_titles
                .get(&ann.chapter_index)
                .map(String::as_str)
                .unwrap_or("Chapter");
            let _ = writeln!(
                out,
                "## {} (Section {})\n",
                ch_title,
                ann.chapter_index + 1
            );
        }

        let pdf_cite = if options.include_pdf_page_numbers {
            Some(format_pdf_citation(&ann.source_anchors_json))
        } else {
            None
        };
        match options.style {
            MarkdownStyle::Standard => {
                if ann.kind == AnnotationKind::Bookmark {
                    match &pdf_cite {
                        Some(c) => {
                            let _ = writeln!(out, "- **Bookmark** ({c}): {}", ann.quoted_text.trim());
                        }
                        None => {
                            let _ = writeln!(out, "- **Bookmark**: {}", ann.quoted_text.trim());
                        }
                    }
                } else {
                    match &pdf_cite {
                        Some(c) => {
                            let _ = writeln!(
                                out,
                                "> {}  \n> — *{}* ({c})\n",
                                ann.quoted_text.trim(),
                                ann.color_token
                            );
                        }
                        None => {
                            let _ = writeln!(
                                out,
                                "> {}  \n> — *{}*\n",
                                ann.quoted_text.trim(),
                                ann.color_token
                            );
                        }
                    }
                }
                if let Some(note) = ann.note_markdown.as_deref().filter(|s| !s.trim().is_empty()) {
                    let _ = writeln!(out, "**Note:** {}\n", note.trim());
                }
            }
            MarkdownStyle::ObsidianCallouts => {
                let kind_tag = if ann.kind == AnnotationKind::Bookmark {
                    "bookmark"
                } else {
                    "quote"
                };
                match &pdf_cite {
                    Some(c) => {
                        let _ = writeln!(out, "> [!{kind_tag}] {} ({c})", ann.color_token);
                    }
                    None => {
                        let _ = writeln!(out, "> [!{kind_tag}] {}", ann.color_token);
                    }
                }
                for line in ann.quoted_text.trim().lines() {
                    let _ = writeln!(out, "> {line}");
                }
                if let Some(note) = ann.note_markdown.as_deref().filter(|s| !s.trim().is_empty()) {
                    let _ = writeln!(out, ">\n> **Note:** {}", note.trim());
                }
                out.push('\n');
            }
        }
    }

    out
}

fn format_pdf_citation(source_anchors_json: &str) -> String {
    let anchors: Vec<SourceAnchor> = serde_json::from_str(source_anchors_json).unwrap_or_default();
    match (anchors.first(), anchors.last()) {
        (Some(a), Some(b)) if a.page != b.page => {
            format!("Source PDF pp. {}-{}", a.page + 1, b.page + 1)
        }
        (Some(a), _) => format!("Source PDF p. {}", a.page + 1),
        (None, _) => "Source PDF p. ?".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NormRect;

    fn sample_book() -> BookCatalogItem {
        BookCatalogItem {
            book_id: "b1".into(),
            content_sha256: "abc".into(),
            title: "Offline Typography".into(),
            author: Some("Jane Doe".into()),
            language: "en".into(),
            total_source_pages: 120,
            total_chapters: 4,
            total_words: 15_000,
            cover_rel_path: None,
            source_pdf_archived: false,
            reflow_revision: 1,
            imported_at_ms: 0,
            last_opened_at_ms: None,
            current_chapter_index: None,
            current_block_id: None,
            current_utf16_offset: None,
            progress_ratio: 0.0,
            furthest_ratio: 0.0,
            tags: vec!["Design".into()],
        }
    }

    #[test]
    fn exports_standard_and_obsidian_markdown_with_filters() {
        let anchors_json = serde_json::to_string(&vec![SourceAnchor {
            page: 14,
            rect: NormRect::full_page(),
        }])
        .unwrap();

        let anns = vec![
            StoredHighlight {
                annotation_id: "a1".into(),
                book_id: "b1".into(),
                kind: AnnotationKind::Highlight,
                chapter_index: 0,
                start_block_id: 2,
                start_utf16: 0,
                end_block_id: 2,
                end_utf16: 20,
                quoted_text: "Good typography is invisible.".into(),
                note_markdown: Some("Beatrice Warde quote".into()),
                color_token: "amber".into(),
                source_anchors_json: anchors_json.clone(),
                created_at_ms: 0,
                updated_at_hlc: "1".into(),
            },
            StoredHighlight {
                annotation_id: "a2".into(),
                book_id: "b1".into(),
                kind: AnnotationKind::Bookmark,
                chapter_index: 0,
                start_block_id: 5,
                start_utf16: 0,
                end_block_id: 5,
                end_utf16: 0,
                quoted_text: "Section start".into(),
                note_markdown: None,
                color_token: "blue".into(),
                source_anchors_json: anchors_json,
                created_at_ms: 0,
                updated_at_hlc: "2".into(),
            },
        ];
        let titles = HashMap::from([(0, "Crystal Goblet".to_string())]);
        let book = sample_book();

        let std_md = export_book_highlights_markdown(
            &book,
            &anns,
            &titles,
            &MarkdownExportOptions {
                style: MarkdownStyle::Standard,
                include_frontmatter: true,
                include_bookmarks: true,
                include_pdf_page_numbers: true,
                color_filter: None,
            },
        );
        assert!(std_md.contains("title: \"Offline Typography\""));
        assert!(std_md.contains("## Crystal Goblet (Section 1)"));
        assert!(std_md.contains("Source PDF p. 15"));
        assert!(std_md.contains("**Note:** Beatrice Warde quote"));
        assert!(std_md.contains("**Bookmark**"));

        let obs_md = export_book_highlights_markdown(
            &book,
            &anns,
            &titles,
            &MarkdownExportOptions {
                style: MarkdownStyle::ObsidianCallouts,
                include_frontmatter: true,
                include_bookmarks: false,
                include_pdf_page_numbers: true,
                color_filter: Some(vec!["amber".into()]),
            },
        );
        assert!(obs_md.contains("> [!quote] amber (Source PDF p. 15)"));
        assert!(!obs_md.contains("[!bookmark]"));
    }
}
