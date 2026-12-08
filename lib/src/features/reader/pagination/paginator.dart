import 'dart:async';
import 'dart:collection';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';

/// Result of a tap/pointer hit-test inside a paginated [PageSlice].
@immutable
class PageHitTestResult {
  final int blockId;
  final int utf16Offset;
  final String? footnoteId;

  const PageHitTestResult({
    required this.blockId,
    required this.utf16Offset,
    this.footnoteId,
  });

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is PageHitTestResult &&
          blockId == other.blockId &&
          utf16Offset == other.utf16Offset &&
          footnoteId == other.footnoteId;

  @override
  int get hashCode => Object.hash(blockId, utf16Offset, footnoteId);
}

class _ChapterLayoutRecipe {
  final ChapterDoc chapter;
  final TypographySettings settings;
  final double viewportWidth;
  final Map<int, SemanticBlock> blocksById;

  _ChapterLayoutRecipe({
    required this.chapter,
    required this.settings,
    required this.viewportWidth,
  }) : blocksById = {for (final b in chapter.blocks) b.id: b};
}

/// Bounded LRU cache of laid-out [TextPainter] instances scoped by up to
/// [maxPages] recently active pages. Evicted painters are disposed immediately.
class TextPainterPool {
  final int maxPages;
  final LinkedHashMap<String, Set<String>> _pageLru = LinkedHashMap();
  final Map<String, TextPainter> _painters = {};
  final Map<int, _ChapterLayoutRecipe> _recipes = {};
  int _disposedCount = 0;

  TextPainterPool({this.maxPages = 5}) : assert(maxPages >= 1);

  int get activePageCount => _pageLru.length;
  int get cachedPainterCount => _painters.length;
  int get disposedCount => _disposedCount;

  static String _pageKey(int chapterIndex, int pageIndex) =>
      '$chapterIndex:$pageIndex';

  static String _blockKey(int chapterIndex, int blockId) =>
      '$chapterIndex:$blockId';

  /// Registers chapter layout parameters so evicted blocks can be rebuilt
  /// lazily on demand if the user scrubs back to them.
  void registerChapter(
    ChapterDoc chapter,
    TypographySettings settings,
    double viewportWidth,
  ) {
    final existing = _recipes[chapter.chapterIndex];
    final changed = existing == null ||
        existing.viewportWidth != viewportWidth ||
        existing.settings.requiresRepagination(settings) ||
        existing.settings.themeId != settings.themeId;
    if (changed) {
      evictChapter(chapter.chapterIndex);
      _recipes[chapter.chapterIndex] = _ChapterLayoutRecipe(
        chapter: chapter,
        settings: settings,
        viewportWidth: viewportWidth,
      );
    }
  }

  /// Stores a laid-out [TextPainter] associated with `(chapterIndex, pageIndex)`
  /// and enforces the [maxPages] LRU eviction budget.
  void putPagePainter({
    required int chapterIndex,
    required int pageIndex,
    required int blockId,
    required TextPainter painter,
  }) {
    final bKey = _blockKey(chapterIndex, blockId);
    final old = _painters[bKey];
    if (old != null && !identical(old, painter)) {
      old.dispose();
      _disposedCount++;
    }
    _painters[bKey] = painter;

    final pKey = _pageKey(chapterIndex, pageIndex);
    final set = _pageLru.remove(pKey) ?? <String>{};
    set.add(bKey);
    _pageLru[pKey] = set;

    _evictOverflowPages();
  }

  /// Marks all text blocks on [slice] as active in the LRU window and evicts
  /// older pages beyond [maxPages].
  void warmPage(PageSlice slice) {
    final blockIds = <int>[
      for (final el in slice.elements)
        if (el is TextBlockSlice) el.blockId,
    ];
    touchPage(
      chapterIndex: slice.chapterIndex,
      pageIndex: slice.pageIndex,
      blockIds: blockIds,
    );
  }

  /// Promotes `(chapterIndex, pageIndex)` to MRU and evicts overflow pages.
  void touchPage({
    required int chapterIndex,
    required int pageIndex,
    required List<int> blockIds,
  }) {
    final pKey = _pageKey(chapterIndex, pageIndex);
    final set = _pageLru.remove(pKey) ?? <String>{};
    for (final blockId in blockIds) {
      set.add(_blockKey(chapterIndex, blockId));
    }
    _pageLru[pKey] = set;
    _evictOverflowPages();
  }

  /// Returns a laid-out [TextPainter] for `(chapterIndex, blockId)`, lazily
  /// building it from the registered chapter recipe if it was evicted.
  TextPainter acquire(int chapterIndex, int blockId) {
    final bKey = _blockKey(chapterIndex, blockId);
    final existing = _painters[bKey];
    if (existing != null) {
      return existing;
    }

    final recipe = _recipes[chapterIndex];
    final block = recipe?.blocksById[blockId];
    if (recipe == null || block == null) {
      throw StateError(
        'No TextPainter cached or recipe registered for ch=$chapterIndex block=$blockId',
      );
    }

    final tp = _layoutBlockTextPainter(
      block: block,
      settings: recipe.settings,
      viewportWidth: recipe.viewportWidth,
    );
    _painters[bKey] = tp;
    return tp;
  }

  void evictChapter(int chapterIndex) {
    final prefix = '$chapterIndex:';
    final pageKeys = _pageLru.keys.where((k) => k.startsWith(prefix)).toList();
    for (final k in pageKeys) {
      _pageLru.remove(k);
    }
    final blockKeys = _painters.keys.where((k) => k.startsWith(prefix)).toList();
    for (final bKey in blockKeys) {
      final tp = _painters.remove(bKey);
      if (tp != null) {
        tp.dispose();
        _disposedCount++;
      }
    }
  }

  void clear() {
    for (final tp in _painters.values) {
      tp.dispose();
      _disposedCount++;
    }
    _painters.clear();
    _pageLru.clear();
    _recipes.clear();
  }

  void _evictOverflowPages() {
    while (_pageLru.length > maxPages) {
      final oldestKey = _pageLru.keys.first;
      final candidateBlocks = _pageLru.remove(oldestKey);
      if (candidateBlocks == null) continue;

      for (final bKey in candidateBlocks) {
        final stillReferenced = _pageLru.values.any((s) => s.contains(bKey));
        if (!stillReferenced) {
          final tp = _painters.remove(bKey);
          if (tp != null) {
            tp.dispose();
            _disposedCount++;
          }
        }
      }
    }
  }
}

/// Time-sliced UI-isolate paginator converting [ChapterDoc] blocks into
/// non-overlapping [PageSlice] screens using native Flutter [TextPainter].
class ChapterPaginator {
  final TypographySettings settings;
  final double viewportWidth;
  final double viewportHeight;
  final double verticalPadding;
  final double? topPadding;
  final double? bottomPadding;
  final TextPainterPool? painterPool;

  const ChapterPaginator({
    required this.settings,
    required this.viewportWidth,
    required this.viewportHeight,
    this.verticalPadding = 0.0,
    this.topPadding,
    this.bottomPadding,
    this.painterPool,
  });

  double get effectiveTopPadding => topPadding ?? verticalPadding;
  double get effectiveBottomPadding => bottomPadding ?? verticalPadding;

  double get contentHeight =>
      (viewportHeight - effectiveTopPadding - effectiveBottomPadding)
          .clamp(48.0, double.infinity);

  /// Paginates [chapter] incrementally on the UI isolate, yielding progressive
  /// page snapshots approximately every 2.5ms to sustain 120fps responsiveness.
  Stream<List<PageSlice>> paginateIncremental(ChapterDoc chapter) async* {
    painterPool?.registerChapter(chapter, settings, viewportWidth);

    if (chapter.blocks.isEmpty) {
      yield const <PageSlice>[];
      return;
    }

    final sw = Stopwatch()..start();
    final pages = <PageSlice>[];
    final prelaidPainters = <int, TextPainter>{};

    TextPainter getOrLayoutPainter(SemanticBlock block) {
      return prelaidPainters.putIfAbsent(
        block.id,
        () => _layoutBlockTextPainter(
          block: block,
          settings: settings,
          viewportWidth: viewportWidth,
        ),
      );
    }

    final currentElements = <PageElement>[];
    var cursorY = 0.0;

    void flushPage() {
      if (currentElements.isEmpty) return;
      final pageIndex = pages.length;
      final slice = _buildPageSlice(
        pageIndex: pageIndex,
        chapterIndex: chapter.chapterIndex,
        elements: List<PageElement>.unmodifiable(currentElements),
      );
      pages.add(slice);
      if (painterPool != null) {
        for (final el in currentElements) {
          if (el is TextBlockSlice) {
            final tp = prelaidPainters[el.blockId];
            if (tp != null) {
              painterPool!.putPagePainter(
                chapterIndex: chapter.chapterIndex,
                pageIndex: pageIndex,
                blockId: el.blockId,
                painter: tp,
              );
            }
          }
        }
      }
      currentElements.clear();
      cursorY = 0.0;
    }

    for (var i = 0; i < chapter.blocks.length; i++) {
      final block = chapter.blocks[i];

      if (block is HybridFigureBlock || block is SceneBreakBlock) {
        final height = _visualBlockHeight(block);
        if (cursorY > 0.0 && cursorY + height > contentHeight + 0.01) {
          flushPage();
        }
        final insetLeft = settings.horizontalMargin;
        currentElements.add(
          VisualBlockSlice(
            blockId: block.id,
            yOffset: effectiveTopPadding + cursorY,
            height: height,
            insetLeft: insetLeft,
            block: block,
          ),
        );
        cursorY += height + settings.paragraphSpacing;
      } else {
        final tp = getOrLayoutPainter(block);
        final lines = tp.computeLineMetrics();
        final textLen = _blockTextLength(block);
        final insetLeft = _insetLeftForBlock(block, settings);

        // Heading keep-with-next (>= 2 lines of the following block).
        if (block is HeadingBlock && i + 1 < chapter.blocks.length) {
          final nextBlock = chapter.blocks[i + 1];
          final nextMinHeight = _keepWithNextMinHeight(
            nextBlock,
            getOrLayoutPainter,
          );
          final headingHeight = tp.height;
          if (cursorY > 0.0 &&
              cursorY + headingHeight + settings.paragraphSpacing + nextMinHeight >
                  contentHeight + 0.01) {
            flushPage();
          }
        }

        if (lines.isEmpty) {
          final h = math.min(tp.height.clamp(0.0, contentHeight), contentHeight);
          if (cursorY > 0.0 && cursorY + h > contentHeight + 0.01) {
            flushPage();
          }
          currentElements.add(
            TextBlockSlice(
              blockId: block.id,
              yOffset: effectiveTopPadding + cursorY,
              height: h,
              clipTop: 0.0,
              clipBottom: h,
              insetLeft: insetLeft,
              startUtf16: 0,
              endUtf16: textLen,
              lineCount: 0,
            ),
          );
          cursorY += h + settings.paragraphSpacing;
        } else {
          var lineStart = 0;
          while (lineStart < lines.length) {
            final clipTop = _lineTop(lines, lineStart);
            final remainingHeight = contentHeight - cursorY;

            var fitEnd = lineStart;
            for (var k = lineStart + 1; k <= lines.length; k++) {
              final bottom = _lineBottom(lines, k - 1, tp.height);
              if (bottom - clipTop <= remainingHeight + 0.01) {
                fitEnd = k;
              } else {
                break;
              }
            }

            if (fitEnd == lineStart) {
              if (cursorY > 0.0) {
                flushPage();
                continue;
              }
              fitEnd = lineStart + 1;
            }

            final linesOnPage = fitEnd - lineStart;
            final linesRemainingAfter = lines.length - fitEnd;

            // Orphan guard: never strand 1 line of a multi-line block at bottom.
            if (linesRemainingAfter > 0 && linesOnPage == 1 && cursorY > 0.0) {
              flushPage();
              continue;
            }

            // Widow guard: never strand 1 line at top of the next page.
            if (linesRemainingAfter == 1) {
              if (linesOnPage >= 3) {
                fitEnd -= 1;
              } else if (linesOnPage == 2 && cursorY > 0.0) {
                flushPage();
                continue;
              }
            }

            final clipBottom = _lineBottom(lines, fitEnd - 1, tp.height);
            final sliceHeight = (clipBottom - clipTop).clamp(0.0, contentHeight);
            final startUtf16 = _lineStartUtf16(tp, lines, lineStart, textLen);
            final endUtf16 =
                _lineEndUtf16(tp, lines, fitEnd, textLen, startUtf16);

            currentElements.add(
              TextBlockSlice(
                blockId: block.id,
                yOffset: effectiveTopPadding + cursorY,
                height: sliceHeight,
                clipTop: clipTop,
                clipBottom: clipBottom,
                insetLeft: insetLeft,
                startUtf16: startUtf16,
                endUtf16: endUtf16,
                lineCount: fitEnd - lineStart,
              ),
            );

            cursorY += sliceHeight;
            lineStart = fitEnd;

            if (lineStart < lines.length) {
              flushPage();
            } else {
              cursorY += settings.paragraphSpacing;
            }
          }
        }
      }

      if (sw.elapsedMicroseconds >= 2500 && i + 1 < chapter.blocks.length) {
        if (pages.isNotEmpty) {
          yield List<PageSlice>.unmodifiable(pages);
        }
        await Future<void>.delayed(Duration.zero);
        sw
          ..reset()
          ..start();
      }
    }

    flushPage();

    // If no TextPainterPool owns the laid-out TextPainters, dispose temporaries.
    if (painterPool == null) {
      for (final tp in prelaidPainters.values) {
        tp.dispose();
      }
    }

    yield List<PageSlice>.unmodifiable(pages);
  }

  /// Convenience helper collecting the final paginated result.
  Future<List<PageSlice>> paginateAll(ChapterDoc chapter) async {
    var latest = const <PageSlice>[];
    await for (final batch in paginateIncremental(chapter)) {
      latest = batch;
    }
    return latest;
  }

  double _visualBlockHeight(SemanticBlock block) {
    final maxW = (viewportWidth - settings.horizontalMargin * 2)
        .clamp(40.0, double.infinity);
    switch (block) {
      case HybridFigureBlock(:final aspectRatio, :final caption):
        final safeAspect = aspectRatio.clamp(0.25, 6.0);
        final imgH = maxW / safeAspect;
        final captionH = (caption != null && caption.trim().isNotEmpty)
            ? settings.fontSize * 2.2
            : 0.0;
        return (imgH + captionH).clamp(24.0, contentHeight);
      case SceneBreakBlock():
        return (settings.fontSize * 1.8).clamp(20.0, contentHeight);
      default:
        return 0.0;
    }
  }

  double _keepWithNextMinHeight(
    SemanticBlock nextBlock,
    TextPainter Function(SemanticBlock) getOrLayoutPainter,
  ) {
    if (nextBlock is HybridFigureBlock || nextBlock is SceneBreakBlock) {
      return math.min(_visualBlockHeight(nextBlock), contentHeight * 0.45);
    }
    final nextTp = getOrLayoutPainter(nextBlock);
    final nextLines = nextTp.computeLineMetrics();
    if (nextLines.isEmpty) return 0.0;
    final linesToKeep = math.min(2, nextLines.length);
    return _lineBottom(nextLines, linesToKeep - 1, nextTp.height);
  }
}

/// Binary searches [pages] in O(log n) to locate the page containing [anchor].
int findPageForAnchor(List<PageSlice> pages, ReadingAnchor anchor) {
  if (pages.isEmpty) return 0;

  var low = 0;
  var high = pages.length - 1;
  while (low <= high) {
    final mid = (low + high) >>> 1;
    final page = pages[mid];

    if (anchor.compareWithinChapter(page.firstAnchor) < 0) {
      high = mid - 1;
    } else if (mid + 1 < pages.length &&
        anchor.compareWithinChapter(pages[mid + 1].firstAnchor) >= 0) {
      low = mid + 1;
    } else {
      return mid;
    }
  }

  return low.clamp(0, pages.length - 1);
}

/// Resolves a tap at [localPosition] inside [slice] to `(blockId, utf16Offset, footnoteId)`.
PageHitTestResult? hitTestPageSlice({
  required PageSlice slice,
  required ChapterDoc chapter,
  required TextPainterPool painterPool,
  required Offset localPosition,
  required double viewportWidth,
}) {
  final blocksById = {for (final b in chapter.blocks) b.id: b};

  for (final el in slice.elements) {
    if (localPosition.dy < el.yOffset ||
        localPosition.dy > el.yOffset + el.height) {
      continue;
    }
    final rightEdge = viewportWidth - el.insetLeft;
    if (localPosition.dx < el.insetLeft || localPosition.dx > rightEdge) {
      continue;
    }

    if (el is VisualBlockSlice) {
      return PageHitTestResult(blockId: el.blockId, utf16Offset: 0);
    }

    if (el is TextBlockSlice) {
      final tp = painterPool.acquire(chapter.chapterIndex, el.blockId);
      final dx = (localPosition.dx - el.insetLeft).clamp(0.0, tp.width);
      final dy =
          (localPosition.dy - el.yOffset + el.clipTop).clamp(0.0, tp.height);
      final pos = tp.getPositionForOffset(Offset(dx, dy));
      final offset = pos.offset.clamp(el.startUtf16, el.endUtf16);

      String? footnoteId;
      final block = blocksById[el.blockId];
      final spans = switch (block) {
        ParagraphBlock(:final spans) => spans,
        BlockquoteBlock(:final spans) => spans,
        _ => const <InlineSpanDto>[],
      };
      for (final span in spans) {
        if (span.kind == SpanStyleKind.footnoteRef &&
            offset >= (span.start - 1) &&
            offset <= span.end) {
          footnoteId = span.footnoteId;
          break;
        }
      }

      return PageHitTestResult(
        blockId: el.blockId,
        utf16Offset: offset,
        footnoteId: footnoteId,
      );
    }
  }

  return null;
}

/// Lightweight 120fps preview viewport for Reflow Studio slider scrubbing.
/// Lays out only 4–6 blocks starting at [lockedAnchor.blockId], clipped cleanly
/// to the line containing [lockedAnchor.utf16Offset].
class AnchorPreviewViewport extends StatefulWidget {
  final ChapterDoc chapter;
  final ReadingAnchor lockedAnchor;
  final TypographySettings settings;
  final double width;
  final double height;
  final double topPadding;
  final int maxPreviewBlocks;

  const AnchorPreviewViewport({
    super.key,
    required this.chapter,
    required this.lockedAnchor,
    required this.settings,
    required this.width,
    required this.height,
    this.topPadding = 12.0,
    this.maxPreviewBlocks = 6,
  });

  @override
  State<AnchorPreviewViewport> createState() => _AnchorPreviewViewportState();
}

class _AnchorPreviewViewportState extends State<AnchorPreviewViewport> {
  final List<(_PreviewItem, TextPainter)> _items = [];

  @override
  void initState() {
    super.initState();
    _rebuildPreview();
  }

  @override
  void didUpdateWidget(covariant AnchorPreviewViewport oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.chapter.chapterIndex != widget.chapter.chapterIndex ||
        oldWidget.lockedAnchor != widget.lockedAnchor ||
        oldWidget.width != widget.width ||
        oldWidget.height != widget.height ||
        oldWidget.settings != widget.settings) {
      _rebuildPreview();
    }
  }

  @override
  void dispose() {
    _disposeItems();
    super.dispose();
  }

  void _disposeItems() {
    for (final (_, tp) in _items) {
      tp.dispose();
    }
    _items.clear();
  }

  void _rebuildPreview() {
    _disposeItems();
    final blocks = widget.chapter.blocks;
    if (blocks.isEmpty) return;

    var startIdx = blocks.indexWhere((b) => b.id >= widget.lockedAnchor.blockId);
    if (startIdx < 0) startIdx = 0;

    final endIdx = math.min(blocks.length, startIdx + widget.maxPreviewBlocks);
    var cursorY = widget.topPadding;

    for (var i = startIdx; i < endIdx && cursorY < widget.height; i++) {
      final block = blocks[i];
      if (block is HybridFigureBlock || block is SceneBreakBlock) {
        cursorY += 28.0;
        continue;
      }

      final tp = _layoutBlockTextPainter(
        block: block,
        settings: widget.settings,
        viewportWidth: widget.width,
      );
      final insetLeft = _insetLeftForBlock(block, widget.settings);
      var clipTop = 0.0;

      if (i == startIdx && widget.lockedAnchor.utf16Offset > 0) {
        final lines = tp.computeLineMetrics();
        if (lines.isNotEmpty) {
          final caretOffset = tp.getOffsetForCaret(
            TextPosition(
              offset: widget.lockedAnchor.utf16Offset.clamp(
                0,
                _blockTextLength(block),
              ),
            ),
            Rect.zero,
          );
          final targetLine = lines.indexWhere(
            (l) => caretOffset.dy <= l.baseline + l.descent + 1.0,
          );
          if (targetLine > 0) {
            clipTop = _lineTop(lines, targetLine);
          }
        }
      }

      final visibleHeight = (tp.height - clipTop).clamp(0.0, widget.height - cursorY);
      _items.add((
        _PreviewItem(
          yOffset: cursorY,
          height: visibleHeight,
          clipTop: clipTop,
          insetLeft: insetLeft,
        ),
        tp,
      ));
      cursorY += visibleHeight + widget.settings.paragraphSpacing;
    }
  }

  @override
  Widget build(BuildContext context) {
    return Container(
      width: widget.width,
      height: widget.height,
      color: widget.settings.palette.background,
      child: CustomPaint(
        size: Size(widget.width, widget.height),
        painter: _AnchorPreviewPainter(items: _items),
      ),
    );
  }
}

class _PreviewItem {
  final double yOffset;
  final double height;
  final double clipTop;
  final double insetLeft;

  const _PreviewItem({
    required this.yOffset,
    required this.height,
    required this.clipTop,
    required this.insetLeft,
  });
}

class _AnchorPreviewPainter extends CustomPainter {
  final List<(_PreviewItem, TextPainter)> items;

  const _AnchorPreviewPainter({required this.items});

  @override
  void paint(Canvas canvas, Size size) {
    for (final (item, tp) in items) {
      canvas.save();
      canvas.clipRect(
        Rect.fromLTWH(
          item.insetLeft,
          item.yOffset,
          size.width - (item.insetLeft * 2),
          item.height,
        ),
      );
      canvas.translate(item.insetLeft, item.yOffset - item.clipTop);
      tp.paint(canvas, Offset.zero);
      canvas.restore();
    }
  }

  @override
  bool shouldRepaint(covariant _AnchorPreviewPainter oldDelegate) => true;
}

TextPainter _layoutBlockTextPainter({
  required SemanticBlock block,
  required TypographySettings settings,
  required double viewportWidth,
}) {
  final insetLeft = _insetLeftForBlock(block, settings);
  final maxWidth =
      (viewportWidth - (insetLeft * 2)).clamp(40.0, double.infinity);
  final align = switch (block) {
    ParagraphBlock() => settings.textAlign,
    BlockquoteBlock() => settings.textAlign,
    _ => TextAlign.left,
  };
  final tp = TextPainter(
    text: buildBlockTextSpan(block, settings),
    textAlign: align,
    textDirection: TextDirection.ltr,
  );
  tp.layout(maxWidth: maxWidth);
  return tp;
}

double _insetLeftForBlock(SemanticBlock block, TypographySettings settings) {
  return switch (block) {
    BlockquoteBlock() || CodeBlock() => settings.horizontalMargin + 14.0,
    _ => settings.horizontalMargin,
  };
}

int _blockTextLength(SemanticBlock block) => switch (block) {
      HeadingBlock(:final text) => text.length,
      ParagraphBlock(:final text) => text.length,
      BlockquoteBlock(:final text) => text.length,
      CodeBlock(:final text) => text.length,
      HybridFigureBlock(:final caption) => caption?.length ?? 0,
      SceneBreakBlock(:final glyph) => glyph?.length ?? 0,
    };

double _lineTop(List<LineMetrics> lines, int lineIndex) {
  if (lineIndex <= 0) return 0.0;
  final m = lines[lineIndex];
  return math.max(0.0, m.baseline - m.ascent);
}

double _lineBottom(
  List<LineMetrics> lines,
  int inclusiveEndIndex,
  double totalHeight,
) {
  if (inclusiveEndIndex + 1 >= lines.length) {
    return totalHeight;
  }
  final next = lines[inclusiveEndIndex + 1];
  return math.min(totalHeight, math.max(0.0, next.baseline - next.ascent));
}

int _lineStartUtf16(
  TextPainter tp,
  List<LineMetrics> lines,
  int lineIndex,
  int textLen,
) {
  if (lineIndex <= 0 || textLen == 0) return 0;
  final m = lines[lineIndex];
  final midY = m.baseline - (m.ascent * 0.35);
  return tp.getPositionForOffset(Offset(0.0, midY)).offset.clamp(0, textLen);
}

int _lineEndUtf16(
  TextPainter tp,
  List<LineMetrics> lines,
  int exclusiveEndIndex,
  int textLen,
  int minStart,
) {
  if (exclusiveEndIndex >= lines.length) return textLen;
  return _lineStartUtf16(tp, lines, exclusiveEndIndex, textLen)
      .clamp(minStart, textLen);
}

PageSlice _buildPageSlice({
  required int pageIndex,
  required int chapterIndex,
  required List<PageElement> elements,
}) {
  final first = elements.first;
  final last = elements.last;

  final firstOffset = first is TextBlockSlice ? first.startUtf16 : 0;
  final lastOffset = last is TextBlockSlice ? last.endUtf16 : 0;

  return PageSlice(
    pageIndex: pageIndex,
    chapterIndex: chapterIndex,
    elements: elements,
    firstAnchor: ReadingAnchor(
      chapterIndex: chapterIndex,
      blockId: first.blockId,
      utf16Offset: firstOffset,
    ),
    lastAnchor: ReadingAnchor(
      chapterIndex: chapterIndex,
      blockId: last.blockId,
      utf16Offset: lastOffset,
    ),
  );
}
