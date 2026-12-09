import 'dart:convert';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';

@immutable
class NormRectDto {
  final double x0;
  final double y0;
  final double x1;
  final double y1;

  const NormRectDto({
    required this.x0,
    required this.y0,
    required this.x1,
    required this.y1,
  });

  factory NormRectDto.fromJson(Map<String, dynamic> json) => NormRectDto(
        x0: (json['x0'] as num).toDouble(),
        y0: (json['y0'] as num).toDouble(),
        x1: (json['x1'] as num).toDouble(),
        y1: (json['y1'] as num).toDouble(),
      );

  Map<String, dynamic> toJson() => {'x0': x0, 'y0': y0, 'x1': x1, 'y1': y1};

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is NormRectDto &&
          x0 == other.x0 &&
          y0 == other.y0 &&
          x1 == other.x1 &&
          y1 == other.y1;

  @override
  int get hashCode => Object.hash(x0, y0, x1, y1);
}

@immutable
class SourceAnchorDto {
  final int page;
  final NormRectDto rect;

  const SourceAnchorDto({required this.page, required this.rect});

  factory SourceAnchorDto.fromJson(Map<String, dynamic> json) =>
      SourceAnchorDto(
        page: (json['page'] as num).toInt(),
        rect: NormRectDto.fromJson(json['rect'] as Map<String, dynamic>),
      );

  Map<String, dynamic> toJson() => {'page': page, 'rect': rect.toJson()};

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is SourceAnchorDto && page == other.page && rect == other.rect;

  @override
  int get hashCode => Object.hash(page, rect);
}

enum SpanStyleKind {
  normal,
  italic,
  bold,
  boldItalic,
  monospace,
  superscript,
  footnoteRef;

  static SpanStyleKind fromWire(String wire) => switch (wire) {
        'italic' => SpanStyleKind.italic,
        'bold' => SpanStyleKind.bold,
        'bold_italic' => SpanStyleKind.boldItalic,
        'monospace' => SpanStyleKind.monospace,
        'superscript' => SpanStyleKind.superscript,
        'footnote_ref' => SpanStyleKind.footnoteRef,
        _ => SpanStyleKind.normal,
      };
}

@immutable
class InlineSpanDto {
  final int start;
  final int end;
  final SpanStyleKind kind;
  final String? footnoteId;

  const InlineSpanDto({
    required this.start,
    required this.end,
    required this.kind,
    this.footnoteId,
  });

  factory InlineSpanDto.fromJson(Map<String, dynamic> json) {
    final style = json['style'] as Map<String, dynamic>;
    final kind = SpanStyleKind.fromWire(style['kind'] as String? ?? 'normal');
    return InlineSpanDto(
      start: (json['start'] as num).toInt(),
      end: (json['end'] as num).toInt(),
      kind: kind,
      footnoteId: style['footnote_id'] as String?,
    );
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is InlineSpanDto &&
          start == other.start &&
          end == other.end &&
          kind == other.kind &&
          footnoteId == other.footnoteId;

  @override
  int get hashCode => Object.hash(start, end, kind, footnoteId);
}

@immutable
class FootnotePayloadDto {
  final String marker;
  final String text;
  final int sourcePage;

  const FootnotePayloadDto({
    required this.marker,
    required this.text,
    required this.sourcePage,
  });

  factory FootnotePayloadDto.fromJson(Map<String, dynamic> json) =>
      FootnotePayloadDto(
        marker: json['marker'] as String,
        text: json['text'] as String,
        sourcePage: (json['source_page'] as num).toInt(),
      );
}

enum HybridKindDto {
  figure,
  table,
  equation;

  static HybridKindDto fromWire(String wire) => switch (wire) {
        'table' => HybridKindDto.table,
        'equation' => HybridKindDto.equation,
        _ => HybridKindDto.figure,
      };
}

@immutable
sealed class SemanticBlock {
  const SemanticBlock();

  int get id;
  List<SourceAnchorDto> get sourceMap;

  factory SemanticBlock.fromJson(Map<String, dynamic> json) {
    final type = json['type'] as String;
    final id = (json['id'] as num).toInt();
    final sourceMap = _parseSourceMap(json['source_map']);

    return switch (type) {
      'heading' => HeadingBlock(
          id: id,
          level: (json['level'] as num).toInt(),
          text: json['text'] as String,
          sourceMap: sourceMap,
        ),
      'paragraph' => ParagraphBlock(
          id: id,
          text: json['text'] as String,
          spans: _parseSpans(json['spans']),
          indent: json['indent'] as bool? ?? false,
          sourceMap: sourceMap,
        ),
      'blockquote' => BlockquoteBlock(
          id: id,
          text: json['text'] as String,
          spans: _parseSpans(json['spans']),
          sourceMap: sourceMap,
        ),
      'code_block' => CodeBlock(
          id: id,
          text: json['text'] as String,
          preserveNewlines: json['preserve_newlines'] as bool? ?? true,
          sourceMap: sourceMap,
        ),
      'hybrid_figure' => HybridFigureBlock(
          id: id,
          kind: HybridKindDto.fromWire(json['kind'] as String? ?? 'figure'),
          sourcePage: (json['source_page'] as num?)?.toInt() ??
              (sourceMap.isNotEmpty ? sourceMap.first.page : 0),
          cropRect: json['crop_rect'] != null
              ? NormRectDto.fromJson(
                  json['crop_rect'] as Map<String, dynamic>,
                )
              : (sourceMap.isNotEmpty
                  ? sourceMap.first.rect
                  : const NormRectDto(x0: 0, y0: 0, x1: 1, y1: 1)),
          aspectRatio: (json['aspect_ratio'] as num).toDouble(),
          invertInDarkMode: json['invert_in_dark_mode'] as bool? ?? false,
          caption: json['caption'] as String?,
          sourceMap: sourceMap,
        ),
      'scene_break' => SceneBreakBlock(
          id: id,
          glyph: json['glyph'] as String?,
        ),
      _ => throw FormatException('Unknown SemanticBlock type: $type'),
    };
  }

  static List<SourceAnchorDto> _parseSourceMap(dynamic raw) {
    if (raw is! List) return const [];
    return raw
        .map((e) => SourceAnchorDto.fromJson(e as Map<String, dynamic>))
        .toList(growable: false);
  }

  static List<InlineSpanDto> _parseSpans(dynamic raw) {
    if (raw is! List) return const [];
    return raw
        .map((e) => InlineSpanDto.fromJson(e as Map<String, dynamic>))
        .toList(growable: false);
  }
}

final class HeadingBlock extends SemanticBlock {
  @override
  final int id;
  final int level;
  final String text;
  @override
  final List<SourceAnchorDto> sourceMap;

  const HeadingBlock({
    required this.id,
    required this.level,
    required this.text,
    this.sourceMap = const [],
  });
}

final class ParagraphBlock extends SemanticBlock {
  @override
  final int id;
  final String text;
  final List<InlineSpanDto> spans;
  final bool indent;
  @override
  final List<SourceAnchorDto> sourceMap;

  const ParagraphBlock({
    required this.id,
    required this.text,
    this.spans = const [],
    this.indent = false,
    this.sourceMap = const [],
  });
}

final class BlockquoteBlock extends SemanticBlock {
  @override
  final int id;
  final String text;
  final List<InlineSpanDto> spans;
  @override
  final List<SourceAnchorDto> sourceMap;

  const BlockquoteBlock({
    required this.id,
    required this.text,
    this.spans = const [],
    this.sourceMap = const [],
  });
}

final class CodeBlock extends SemanticBlock {
  @override
  final int id;
  final String text;
  final bool preserveNewlines;
  @override
  final List<SourceAnchorDto> sourceMap;

  const CodeBlock({
    required this.id,
    required this.text,
    this.preserveNewlines = true,
    this.sourceMap = const [],
  });
}

final class HybridFigureBlock extends SemanticBlock {
  @override
  final int id;
  final HybridKindDto kind;
  final int sourcePage;
  final NormRectDto cropRect;
  final double aspectRatio;
  final bool invertInDarkMode;
  final String? caption;
  @override
  final List<SourceAnchorDto> sourceMap;

  const HybridFigureBlock({
    required this.id,
    required this.kind,
    required this.sourcePage,
    required this.cropRect,
    required this.aspectRatio,
    this.invertInDarkMode = false,
    this.caption,
    this.sourceMap = const [],
  });
}

final class SceneBreakBlock extends SemanticBlock {
  @override
  final int id;
  final String? glyph;

  const SceneBreakBlock({required this.id, this.glyph});

  @override
  List<SourceAnchorDto> get sourceMap => const [];
}

@immutable
class TocNode {
  final String title;
  final int level;
  final int chapterIndex;
  final int targetBlockId;
  final List<TocNode> children;

  const TocNode({
    required this.title,
    required this.level,
    required this.chapterIndex,
    required this.targetBlockId,
    this.children = const [],
  });

  factory TocNode.fromJson(Map<String, dynamic> json) => TocNode(
        title: json['title'] as String,
        level: (json['level'] as num).toInt(),
        chapterIndex: (json['chapter_index'] as num).toInt(),
        targetBlockId: (json['target_block_id'] as num).toInt(),
        children: (json['children'] as List<dynamic>? ?? const [])
            .map((e) => TocNode.fromJson(e as Map<String, dynamic>))
            .toList(growable: false),
      );
}

@immutable
class ChapterMeta {
  final int chapterIndex;
  final String title;
  final int wordCount;
  final int startSourcePage;
  final String fileName;

  const ChapterMeta({
    required this.chapterIndex,
    required this.title,
    required this.wordCount,
    required this.startSourcePage,
    required this.fileName,
  });

  factory ChapterMeta.fromJson(Map<String, dynamic> json) => ChapterMeta(
        chapterIndex: (json['chapter_index'] as num).toInt(),
        title: json['title'] as String,
        wordCount: (json['word_count'] as num).toInt(),
        startSourcePage: (json['start_source_page'] as num).toInt(),
        fileName: json['file_name'] as String,
      );
}

enum SplitStrategyUsed {
  tier1PdfOutline,
  tier2TypographicHeadings,
  tier3MonolithicChunks;

  static SplitStrategyUsed fromWire(String wire) => switch (wire) {
        'tier1_pdf_outline' => SplitStrategyUsed.tier1PdfOutline,
        'tier2_typographic_headings' =>
          SplitStrategyUsed.tier2TypographicHeadings,
        _ => SplitStrategyUsed.tier3MonolithicChunks,
      };
}

@immutable
class BookManifest {
  final int schemaVersion;
  final String bookId;
  final String title;
  final String? author;
  final String language;
  final int totalSourcePages;
  final int totalWords;
  final SplitStrategyUsed strategyUsed;
  final Map<String, dynamic> reflowConfig;
  final List<TocNode> toc;
  final List<ChapterMeta> chapters;

  const BookManifest({
    required this.schemaVersion,
    required this.bookId,
    required this.title,
    this.author,
    required this.language,
    required this.totalSourcePages,
    required this.totalWords,
    required this.strategyUsed,
    required this.reflowConfig,
    required this.toc,
    required this.chapters,
  });

  factory BookManifest.fromJsonString(String rawJson) =>
      BookManifest.fromJson(jsonDecode(rawJson) as Map<String, dynamic>);

  factory BookManifest.fromJson(Map<String, dynamic> json) => BookManifest(
        schemaVersion: (json['schema_version'] as num).toInt(),
        bookId: json['book_id'] as String,
        title: json['title'] as String,
        author: json['author'] as String?,
        language: json['language'] as String? ?? 'en',
        totalSourcePages: (json['total_source_pages'] as num).toInt(),
        totalWords: (json['total_words'] as num).toInt(),
        strategyUsed:
            SplitStrategyUsed.fromWire(json['strategy_used'] as String? ?? ''),
        reflowConfig:
            (json['reflow_config'] as Map<String, dynamic>? ?? const {}),
        toc: (json['toc'] as List<dynamic>? ?? const [])
            .map((e) => TocNode.fromJson(e as Map<String, dynamic>))
            .toList(growable: false),
        chapters: (json['chapters'] as List<dynamic>? ?? const [])
            .map((e) => ChapterMeta.fromJson(e as Map<String, dynamic>))
            .toList(growable: false),
      );
}

@immutable
class ChapterDoc {
  final int chapterIndex;
  final String title;
  final int wordCount;
  final List<SemanticBlock> blocks;
  final Map<String, FootnotePayloadDto> footnotes;

  const ChapterDoc({
    required this.chapterIndex,
    required this.title,
    required this.wordCount,
    required this.blocks,
    this.footnotes = const {},
  });

  factory ChapterDoc.fromJsonString(String rawJson) =>
      ChapterDoc.fromJson(jsonDecode(rawJson) as Map<String, dynamic>);

  factory ChapterDoc.fromJson(Map<String, dynamic> json) {
    final rawFootnotes = json['footnotes'] as Map<String, dynamic>? ?? const {};
    return ChapterDoc(
      chapterIndex: (json['chapter_index'] as num).toInt(),
      title: json['title'] as String,
      wordCount: (json['word_count'] as num).toInt(),
      blocks: (json['blocks'] as List<dynamic>? ?? const [])
          .map((e) => SemanticBlock.fromJson(e as Map<String, dynamic>))
          .toList(growable: false),
      footnotes: rawFootnotes.map(
        (key, value) => MapEntry(
          key,
          FootnotePayloadDto.fromJson(value as Map<String, dynamic>),
        ),
      ),
    );
  }
}

@immutable
class ReadingAnchor implements Comparable<ReadingAnchor> {
  final int chapterIndex;
  final int blockId;
  final int utf16Offset;

  const ReadingAnchor({
    required this.chapterIndex,
    required this.blockId,
    this.utf16Offset = 0,
  });

  @override
  int compareTo(ReadingAnchor other) {
    final chapterCmp = chapterIndex.compareTo(other.chapterIndex);
    if (chapterCmp != 0) return chapterCmp;
    final blockCmp = blockId.compareTo(other.blockId);
    if (blockCmp != 0) return blockCmp;
    return utf16Offset.compareTo(other.utf16Offset);
  }

  int compareWithinChapter(ReadingAnchor other) {
    final blockCmp = blockId.compareTo(other.blockId);
    if (blockCmp != 0) return blockCmp;
    return utf16Offset.compareTo(other.utf16Offset);
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ReadingAnchor &&
          chapterIndex == other.chapterIndex &&
          blockId == other.blockId &&
          utf16Offset == other.utf16Offset;

  @override
  int get hashCode => Object.hash(chapterIndex, blockId, utf16Offset);

  @override
  String toString() =>
      'ReadingAnchor(ch=$chapterIndex, block=$blockId, off=$utf16Offset)';
}

@immutable
class LayoutSignature {
  final double viewportWidth;
  final double viewportHeight;
  final String fontFamily;
  final double fontSize;
  final double lineHeight;
  final double paragraphSpacing;
  final double horizontalMargin;
  final TextAlign textAlign;
  final bool hyphenationEnabled;

  const LayoutSignature({
    required this.viewportWidth,
    required this.viewportHeight,
    required this.fontFamily,
    required this.fontSize,
    required this.lineHeight,
    required this.paragraphSpacing,
    required this.horizontalMargin,
    required this.textAlign,
    required this.hyphenationEnabled,
  });

  factory LayoutSignature.fromSettings({
    required TypographySettings settings,
    required double viewportWidth,
    required double viewportHeight,
  }) =>
      LayoutSignature(
        viewportWidth: viewportWidth,
        viewportHeight: viewportHeight,
        fontFamily: settings.fontFamily,
        fontSize: settings.fontSize,
        lineHeight: settings.lineHeight,
        paragraphSpacing: settings.paragraphSpacing,
        horizontalMargin: settings.horizontalMargin,
        textAlign: settings.textAlign,
        hyphenationEnabled: settings.hyphenationEnabled,
      );

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is LayoutSignature &&
          viewportWidth == other.viewportWidth &&
          viewportHeight == other.viewportHeight &&
          fontFamily == other.fontFamily &&
          fontSize == other.fontSize &&
          lineHeight == other.lineHeight &&
          paragraphSpacing == other.paragraphSpacing &&
          horizontalMargin == other.horizontalMargin &&
          textAlign == other.textAlign &&
          hyphenationEnabled == other.hyphenationEnabled;

  @override
  int get hashCode => Object.hash(
        viewportWidth,
        viewportHeight,
        fontFamily,
        fontSize,
        lineHeight,
        paragraphSpacing,
        horizontalMargin,
        textAlign,
        hyphenationEnabled,
      );
}

@immutable
sealed class PageElement {
  const PageElement();
  int get blockId;
  double get yOffset;
  double get height;
  double get insetLeft;
}

final class TextBlockSlice extends PageElement {
  @override
  final int blockId;
  @override
  final double yOffset;
  @override
  final double height;
  @override
  final double insetLeft;
  final double clipTop;
  final double clipBottom;
  final int startUtf16;
  final int endUtf16;
  final int lineCount;

  const TextBlockSlice({
    required this.blockId,
    required this.yOffset,
    required this.height,
    required this.clipTop,
    required this.clipBottom,
    required this.insetLeft,
    required this.startUtf16,
    required this.endUtf16,
    required this.lineCount,
  });

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is TextBlockSlice &&
          blockId == other.blockId &&
          yOffset == other.yOffset &&
          height == other.height &&
          clipTop == other.clipTop &&
          clipBottom == other.clipBottom &&
          insetLeft == other.insetLeft &&
          startUtf16 == other.startUtf16 &&
          endUtf16 == other.endUtf16 &&
          lineCount == other.lineCount;

  @override
  int get hashCode => Object.hash(
        blockId,
        yOffset,
        height,
        clipTop,
        clipBottom,
        insetLeft,
        startUtf16,
        endUtf16,
        lineCount,
      );
}

final class VisualBlockSlice extends PageElement {
  @override
  final int blockId;
  @override
  final double yOffset;
  @override
  final double height;
  @override
  final double insetLeft;
  final SemanticBlock block;

  const VisualBlockSlice({
    required this.blockId,
    required this.yOffset,
    required this.height,
    required this.insetLeft,
    required this.block,
  });

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is VisualBlockSlice &&
          blockId == other.blockId &&
          yOffset == other.yOffset &&
          height == other.height &&
          insetLeft == other.insetLeft &&
          block == other.block;

  @override
  int get hashCode => Object.hash(blockId, yOffset, height, insetLeft, block);
}

@immutable
class PageSlice {
  final int pageIndex;
  final int chapterIndex;
  final List<PageElement> elements;
  final ReadingAnchor firstAnchor;
  final ReadingAnchor lastAnchor;

  const PageSlice({
    required this.pageIndex,
    required this.chapterIndex,
    required this.elements,
    required this.firstAnchor,
    required this.lastAnchor,
  });

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is PageSlice &&
          pageIndex == other.pageIndex &&
          chapterIndex == other.chapterIndex &&
          firstAnchor == other.firstAnchor &&
          lastAnchor == other.lastAnchor &&
          listEquals(elements, other.elements);

  @override
  int get hashCode => Object.hash(
        pageIndex,
        chapterIndex,
        firstAnchor,
        lastAnchor,
        Object.hashAll(elements),
      );
}

@immutable
class HighlightRange {
  final String annotationId;
  final int blockId;
  final int startUtf16;
  final int endUtf16;
  final Color color;

  const HighlightRange({
    required this.annotationId,
    required this.blockId,
    required this.startUtf16,
    required this.endUtf16,
    required this.color,
  });

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is HighlightRange &&
          annotationId == other.annotationId &&
          blockId == other.blockId &&
          startUtf16 == other.startUtf16 &&
          endUtf16 == other.endUtf16 &&
          color == other.color;

  @override
  int get hashCode =>
      Object.hash(annotationId, blockId, startUtf16, endUtf16, color);
}

/// Builds a styled [TextSpan] whose UTF-16 code unit offsets align 1:1 with the
/// source block text emitted by Rust (`InlineSpan.start` / `InlineSpan.end`).
TextSpan buildBlockTextSpan(
  SemanticBlock block,
  TypographySettings settings,
) {
  final palette = settings.palette;
  switch (block) {
    case HeadingBlock(:final level, :final text):
      final scale = switch (level) {
        <= 1 => 1.45,
        2 => 1.25,
        3 => 1.12,
        _ => 1.05,
      };
      return TextSpan(
        text: text,
        style: TextStyle(
          fontFamily: settings.fontFamily,
          fontSize: settings.fontSize * scale,
          fontWeight: FontWeight.w700,
          height: (settings.lineHeight * 0.90).clamp(1.15, 1.8),
          color: palette.foreground,
        ),
      );

    case ParagraphBlock(:final text, :final spans):
      final base = TextStyle(
        fontFamily: settings.fontFamily,
        fontSize: settings.fontSize,
        height: settings.lineHeight,
        color: palette.foreground,
      );
      return _buildRichTextSpan(text, spans, base, palette);

    case BlockquoteBlock(:final text, :final spans):
      final base = TextStyle(
        fontFamily: settings.fontFamily,
        fontSize: settings.fontSize * 0.94,
        height: settings.lineHeight,
        fontStyle: FontStyle.italic,
        color: palette.mutedForeground,
      );
      return _buildRichTextSpan(text, spans, base, palette);

    case CodeBlock(:final text):
      return TextSpan(
        text: text,
        style: TextStyle(
          fontFamily: 'JetBrainsMono',
          fontSize: settings.fontSize * 0.86,
          height: 1.40,
          color: palette.foreground,
        ),
      );

    case HybridFigureBlock(:final caption):
      return TextSpan(
        text: caption ?? '',
        style: TextStyle(
          fontFamily: 'Inter',
          fontSize: (settings.fontSize * 0.82).clamp(11.0, 18.0),
          height: 1.35,
          color: palette.mutedForeground,
        ),
      );

    case SceneBreakBlock(:final glyph):
      return TextSpan(
        text: glyph ?? '*  *  *',
        style: TextStyle(
          fontFamily: settings.fontFamily,
          fontSize: settings.fontSize,
          height: 1.4,
          letterSpacing: 3.0,
          color: palette.mutedForeground,
        ),
      );
  }
}

TextSpan _buildRichTextSpan(
  String text,
  List<InlineSpanDto> spans,
  TextStyle baseStyle,
  VellumThemePalette palette,
) {
  if (spans.isEmpty || text.isEmpty) {
    return TextSpan(text: text, style: baseStyle);
  }

  final sorted = List<InlineSpanDto>.from(spans)
    ..sort((a, b) => a.start.compareTo(b.start));
  final children = <TextSpan>[];
  var cursor = 0;

  for (final span in sorted) {
    final start = span.start.clamp(cursor, text.length);
    final end = span.end.clamp(start, text.length);
    if (start > cursor) {
      children.add(TextSpan(text: text.substring(cursor, start)));
    }
    if (end > start) {
      children.add(
        TextSpan(
          text: text.substring(start, end),
          style: _styleForKind(span.kind, baseStyle, palette),
        ),
      );
    }
    cursor = end;
  }

  if (cursor < text.length) {
    children.add(TextSpan(text: text.substring(cursor)));
  }

  return TextSpan(style: baseStyle, children: children);
}

TextStyle _styleForKind(
  SpanStyleKind kind,
  TextStyle base,
  VellumThemePalette palette,
) {
  final fontSize = base.fontSize ?? 18.0;
  return switch (kind) {
    SpanStyleKind.normal => base,
    SpanStyleKind.italic => base.copyWith(fontStyle: FontStyle.italic),
    SpanStyleKind.bold => base.copyWith(fontWeight: FontWeight.w700),
    SpanStyleKind.boldItalic => base.copyWith(
        fontWeight: FontWeight.w700,
        fontStyle: FontStyle.italic,
      ),
    SpanStyleKind.monospace => base.copyWith(
        fontFamily: 'JetBrainsMono',
        fontSize: fontSize * 0.90,
      ),
    SpanStyleKind.superscript => base.copyWith(
        fontSize: fontSize * 0.72,
        fontFeatures: const [FontFeature.superscripts()],
      ),
    SpanStyleKind.footnoteRef => base.copyWith(
        fontSize: fontSize * 0.76,
        fontWeight: FontWeight.w600,
        color: palette.accent,
        backgroundColor: palette.footnotePill,
        fontFeatures: const [FontFeature.superscripts()],
      ),
  };
}
