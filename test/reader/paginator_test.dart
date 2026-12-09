import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/pagination/paginator.dart';
import 'package:vellum/src/features/reader/physics/vellum_page_physics.dart';
import 'package:vellum/src/features/reader/widgets/vellum_page_painter.dart';

String _repeatWords(String word, int count) =>
    List<String>.filled(count, word).join(' ');

double _measureBlockHeight(
  SemanticBlock block,
  TypographySettings settings,
  double viewportWidth,
) {
  final inset = settings.horizontalMargin;
  final tp = TextPainter(
    text: buildBlockTextSpan(block, settings),
    textAlign: settings.textAlign,
    textDirection: TextDirection.ltr,
  )..layout(maxWidth: viewportWidth - inset * 2);
  final h = tp.height;
  tp.dispose();
  return h;
}

double _measureFirstLineHeight(
  SemanticBlock block,
  TypographySettings settings,
  double viewportWidth,
) {
  final inset = settings.horizontalMargin;
  final tp = TextPainter(
    text: buildBlockTextSpan(block, settings),
    textAlign: settings.textAlign,
    textDirection: TextDirection.ltr,
  )..layout(maxWidth: viewportWidth - inset * 2);
  final lines = tp.computeLineMetrics();
  final h = lines.isEmpty ? 0.0 : lines.first.height;
  tp.dispose();
  return h;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('ChapterPaginator typography guards', () {
    test('orphan guard avoids stranding 1 line at bottom of a page', () async {
      const settings = TypographySettings(
        fontSize: 16.0,
        lineHeight: 1.5,
        paragraphSpacing: 10.0,
        horizontalMargin: 20.0,
      );
      const viewportWidth = 340.0;

      final spacerBlock = ParagraphBlock(
        id: 1,
        text: _repeatWords('alpha', 36),
      );
      final targetBlock = ParagraphBlock(
        id: 2,
        text: _repeatWords('beta', 40),
      );

      final spacerH = _measureBlockHeight(spacerBlock, settings, viewportWidth);
      final lineH = _measureFirstLineHeight(targetBlock, settings, viewportWidth);
      // Viewport allows spacerBlock + 1.3 lines of targetBlock (< 2 lines).
      final viewportHeight = spacerH + settings.paragraphSpacing + (lineH * 1.3);

      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Orphan Guard Test',
        wordCount: 76,
        blocks: [spacerBlock, targetBlock],
      );

      final paginator = ChapterPaginator(
        settings: settings,
        viewportWidth: viewportWidth,
        viewportHeight: viewportHeight,
      );
      final pages = await paginator.paginateAll(chapter);

      expect(pages.length, greaterThanOrEqualTo(2));
      // Target block must NOT place 1 orphan line on page 0.
      final targetOnPage0 = pages[0]
          .elements
          .whereType<TextBlockSlice>()
          .where((e) => e.blockId == 2);
      expect(targetOnPage0, isEmpty);

      final targetOnPage1 = pages[1]
          .elements
          .whereType<TextBlockSlice>()
          .firstWhere((e) => e.blockId == 2);
      expect(targetOnPage1.lineCount, greaterThanOrEqualTo(2));
    });

    test('widow guard pulls 1 line down rather than stranding 1 line at top', () async {
      const settings = TypographySettings(
        fontSize: 16.0,
        lineHeight: 1.5,
        paragraphSpacing: 10.0,
        horizontalMargin: 20.0,
      );
      const viewportWidth = 320.0;

      // Craft a 5-line paragraph and tune viewportHeight so 4.2 lines fit.
      final targetBlock = ParagraphBlock(
        id: 1,
        text: _repeatWords('gamma', 45),
      );
      final inset = settings.horizontalMargin;
      final tp = TextPainter(
        text: buildBlockTextSpan(targetBlock, settings),
        textAlign: settings.textAlign,
        textDirection: TextDirection.ltr,
      )..layout(maxWidth: viewportWidth - inset * 2);
      final lines = tp.computeLineMetrics();
      tp.dispose();

      // Ensure at least 4 lines exist so n - 1 split would otherwise strand 1 widow.
      expect(lines.length, greaterThanOrEqualTo(4));
      final fitButLast = lines[lines.length - 2].baseline +
          lines[lines.length - 2].descent +
          2.0;

      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Widow Guard Test',
        wordCount: 45,
        blocks: [targetBlock],
      );

      final paginator = ChapterPaginator(
        settings: settings,
        viewportWidth: viewportWidth,
        viewportHeight: fitButLast,
      );
      final pages = await paginator.paginateAll(chapter);

      expect(pages.length, 2);
      final slice0 = pages[0].elements.single as TextBlockSlice;
      final slice1 = pages[1].elements.single as TextBlockSlice;
      expect(slice0.lineCount, lines.length - 2);
      expect(slice1.lineCount, greaterThanOrEqualTo(2));
      expect(slice0.endUtf16, slice1.startUtf16);
    });

    test('heading keep-with-next moves heading with >= 2 lines of next block', () async {
      const settings = TypographySettings(
        fontSize: 16.0,
        lineHeight: 1.4,
        paragraphSpacing: 10.0,
        horizontalMargin: 20.0,
      );
      const viewportWidth = 340.0;

      final intro = ParagraphBlock(id: 1, text: _repeatWords('intro', 28));
      const heading = HeadingBlock(id: 2, level: 2, text: 'Section Title');
      final body = ParagraphBlock(id: 3, text: _repeatWords('body', 40));

      final introH = _measureBlockHeight(intro, settings, viewportWidth);
      final headingH = _measureBlockHeight(heading, settings, viewportWidth);
      final bodyLineH = _measureFirstLineHeight(body, settings, viewportWidth);

      // Enough room for intro + heading + 0.8 line of body (< 2 lines).
      final viewportHeight =
          introH + settings.paragraphSpacing + headingH + settings.paragraphSpacing + (bodyLineH * 0.8);

      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Keep With Next',
        wordCount: 70,
        blocks: [intro, heading, body],
      );

      final paginator = ChapterPaginator(
        settings: settings,
        viewportWidth: viewportWidth,
        viewportHeight: viewportHeight,
      );
      final pages = await paginator.paginateAll(chapter);

      expect(pages.length, greaterThanOrEqualTo(2));
      expect(pages[0].elements.map((e) => e.blockId), [1]);
      final page1Ids = pages[1].elements.map((e) => e.blockId).toList();
      expect(page1Ids, containsAllInOrder([2, 3]));
      final bodyOnPage1 = pages[1]
          .elements
          .whereType<TextBlockSlice>()
          .firstWhere((e) => e.blockId == 3);
      expect(bodyOnPage1.lineCount, greaterThanOrEqualTo(2));
    });

    test('hybrid figure never splits across pages', () async {
      const settings = TypographySettings(
        fontSize: 16.0,
        lineHeight: 1.4,
        paragraphSpacing: 10.0,
        horizontalMargin: 20.0,
      );
      const viewportWidth = 340.0;

      final p1 = ParagraphBlock(id: 1, text: _repeatWords('text', 30));
      const fig = HybridFigureBlock(
        id: 2,
        kind: HybridKindDto.figure,
        sourcePage: 0,
        cropRect: NormRectDto(x0: 0.1, y0: 0.2, x1: 0.9, y1: 0.5),
        aspectRatio: 1.5,
      );
      final p1H = _measureBlockHeight(p1, settings, viewportWidth);
      final figH = (viewportWidth - 40.0) / 1.5;

      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Atomic Figure',
        wordCount: 30,
        blocks: [p1, fig],
      );

      final paginator = ChapterPaginator(
        settings: settings,
        viewportWidth: viewportWidth,
        viewportHeight: p1H + settings.paragraphSpacing + (figH * 0.5),
      );
      final pages = await paginator.paginateAll(chapter);

      expect(pages.length, 2);
      expect(pages[0].elements.single.blockId, 1);
      expect(pages[1].elements.single, isA<VisualBlockSlice>());
      expect(pages[1].elements.single.blockId, 2);
    });
  });

  group('findPageForAnchor across font resize 14pt -> 28pt', () {
    test('binary search preserves anchor page mapping across repagination', () async {
      final blocks = List<SemanticBlock>.generate(
        18,
        (idx) => ParagraphBlock(
          id: idx + 1,
          text: _repeatWords('anchorword${idx + 1}', 26),
        ),
      );
      final chapter = ChapterDoc(
        chapterIndex: 2,
        title: 'Anchor Stability',
        wordCount: 18 * 26,
        blocks: blocks,
      );

      const settings14 = TypographySettings(
        fontSize: 14.0,
        lineHeight: 1.45,
        paragraphSpacing: 10.0,
        horizontalMargin: 22.0,
      );
      final pages14 = await const ChapterPaginator(
        settings: settings14,
        viewportWidth: 380.0,
        viewportHeight: 620.0,
      ).paginateAll(chapter);

      expect(pages14.length, greaterThanOrEqualTo(3));

      final midSlice = pages14[pages14.length ~/ 2];
      final targetEl = midSlice.elements.whereType<TextBlockSlice>().first;
      final lockedAnchor = ReadingAnchor(
        chapterIndex: 2,
        blockId: targetEl.blockId,
        utf16Offset: (targetEl.startUtf16 + targetEl.endUtf16) ~/ 2,
      );

      final settings28 = settings14.copyWith(fontSize: 28.0);
      final pages28 = await ChapterPaginator(
        settings: settings28,
        viewportWidth: 380.0,
        viewportHeight: 620.0,
      ).paginateAll(chapter);

      expect(pages28.length, greaterThan(pages14.length));

      final targetPageIdx = findPageForAnchor(pages28, lockedAnchor);
      final resolvedPage = pages28[targetPageIdx];

      expect(
        resolvedPage.firstAnchor.compareWithinChapter(lockedAnchor),
        lessThanOrEqualTo(0),
      );
      if (targetPageIdx + 1 < pages28.length) {
        expect(
          lockedAnchor.compareWithinChapter(pages28[targetPageIdx + 1].firstAnchor),
          lessThan(0),
        );
      }

      final matchingSlice = resolvedPage.elements
          .whereType<TextBlockSlice>()
          .firstWhere((e) => e.blockId == lockedAnchor.blockId);
      expect(lockedAnchor.utf16Offset, greaterThanOrEqualTo(matchingSlice.startUtf16));
      expect(lockedAnchor.utf16Offset, lessThanOrEqualTo(matchingSlice.endUtf16));
    });
  });

  group('TextPainterPool & hitTestPageSlice & AnchorPreviewViewport', () {
    test('evicts pages beyond maxPages=5 and calls dispose() immediately', () {
      final pool = TextPainterPool(maxPages: 5);

      TextPainter buildTp(String text) {
        final tp = TextPainter(
          text: TextSpan(text: text, style: const TextStyle(fontSize: 16)),
          textDirection: TextDirection.ltr,
        )..layout(maxWidth: 300);
        return tp;
      }

      // Page 0 and Page 1 both reference block 99; pages 0..4 stay within cap 5.
      final sharedTp = buildTp('shared paragraph');
      pool.putPagePainter(chapterIndex: 0, pageIndex: 0, blockId: 1, painter: buildTp('b1'));
      pool.putPagePainter(chapterIndex: 0, pageIndex: 0, blockId: 99, painter: sharedTp);
      pool.putPagePainter(chapterIndex: 0, pageIndex: 1, blockId: 99, painter: sharedTp);
      pool.putPagePainter(chapterIndex: 0, pageIndex: 2, blockId: 2, painter: buildTp('b2'));
      pool.putPagePainter(chapterIndex: 0, pageIndex: 3, blockId: 3, painter: buildTp('b3'));
      pool.putPagePainter(chapterIndex: 0, pageIndex: 4, blockId: 4, painter: buildTp('b4'));

      expect(pool.activePageCount, 5);
      expect(pool.disposedCount, 0);

      // Adding page 5 evicts page 0: block 1 is disposed, shared block 99 remains alive via page 1!
      pool.putPagePainter(chapterIndex: 0, pageIndex: 5, blockId: 5, painter: buildTp('b5'));
      expect(pool.activePageCount, 5);
      expect(pool.disposedCount, 1);

      // Adding page 6 evicts page 1: now shared block 99 has no remaining page references and is disposed!
      pool.putPagePainter(chapterIndex: 0, pageIndex: 6, blockId: 6, painter: buildTp('b6'));
      expect(pool.activePageCount, 5);
      expect(pool.disposedCount, 2);

      pool.clear();
      expect(pool.cachedPainterCount, 0);
    });

    test('hitTestPageSlice resolves tapped blockId, utf16Offset, and footnoteId', () async {
      final pool = TextPainterPool(maxPages: 5);
      const settings = TypographySettings(fontSize: 18.0, horizontalMargin: 20.0);
      const paragraph = ParagraphBlock(
        id: 10,
        text: 'Quantum gravity remains open[1] in modern physics.',
        spans: [
          InlineSpanDto(
            start: 28,
            end: 31,
            kind: SpanStyleKind.footnoteRef,
            footnoteId: 'fn-1',
          ),
        ],
      );
      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Footnotes',
        wordCount: 7,
        blocks: const [paragraph],
      );

      final pages = await ChapterPaginator(
        settings: settings,
        viewportWidth: 380.0,
        viewportHeight: 600.0,
        painterPool: pool,
      ).paginateAll(chapter);

      final slice = pages.first;
      final el = slice.elements.whereType<TextBlockSlice>().single;
      final tp = pool.acquire(0, 10);
      final caret = tp.getOffsetForCaret(const TextPosition(offset: 29), Rect.zero);

      final hit = hitTestPageSlice(
        slice: slice,
        chapter: chapter,
        painterPool: pool,
        viewportWidth: 380.0,
        localPosition: Offset(el.insetLeft + caret.dx + 2.0, el.yOffset + caret.dy + 4.0),
      );

      expect(hit, isNotNull);
      expect(hit!.blockId, 10);
      expect(hit.footnoteId, 'fn-1');
      expect(hit.utf16Offset, inInclusiveRange(27, 31));

      pool.clear();
    });

    testWidgets('AnchorPreviewViewport and VellumPagePainter render without error', (
      WidgetTester tester,
    ) async {
      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Preview',
        wordCount: 20,
        blocks: List.generate(
          6,
          (i) => ParagraphBlock(
            id: i + 1,
            text: _repeatWords('preview', 15),
          ),
        ),
      );
      const settings = TypographySettings();

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: AnchorPreviewViewport(
              chapter: chapter,
              lockedAnchor: const ReadingAnchor(
                chapterIndex: 0,
                blockId: 2,
                utf16Offset: 10,
              ),
              settings: settings,
              width: 320,
              height: 400,
            ),
          ),
        ),
      );
      expect(find.byType(AnchorPreviewViewport), findsOneWidget);

      const physics = VellumPagePhysics();
      expect(physics.minFlingVelocity, 180.0);
      expect(physics.allowImplicitScrolling, isFalse);

      // Smoke-check VellumPagePainter construction
      final pool = TextPainterPool();
      final pages = await ChapterPaginator(
        settings: settings,
        viewportWidth: 320,
        viewportHeight: 400,
        painterPool: pool,
      ).paginateAll(chapter);
      final painter = VellumPagePainter(
        slice: pages.first,
        chapter: chapter,
        painterPool: pool,
        highlights: const [
          HighlightRange(
            annotationId: 'a1',
            blockId: 1,
            startUtf16: 0,
            endUtf16: 7,
            color: Colors.amber,
          ),
        ],
        highlightColor: Colors.amber,
      );
      expect(painter.shouldRepaint(painter), isFalse);
      pool.clear();
    });
  });
}
