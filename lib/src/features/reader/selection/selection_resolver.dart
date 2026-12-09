import 'dart:convert';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/pagination/paginator.dart';

enum HighlightColorToken {
  amber(
    token: 'amber',
    label: 'Amber',
    lightSwatch: Color(0xFFF59E0B),
    darkSwatch: Color(0xFFFBBF24),
    lightWash: Color(0x59F59E0B),
    darkWash: Color(0x4DFBBF24),
  ),
  sage(
    token: 'sage',
    label: 'Sage',
    lightSwatch: Color(0xFF10B981),
    darkSwatch: Color(0xFF34D399),
    lightWash: Color(0x5910B981),
    darkWash: Color(0x4D34D399),
  ),
  sky(
    token: 'sky',
    label: 'Sky',
    lightSwatch: Color(0xFF0EA5E9),
    darkSwatch: Color(0xFF38BDF8),
    lightWash: Color(0x590EA5E9),
    darkWash: Color(0x4D38BDF8),
  ),
  rose(
    token: 'rose',
    label: 'Rose',
    lightSwatch: Color(0xFFF43F5E),
    darkSwatch: Color(0xFFFB7185),
    lightWash: Color(0x59F43F5E),
    darkWash: Color(0x4DFB7185),
  ),
  violet(
    token: 'violet',
    label: 'Violet',
    lightSwatch: Color(0xFF8B5CF6),
    darkSwatch: Color(0xFFA78BFA),
    lightWash: Color(0x598B5CF6),
    darkWash: Color(0x4DA78BFA),
  );

  final String token;
  final String label;
  final Color lightSwatch;
  final Color darkSwatch;
  final Color lightWash;
  final Color darkWash;

  const HighlightColorToken({
    required this.token,
    required this.label,
    required this.lightSwatch,
    required this.darkSwatch,
    required this.lightWash,
    required this.darkWash,
  });

  Color swatch(bool isDark) => isDark ? darkSwatch : lightSwatch;
  Color wash(bool isDark) => isDark ? darkWash : lightWash;

  static HighlightColorToken fromToken(String raw) {
    return switch (raw.toLowerCase()) {
      'sage' || 'mint' || 'green' => HighlightColorToken.sage,
      'sky' || 'blue' => HighlightColorToken.sky,
      'rose' || 'pink' => HighlightColorToken.rose,
      'violet' || 'purple' => HighlightColorToken.violet,
      _ => HighlightColorToken.amber,
    };
  }
}

@immutable
class SelectionPoint implements Comparable<SelectionPoint> {
  final int blockId;
  final int utf16Offset;

  const SelectionPoint({
    required this.blockId,
    required this.utf16Offset,
  });

  @override
  int compareTo(SelectionPoint other) {
    final blockCmp = blockId.compareTo(other.blockId);
    if (blockCmp != 0) return blockCmp;
    return utf16Offset.compareTo(other.utf16Offset);
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is SelectionPoint &&
          blockId == other.blockId &&
          utf16Offset == other.utf16Offset;

  @override
  int get hashCode => Object.hash(blockId, utf16Offset);
}

@immutable
class ActiveTextSelection {
  final SelectionPoint start;
  final SelectionPoint end;
  final String? existingAnnotationId;
  final HighlightColorToken colorToken;
  final String? existingNoteMarkdown;

  const ActiveTextSelection({
    required this.start,
    required this.end,
    this.existingAnnotationId,
    this.colorToken = HighlightColorToken.amber,
    this.existingNoteMarkdown,
  });

  bool get isExistingHighlight => existingAnnotationId != null;

  ActiveTextSelection get normalized {
    if (start.compareTo(end) <= 0) return this;
    return ActiveTextSelection(
      start: end,
      end: start,
      existingAnnotationId: existingAnnotationId,
      colorToken: colorToken,
      existingNoteMarkdown: existingNoteMarkdown,
    );
  }

  ActiveTextSelection copyWith({
    SelectionPoint? start,
    SelectionPoint? end,
    String? existingAnnotationId,
    HighlightColorToken? colorToken,
    String? existingNoteMarkdown,
  }) {
    return ActiveTextSelection(
      start: start ?? this.start,
      end: end ?? this.end,
      existingAnnotationId: existingAnnotationId ?? this.existingAnnotationId,
      colorToken: colorToken ?? this.colorToken,
      existingNoteMarkdown: existingNoteMarkdown ?? this.existingNoteMarkdown,
    );
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ActiveTextSelection &&
          start == other.start &&
          end == other.end &&
          existingAnnotationId == other.existingAnnotationId &&
          colorToken == other.colorToken &&
          existingNoteMarkdown == other.existingNoteMarkdown;

  @override
  int get hashCode => Object.hash(
        start,
        end,
        existingAnnotationId,
        colorToken,
        existingNoteMarkdown,
      );
}

@immutable
class SelectionGeometry {
  final List<Rect> highlightBoxes;
  final Offset startHandleAnchor;
  final double startLineHeight;
  final Offset endHandleAnchor;
  final double endLineHeight;
  final Rect boundingRect;

  const SelectionGeometry({
    required this.highlightBoxes,
    required this.startHandleAnchor,
    required this.startLineHeight,
    required this.endHandleAnchor,
    required this.endLineHeight,
    required this.boundingRect,
  });

  static const empty = SelectionGeometry(
    highlightBoxes: [],
    startHandleAnchor: Offset.zero,
    startLineHeight: 0,
    endHandleAnchor: Offset.zero,
    endLineHeight: 0,
    boundingRect: Rect.zero,
  );

  bool get isEmpty => highlightBoxes.isEmpty;
}

@immutable
class SelectionPayload {
  final String quotedText;
  final List<SourceAnchorDto> sourceAnchors;
  final String sourceAnchorsJson;

  const SelectionPayload({
    required this.quotedText,
    required this.sourceAnchors,
    required this.sourceAnchorsJson,
  });
}

class SelectionResolver {
  /// Maps a viewport tap/drag point onto `(blockId, utf16Offset)` within
  /// [slice], snapping cleanly to the nearest visible [TextBlockSlice] when
  /// the pointer falls inside paragraph gaps or slightly outside bounds.
  static SelectionPoint? pointFromOffset({
    required PageSlice slice,
    required ChapterDoc chapter,
    required TextPainterPool painterPool,
    required Offset localPosition,
    required double viewportWidth,
    double verticalProbeOffset = 0.0,
  }) {
    final textSlices = slice.elements.whereType<TextBlockSlice>().toList();
    if (textSlices.isEmpty) return null;

    final probeY = localPosition.dy + verticalProbeOffset;
    TextBlockSlice? chosen;
    var bestDist = double.infinity;

    for (final el in textSlices) {
      if (probeY >= el.yOffset && probeY <= el.yOffset + el.height) {
        chosen = el;
        break;
      }
      final dist = probeY < el.yOffset
          ? el.yOffset - probeY
          : probeY - (el.yOffset + el.height);
      if (dist < bestDist) {
        bestDist = dist;
        chosen = el;
      }
    }

    if (chosen == null) return null;
    final tp = painterPool.acquire(chapter.chapterIndex, chosen.blockId);
    final dx = (localPosition.dx - chosen.insetLeft).clamp(0.0, tp.width);
    final clampedY = probeY.clamp(chosen.yOffset, chosen.yOffset + chosen.height);
    final dy = (clampedY - chosen.yOffset + chosen.clipTop)
        .clamp(0.0, tp.height);
    final pos = tp.getPositionForOffset(Offset(dx, dy));
    final offset = pos.offset.clamp(chosen.startUtf16, chosen.endUtf16);
    return SelectionPoint(blockId: chosen.blockId, utf16Offset: offset);
  }

  /// Selects the word boundary around [localPosition] for long-press activation.
  static ActiveTextSelection? selectWordAtOffset({
    required PageSlice slice,
    required ChapterDoc chapter,
    required TextPainterPool painterPool,
    required Offset localPosition,
    required double viewportWidth,
  }) {
    final hit = hitTestPageSlice(
      slice: slice,
      chapter: chapter,
      painterPool: painterPool,
      localPosition: localPosition,
      viewportWidth: viewportWidth,
    );
    if (hit == null) return null;

    final textSlices = slice.elements.whereType<TextBlockSlice>();
    final el = textSlices.cast<TextBlockSlice?>().firstWhere(
          (e) => e?.blockId == hit.blockId,
          orElse: () => null,
        );
    if (el == null) return null;

    final tp = painterPool.acquire(chapter.chapterIndex, hit.blockId);
    final text = _extractBlockText(chapter, hit.blockId);
    if (text.isEmpty) return null;

    var probeOffset = hit.utf16Offset.clamp(el.startUtf16, el.endUtf16);
    if (probeOffset >= text.length && probeOffset > 0) {
      probeOffset = text.length - 1;
    }

    var range = tp.getWordBoundary(TextPosition(offset: probeOffset));
    if (range.start == range.end && probeOffset > el.startUtf16) {
      range = tp.getWordBoundary(TextPosition(offset: probeOffset - 1));
    }
    final start = range.start.clamp(el.startUtf16, el.endUtf16);
    final end = range.end.clamp(start, el.endUtf16);
    if (end <= start) return null;

    return ActiveTextSelection(
      start: SelectionPoint(blockId: hit.blockId, utf16Offset: start),
      end: SelectionPoint(blockId: hit.blockId, utf16Offset: end),
    );
  }

  /// Computes clipped viewport highlight rects & start/end handle anchors across
  /// one or more blocks visible on [slice].
  static SelectionGeometry computeGeometry({
    required ActiveTextSelection selection,
    required PageSlice slice,
    required ChapterDoc chapter,
    required TextPainterPool painterPool,
    required double viewportWidth,
  }) {
    final norm = selection.normalized;
    final boxes = <Rect>[];
    Rect? firstBox;
    Rect? lastBox;
    Rect? unionRect;

    for (final el in slice.elements) {
      if (el is! TextBlockSlice) continue;
      if (el.blockId < norm.start.blockId || el.blockId > norm.end.blockId) {
        continue;
      }

      final rawStart = el.blockId == norm.start.blockId
          ? norm.start.utf16Offset
          : el.startUtf16;
      final rawEnd = el.blockId == norm.end.blockId
          ? norm.end.utf16Offset
          : el.endUtf16;
      final start = rawStart.clamp(el.startUtf16, el.endUtf16);
      final end = rawEnd.clamp(start, el.endUtf16);
      if (end <= start) continue;

      final tp = painterPool.acquire(chapter.chapterIndex, el.blockId);
      final clipBounds = Rect.fromLTWH(
        el.insetLeft,
        el.yOffset,
        math.max(1.0, viewportWidth - (el.insetLeft * 2)),
        el.height,
      );
      final textBoxes = tp.getBoxesForSelection(
        TextSelection(baseOffset: start, extentOffset: end),
      );
      final dx = el.insetLeft;
      final dy = el.yOffset - el.clipTop;

      for (final tb in textBoxes) {
        final shifted = tb.toRect().shift(Offset(dx, dy));
        final clipped = shifted.intersect(clipBounds);
        if (clipped.width <= 0.1 || clipped.height <= 0.1) continue;
        boxes.add(clipped);
        firstBox ??= clipped;
        lastBox = clipped;
        unionRect = unionRect == null
            ? clipped
            : unionRect.expandToInclude(clipped);
      }
    }

    if (boxes.isEmpty || firstBox == null || lastBox == null || unionRect == null) {
      return SelectionGeometry.empty;
    }

    return SelectionGeometry(
      highlightBoxes: boxes,
      startHandleAnchor: firstBox.bottomLeft,
      startLineHeight: firstBox.height,
      endHandleAnchor: lastBox.bottomRight,
      endLineHeight: lastBox.height,
      boundingRect: unionRect,
    );
  }

  /// Extracts selected UTF-16 substrings and merged PDF [SourceAnchorDto] rects
  /// for persistence and X-Ray Source Peek.
  static SelectionPayload extractPayload({
    required ActiveTextSelection selection,
    required ChapterDoc chapter,
  }) {
    final norm = selection.normalized;
    final quotedParts = <String>[];
    final mergedByPage = <int, NormRectDto>{};

    for (final block in chapter.blocks) {
      if (block.id < norm.start.blockId || block.id > norm.end.blockId) {
        continue;
      }
      final text = _extractTextForBlock(block);
      if (text.isNotEmpty) {
        final s = (block.id == norm.start.blockId ? norm.start.utf16Offset : 0)
            .clamp(0, text.length);
        final e = (block.id == norm.end.blockId
                ? norm.end.utf16Offset
                : text.length)
            .clamp(s, text.length);
        if (e > s) {
          quotedParts.add(text.substring(s, e));
        }
      }

      for (final anchor in block.sourceMap) {
        final prev = mergedByPage[anchor.page];
        mergedByPage[anchor.page] = prev == null
            ? anchor.rect
            : NormRectDto(
                x0: math.min(prev.x0, anchor.rect.x0),
                y0: math.min(prev.y0, anchor.rect.y0),
                x1: math.max(prev.x1, anchor.rect.x1),
                y1: math.max(prev.y1, anchor.rect.y1),
              );
      }
    }

    final anchors = mergedByPage.entries
        .map((e) => SourceAnchorDto(page: e.key, rect: e.value))
        .toList()
      ..sort((a, b) => a.page.compareTo(b.page));

    final jsonStr = jsonEncode(anchors.map((a) => a.toJson()).toList());
    return SelectionPayload(
      quotedText: quotedParts.join('\n\n'),
      sourceAnchors: anchors,
      sourceAnchorsJson: jsonStr,
    );
  }

  /// Extracts a clean lookup word when [quotedText] represents a single word.
  static String? extractSingleWord(String quotedText) {
    final trimmed = quotedText
        .replaceAll(RegExp(r'[\u00AD\u200B-\u200D\uFEFF]'), '')
        .replaceAll('\uFB00', 'ff')
        .replaceAll('\uFB01', 'fi')
        .replaceAll('\uFB02', 'fl')
        .replaceAll('\uFB03', 'ffi')
        .replaceAll('\uFB04', 'ffl')
        .trim();
    if (trimmed.isEmpty || trimmed.contains(RegExp(r'\s'))) return null;
    final cleaned = trimmed.replaceAll(
      RegExp(r"^[^\p{L}\p{N}'’]+|[^\p{L}\p{N}'’]+$", unicode: true),
      '',
    );
    return cleaned.isEmpty ? null : cleaned;
  }

  static String _extractBlockText(ChapterDoc chapter, int blockId) {
    for (final b in chapter.blocks) {
      if (b.id == blockId) return _extractTextForBlock(b);
    }
    return '';
  }

  static String _extractTextForBlock(SemanticBlock block) => switch (block) {
        HeadingBlock(:final text) => text,
        ParagraphBlock(:final text) => text,
        BlockquoteBlock(:final text) => text,
        CodeBlock(:final text) => text,
        HybridFigureBlock(:final caption) => caption ?? '',
        SceneBreakBlock(:final glyph) => glyph ?? '',
      };
}
