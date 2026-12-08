use crate::export::xhtml::{escape_xml, render_chapter_xhtml};
use crate::model::{BookManifest, ChapterDoc, SemanticBlock, TocNode};
use anyhow::{Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::ImageFormat;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{Cursor, Write as _};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpubImagePolicy {
    UniversalCompatible,
    ModernWebp,
}

struct PreparedImage {
    id: String,
    zip_path: String,
    media_type: &'static str,
    bytes: Vec<u8>,
}

const VELLUM_CSS: &str = r#"body { font-family: Georgia, serif; line-height: 1.6; margin: 0 5%; }
h1, h2, h3 { line-height: 1.25; margin: 1.5em 0 0.6em; page-break-after: avoid; }
p { margin: 0 0 0.65em; text-align: justify; }
p.indent { text-indent: 1.4em; margin-bottom: 0.25em; }
p.noindent { text-indent: 0; }
blockquote { margin: 1em 1.5em; font-style: italic; }
pre { font-family: monospace; white-space: pre-wrap; background: rgba(128,128,128,0.08); padding: 0.75em; border-radius: 4px; }
figure.figure { margin: 1.2em auto; text-align: center; page-break-inside: avoid; }
figure.figure img { max-width: 100%; height: auto; }
figcaption { font-size: 0.9em; opacity: 0.8; margin-top: 0.4em; }
.scene-break { text-align: center; margin: 1.5em 0; letter-spacing: 0.35em; }
.footnotes { margin-top: 2.5em; border-top: 1px solid currentColor; padding-top: 1em; font-size: 0.9em; }
@media (prefers-color-scheme: dark) {
  figure.diagram img { filter: invert(0.92) hue-rotate(180deg); }
}
"#;

pub fn export_book_to_epub(
    book_dir: &Path,
    output_epub_path: &Path,
    policy: EpubImagePolicy,
) -> Result<()> {
    let manifest_raw = fs::read_to_string(book_dir.join("manifest.json"))
        .context("Missing manifest.json in book directory")?;
    let manifest: BookManifest = serde_json::from_str(&manifest_raw)?;

    let mut chapters = Vec::with_capacity(manifest.chapters.len());
    for cm in &manifest.chapters {
        let ch_raw = fs::read_to_string(book_dir.join(&cm.file_name))
            .with_context(|| format!("Missing chapter file {}", cm.file_name))?;
        chapters.push(serde_json::from_str::<ChapterDoc>(&ch_raw)?);
    }

    let (images, asset_href_map, cover_id) = prepare_epub_images(book_dir, &chapters, policy)?;

    if let Some(parent) = output_epub_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = output_epub_path.with_extension("epub.tmp");

    {
        let file = File::create(&tmp_path)?;
        let mut zip = ZipWriter::new(file);

        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        // Entry #0 MUST be uncompressed mimetype per OCF / EPUB 3.3 spec.
        zip.start_file("mimetype", stored)?;
        zip.write_all(b"application/epub+zip")?;

        zip.start_file("META-INF/container.xml", deflated)?;
        zip.write_all(CONTAINER_XML.as_bytes())?;

        zip.start_file("OEBPS/styles/vellum.css", deflated)?;
        zip.write_all(VELLUM_CSS.as_bytes())?;

        for img in &images {
            zip.start_file(&img.zip_path, stored)?;
            zip.write_all(&img.bytes)?;
        }

        for ch in &chapters {
            let file_rel = format!("chapters/ch_{:04}.xhtml", ch.chapter_index + 1);
            let xhtml = render_chapter_xhtml(ch, &manifest.language, &asset_href_map);
            zip.start_file(format!("OEBPS/{file_rel}"), deflated)?;
            zip.write_all(xhtml.as_bytes())?;
        }

        let nav_xhtml = render_nav_xhtml(&manifest);
        zip.start_file("OEBPS/nav.xhtml", deflated)?;
        zip.write_all(nav_xhtml.as_bytes())?;

        let toc_ncx = render_toc_ncx(&manifest);
        zip.start_file("OEBPS/toc.ncx", deflated)?;
        zip.write_all(toc_ncx.as_bytes())?;

        let opf = render_content_opf(&manifest, &images, cover_id.as_deref());
        zip.start_file("OEBPS/content.opf", deflated)?;
        zip.write_all(opf.as_bytes())?;

        let finished_file = zip.finish()?;
        finished_file.sync_all()?;
    }

    fs::rename(&tmp_path, output_epub_path)?;
    Ok(())
}

const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml" />
  </rootfiles>
</container>
"#;

fn prepare_epub_images(
    book_dir: &Path,
    chapters: &[ChapterDoc],
    policy: EpubImagePolicy,
) -> Result<(Vec<PreparedImage>, HashMap<String, String>, Option<String>)> {
    let mut images = Vec::new();
    let mut href_map = HashMap::new();
    let mut seen_assets = HashSet::new();
    let mut cover_id: Option<String> = None;

    let cover_path = book_dir.join("cover.webp");
    if cover_path.exists() {
        let raw = fs::read(&cover_path)?;
        let (ext, media_type, bytes) = transcode_asset(&raw, false, policy)?;
        let file_name = format!("cover.{ext}");
        cover_id = Some("cover-img".to_string());
        images.push(PreparedImage {
            id: "cover-img".to_string(),
            zip_path: format!("OEBPS/images/{file_name}"),
            media_type,
            bytes,
        });
    }

    let mut fig_idx = 0usize;
    for ch in chapters {
        for blk in &ch.blocks {
            if let SemanticBlock::HybridFigure {
                asset_path,
                invert_in_dark_mode,
                ..
            } = blk
            {
                if !seen_assets.insert(asset_path.clone()) {
                    continue;
                }
                let src_file = book_dir.join(asset_path);
                if !src_file.exists() {
                    continue;
                }
                let raw = fs::read(&src_file)?;
                let (ext, media_type, bytes) =
                    transcode_asset(&raw, *invert_in_dark_mode, policy)?;
                fig_idx += 1;
                let id = format!("img_{fig_idx:04}");
                let stem = Path::new(asset_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("figure");
                let file_name = format!("{stem}_{fig_idx}.{ext}");
                href_map.insert(asset_path.clone(), format!("../images/{file_name}"));
                images.push(PreparedImage {
                    id,
                    zip_path: format!("OEBPS/images/{file_name}"),
                    media_type,
                    bytes,
                });
            }
        }
    }

    Ok((images, href_map, cover_id))
}

fn transcode_asset(
    webp_bytes: &[u8],
    is_diagram_or_eq: bool,
    policy: EpubImagePolicy,
) -> Result<(&'static str, &'static str, Vec<u8>)> {
    if policy == EpubImagePolicy::ModernWebp {
        return Ok(("webp", "image/webp", webp_bytes.to_vec()));
    }
    let decoded = image::load_from_memory(webp_bytes)
        .context("Failed decoding WebP asset for EPUB transcoding")?;
    let mut out = Cursor::new(Vec::new());
    if is_diagram_or_eq {
        decoded.write_to(&mut out, ImageFormat::Png)?;
        Ok(("png", "image/png", out.into_inner()))
    } else {
        let rgb = decoded.to_rgb8();
        let encoder = JpegEncoder::new_with_quality(&mut out, 88);
        rgb.write_with_encoder(encoder)?;
        Ok(("jpg", "image/jpeg", out.into_inner()))
    }
}

fn render_nav_xhtml(manifest: &BookManifest) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="{lang}" lang="{lang}">
<head>
  <meta charset="UTF-8" />
  <title>Table of Contents</title>
  <link rel="stylesheet" type="text/css" href="styles/vellum.css" />
</head>
<body>
<nav epub:type="toc" id="toc" role="doc-toc">
  <h1>Table of Contents</h1>
"#,
        lang = escape_xml(&manifest.language)
    );
    write_toc_ol(&mut out, &manifest.toc, 2);
    out.push_str("</nav>\n</body>\n</html>\n");
    out
}

fn write_toc_ol(out: &mut String, nodes: &[TocNode], indent_spaces: usize) {
    let pad = " ".repeat(indent_spaces);
    let _ = writeln!(out, "{pad}<ol>");
    for n in nodes {
        let href = format!("chapters/ch_{:04}.xhtml#blk_{}", n.chapter_index + 1, n.target_block_id);
        let _ = write!(
            out,
            "{pad}  <li><a href=\"{}\">{}</a>",
            escape_xml(&href),
            escape_xml(&n.title)
        );
        if n.children.is_empty() {
            out.push_str("</li>\n");
        } else {
            out.push('\n');
            write_toc_ol(out, &n.children, indent_spaces + 4);
            let _ = writeln!(out, "{pad}  </li>");
        }
    }
    let _ = writeln!(out, "{pad}</ol>");
}

fn render_toc_ncx(manifest: &BookManifest) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <head>
    <meta name="dtb:uid" content="urn:uuid:{uid}" />
    <meta name="dtb:depth" content="3" />
    <meta name="dtb:totalPageCount" content="0" />
    <meta name="dtb:maxPageNumber" content="0" />
  </head>
  <docTitle><text>{title}</text></docTitle>
  <navMap>
"#,
        uid = escape_xml(&manifest.book_id),
        title = escape_xml(&manifest.title)
    );
    let mut play_order = 1usize;
    write_ncx_points(&mut out, &manifest.toc, &mut play_order, 4);
    out.push_str("  </navMap>\n</ncx>\n");
    out
}

fn write_ncx_points(
    out: &mut String,
    nodes: &[TocNode],
    play_order: &mut usize,
    indent: usize,
) {
    let pad = " ".repeat(indent);
    for n in nodes {
        let ord = *play_order;
        *play_order += 1;
        let src = format!("chapters/ch_{:04}.xhtml#blk_{}", n.chapter_index + 1, n.target_block_id);
        let _ = writeln!(
            out,
            "{pad}<navPoint id=\"navPoint-{ord}\" playOrder=\"{ord}\">"
        );
        let _ = writeln!(
            out,
            "{pad}  <navLabel><text>{}</text></navLabel>",
            escape_xml(&n.title)
        );
        let _ = writeln!(out, "{pad}  <content src=\"{}\" />", escape_xml(&src));
        if !n.children.is_empty() {
            write_ncx_points(out, &n.children, play_order, indent + 2);
        }
        let _ = writeln!(out, "{pad}</navPoint>");
    }
}

fn render_content_opf(
    manifest: &BookManifest,
    images: &[PreparedImage],
    cover_id: Option<&str>,
) -> String {
    let modified = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="bookid">urn:uuid:{uid}</dc:identifier>
    <dc:title>{title}</dc:title>
    <dc:language>{lang}</dc:language>
"#,
        uid = escape_xml(&manifest.book_id),
        title = escape_xml(&manifest.title),
        lang = escape_xml(&manifest.language)
    );
    if let Some(author) = &manifest.author {
        let _ = writeln!(out, "    <dc:creator>{}</dc:creator>", escape_xml(author));
    }
    let _ = writeln!(
        out,
        "    <meta property=\"dcterms:modified\">{modified}</meta>"
    );
    if let Some(cid) = cover_id {
        let _ = writeln!(out, "    <meta name=\"cover\" content=\"{cid}\" />");
    }
    out.push_str("  </metadata>\n  <manifest>\n");
    out.push_str("    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\" />\n");
    out.push_str("    <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\" />\n");
    out.push_str("    <item id=\"css\" href=\"styles/vellum.css\" media-type=\"text/css\" />\n");

    for img in images {
        let href = img.zip_path.strip_prefix("OEBPS/").unwrap_or(&img.zip_path);
        let prop = if cover_id == Some(img.id.as_str()) {
            " properties=\"cover-image\""
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "    <item id=\"{}\" href=\"{}\" media-type=\"{}\"{prop} />",
            escape_xml(&img.id),
            escape_xml(href),
            img.media_type
        );
    }

    for ch in &manifest.chapters {
        let idx = ch.chapter_index + 1;
        let _ = writeln!(
            out,
            "    <item id=\"ch_{idx:04}\" href=\"chapters/ch_{idx:04}.xhtml\" media-type=\"application/xhtml+xml\" />"
        );
    }
    out.push_str("  </manifest>\n  <spine toc=\"ncx\">\n");
    for ch in &manifest.chapters {
        let idx = ch.chapter_index + 1;
        let _ = writeln!(out, "    <itemref idref=\"ch_{idx:04}\" />");
    }
    out.push_str("  </spine>\n</package>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChapterMeta, HybridKind, ReflowConfig, SplitStrategyUsed};
    use image::{DynamicImage, RgbaImage};
    use std::io::Read;
    use zip::ZipArchive;

    #[test]
    fn exports_valid_epub3_with_uncompressed_mimetype_first_and_transcodes_images() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("vellum_epub_test_{}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        fs::create_dir_all(dir.join("chapters"))?;
        fs::create_dir_all(dir.join("assets"))?;

        // Write dummy cover.webp and diagram fig_p0_0.webp
        let rgba = RgbaImage::from_pixel(16, 16, image::Rgba([255, 255, 255, 255]));
        DynamicImage::ImageRgba8(rgba).save_with_format(dir.join("cover.webp"), ImageFormat::WebP)?;
        let diag = RgbaImage::from_pixel(16, 16, image::Rgba([0, 0, 0, 255]));
        DynamicImage::ImageRgba8(diag)
            .save_with_format(dir.join("assets/fig_p0_0.webp"), ImageFormat::WebP)?;

        let ch0 = ChapterDoc {
            chapter_index: 0,
            title: "Chapter 1".into(),
            word_count: 10,
            blocks: vec![
                SemanticBlock::Heading {
                    id: 1,
                    level: 1,
                    text: "Chapter 1".into(),
                    source_map: Vec::new(),
                },
                SemanticBlock::HybridFigure {
                    id: 2,
                    kind: HybridKind::Equation,
                    asset_path: "assets/fig_p0_0.webp".into(),
                    aspect_ratio: 1.0,
                    invert_in_dark_mode: true,
                    caption: Some("Eq 1".into()),
                    source_map: Vec::new(),
                },
            ],
            footnotes: HashMap::new(),
        };
        let manifest = BookManifest {
            schema_version: 1,
            book_id: "01900000-0000-7000-8000-000000000001".into(),
            title: "Vellum Export Test".into(),
            author: Some("Ada Lovelace".into()),
            language: "en".into(),
            total_source_pages: 1,
            total_words: 10,
            strategy_used: SplitStrategyUsed::Tier1PdfOutline,
            reflow_config: ReflowConfig::default(),
            toc: vec![TocNode {
                title: "Chapter 1".into(),
                level: 1,
                chapter_index: 0,
                target_block_id: 1,
                children: Vec::new(),
            }],
            chapters: vec![ChapterMeta {
                chapter_index: 0,
                title: "Chapter 1".into(),
                word_count: 10,
                start_source_page: 0,
                file_name: "chapters/ch_0001.json".into(),
            }],
        };
        fs::write(dir.join("chapters/ch_0001.json"), serde_json::to_string(&ch0)?)?;
        fs::write(dir.join("manifest.json"), serde_json::to_string(&manifest)?)?;

        let epub_path = dir.join("out.epub");
        export_book_to_epub(&dir, &epub_path, EpubImagePolicy::UniversalCompatible)?;

        let mut archive = ZipArchive::new(File::open(&epub_path)?)?;
        {
            let mut entry0 = archive.by_index(0)?;
            assert_eq!(entry0.name(), "mimetype");
            assert_eq!(entry0.compression(), CompressionMethod::Stored);
            let mut buf = String::new();
            entry0.read_to_string(&mut buf)?;
            assert_eq!(buf, "application/epub+zip");
        }

        let mut opf = String::new();
        archive.by_name("OEBPS/content.opf")?.read_to_string(&mut opf)?;
        assert!(opf.contains("dcterms:modified"));
        assert!(opf.contains("properties=\"cover-image\""));
        assert!(opf.contains("image/jpeg"));
        assert!(opf.contains("image/png"));

        assert!(archive.by_name("META-INF/container.xml").is_ok());
        assert!(archive.by_name("OEBPS/nav.xhtml").is_ok());
        assert!(archive.by_name("OEBPS/toc.ncx").is_ok());
        assert!(archive.by_name("OEBPS/chapters/ch_0001.xhtml").is_ok());

        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
