import 'dart:typed_data';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/pagination/paginator.dart';
import 'package:vellum/src/features/reader/selection/selection_resolver.dart';
import 'package:vellum/src/features/reader/selection/selection_toolbar.dart';
import 'package:vellum/src/features/reader/selection/text_selection_overlay.dart';
import 'package:vellum/src/features/reader/services/pdf_render_service.dart';
import 'package:vellum/src/features/reader/widgets/offline_dictionary_sheet.dart';
import 'package:vellum/src/features/reader/widgets/xray_source_peek_overlay.dart';
import 'package:vellum/src/rust/api/dictionary.dart' as rust_dict;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('SelectionResolver & ActiveTextSelection', () {
    test('normalizes reversed multi-block selection and merges source anchors', () async {
      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Chapter 1',
        wordCount: 16,
        blocks: const [
          ParagraphBlock(
            id: 1,
            text: 'First block about quantum entanglement.',
            sourceMap: [
              SourceAnchorDto(
                page: 4,
                rect: NormRectDto(x0: 0.1, y0: 0.2, x1: 0.8, y1: 0.3),
              ),
            ],
          ),
          ParagraphBlock(
            id: 2,
            text: 'Second block continues the discussion.',
            sourceMap: [
              SourceAnchorDto(
                page: 4,
                rect: NormRectDto(x0: 0.1, y0: 0.32, x1: 0.9, y1: 0.42),
              ),
              SourceAnchorDto(
                page: 5,
                rect: NormRectDto(x0: 0.1, y0: 0.1, x1: 0.7, y1: 0.2),
              ),
            ],
          ),
        ],
      );

      final pool = TextPainterPool();
      const settings = TypographySettings(fontSize: 16.0, horizontalMargin: 20.0);
      final pages = await ChapterPaginator(
        settings: settings,
        viewportWidth: 360.0,
        viewportHeight: 600.0,
        painterPool: pool,
      ).paginateAll(chapter);

      const reversed = ActiveTextSelection(
        start: SelectionPoint(blockId: 2, utf16Offset: 12),
        end: SelectionPoint(blockId: 1, utf16Offset: 18),
      );
      final norm = reversed.normalized;
      expect(norm.start.blockId, 1);
      expect(norm.end.blockId, 2);

      final geom = SelectionResolver.computeGeometry(
        selection: norm,
        slice: pages.first,
        chapter: chapter,
        painterPool: pool,
        viewportWidth: 360.0,
      );
      expect(geom.isEmpty, isFalse);
      expect(geom.highlightBoxes.length, greaterThanOrEqualTo(2));

      final payload = SelectionResolver.extractPayload(
        selection: norm,
        chapter: chapter,
      );
      expect(payload.quotedText, 'quantum entanglement.\n\nSecond block');
      expect(payload.sourceAnchors.length, 2);
      expect(payload.sourceAnchors.first.page, 4);
      expect(payload.sourceAnchors.first.rect.y1, closeTo(0.42, 1e-6));
      expect(payload.sourceAnchors.first.rect.x1, closeTo(0.9, 1e-6));

      expect(SelectionResolver.extractSingleWord(' "quantum," '), 'quantum');
      expect(
        SelectionResolver.extractSingleWord(' “scien\u00ADti\uFB01c.” '),
        'scientific',
      );
      expect(SelectionResolver.extractSingleWord('two words'), isNull);

      pool.clear();
    });

    test('selectWordAtOffset aligns cleanly across clipTop and inline footnote spans', () async {
      const sentence =
          'Rosenblatt made a claim.2 That claim turned into an enduring theorem about perceptrons and learning.';
      const targetWord = 'theorem';
      final targetStart = sentence.indexOf(targetWord);

      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Perceptron',
        wordCount: 16,
        blocks: const [
          ParagraphBlock(
            id: 1,
            text:
                'Filler opening paragraph pushing the second block onto page two cleanly across layout bounds. '
                'Extra sentences ensure pagination splits comfortably across slices. '
                'Adding even more prose here to guarantee page boundary splitting in a 220px viewport.',
          ),
          ParagraphBlock(
            id: 2,
            text: sentence,
            spans: [
              InlineSpanDto(
                start: 24,
                end: 25,
                kind: SpanStyleKind.footnoteRef,
                footnoteId: 'fn_1',
              ),
              InlineSpanDto(
                start: 56,
                end: 63,
                kind: SpanStyleKind.italic,
              ),
            ],
          ),
        ],
      );

      final pool = TextPainterPool();
      const settings = TypographySettings(
        fontSize: 18.0,
        horizontalMargin: 20.0,
        textAlign: TextAlign.justify,
      );
      final pages = await ChapterPaginator(
        settings: settings,
        viewportWidth: 360.0,
        viewportHeight: 220.0,
        verticalPadding: 16.0,
        painterPool: pool,
      ).paginateAll(chapter);

      PageSlice? targetSlice;
      TextBlockSlice? targetEl;
      for (final p in pages) {
        for (final el in p.elements.whereType<TextBlockSlice>()) {
          if (el.blockId == 2 &&
              targetStart >= el.startUtf16 &&
              targetStart < el.endUtf16) {
            targetSlice = p;
            targetEl = el;
            break;
          }
        }
        if (targetSlice != null) break;
      }

      expect(targetSlice, isNotNull);
      final tp = pool.acquire(0, 2);
      final caret = tp.getOffsetForCaret(
        TextPosition(offset: targetStart + 2),
        Rect.zero,
      );
      final localPos = Offset(
        targetEl!.insetLeft + caret.dx + 2,
        targetEl.yOffset - targetEl.clipTop + caret.dy + 4,
      );
      final sel = SelectionResolver.selectWordAtOffset(
        slice: targetSlice!,
        chapter: chapter,
        painterPool: pool,
        localPosition: localPos,
        viewportWidth: 360.0,
      );
      expect(sel, isNotNull);
      final payload =
          SelectionResolver.extractPayload(selection: sel!, chapter: chapter);
      expect(payload.quotedText.trim(), targetWord);
      pool.clear();
    });

    test('selectWordAtOffset selects tapped word boundary cleanly', () async {
      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Words',
        wordCount: 5,
        blocks: const [
          ParagraphBlock(id: 1, text: 'Spacetime curves near mass.'),
        ],
      );
      final pool = TextPainterPool();
      const settings = TypographySettings(fontSize: 18.0, horizontalMargin: 20.0);
      final pages = await ChapterPaginator(
        settings: settings,
        viewportWidth: 380.0,
        viewportHeight: 600.0,
        painterPool: pool,
      ).paginateAll(chapter);

      final el = pages.first.elements.whereType<TextBlockSlice>().single;
      final tp = pool.acquire(0, 1);
      final caret = tp.getOffsetForCaret(const TextPosition(offset: 12), Rect.zero);

      final sel = SelectionResolver.selectWordAtOffset(
        slice: pages.first,
        chapter: chapter,
        painterPool: pool,
        viewportWidth: 380.0,
        localPosition: Offset(el.insetLeft + caret.dx + 2, el.yOffset + caret.dy + 4),
      );
      expect(sel, isNotNull);
      final payload = SelectionResolver.extractPayload(selection: sel!, chapter: chapter);
      expect(payload.quotedText.trim(), 'curves');
      pool.clear();
    });
  });

  group('TextSelectionOverlay & SelectionFloatingToolbar widgets', () {
    testWidgets('hides toolbar while dragging 44x44px handle and fires swatch/delete callbacks', (
      WidgetTester tester,
    ) async {
      final chapter = ChapterDoc(
        chapterIndex: 0,
        title: 'Overlay',
        wordCount: 8,
        blocks: const [
          ParagraphBlock(id: 1, text: 'Relativity unified space and time cleanly.'),
        ],
      );
      final pool = TextPainterPool();
      const settings = TypographySettings(fontSize: 18.0, horizontalMargin: 20.0);
      final pages = await ChapterPaginator(
        settings: settings,
        viewportWidth: 380.0,
        viewportHeight: 600.0,
        verticalPadding: 140.0,
        painterPool: pool,
      ).paginateAll(chapter);

      HighlightColorToken? selectedColor;
      var deleted = false;
      var selection = const ActiveTextSelection(
        start: SelectionPoint(blockId: 1, utf16Offset: 0),
        end: SelectionPoint(blockId: 1, utf16Offset: 10),
        existingAnnotationId: 'hl-1',
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 380,
              height: 600,
              child: VellumTextSelectionOverlay(
                selection: selection,
                slice: pages.first,
                chapter: chapter,
                painterPool: pool,
                palette: VellumThemePalette.sepia,
                viewportWidth: 380,
                viewportHeight: 600,
                onSelectionChanged: (next) => selection = next,
                onSelectHighlightColor: (c) => selectedColor = c,
                onDeleteHighlight: () => deleted = true,
                onOpenNote: () {},
                onDefineWord: (_) {},
                onCopy: () {},
                onSourcePeek: () {},
                onDismiss: () {},
              ),
            ),
          ),
        ),
      );

      // Single-word selection shows Define; existing highlight shows Delete button.
      expect(find.byKey(const ValueKey('toolbar_define')), findsOneWidget);
      expect(find.byKey(const ValueKey('hl_delete_btn')), findsOneWidget);

      // End handle is 44x44px and hides toolbar during drag.
      final endHandle = find.byKey(const ValueKey('selection_handle_end'));
      expect(tester.getSize(endHandle), const Size(44, 44));

      final gesture = await tester.startGesture(tester.getCenter(endHandle));
      await gesture.moveBy(const Offset(40, 0));
      await tester.pump();
      expect(find.byType(SelectionFloatingToolbar), findsNothing);

      await gesture.up();
      await tester.pump();
      expect(find.byType(SelectionFloatingToolbar), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('hl_swatch_rose')));
      await tester.pump();
      expect(selectedColor, HighlightColorToken.rose);

      await tester.tap(find.byKey(const ValueKey('hl_delete_btn')));
      await tester.pump();
      expect(deleted, isTrue);

      pool.clear();
    });
  });

  group('OfflineDictionarySheet & XRaySourcePeekOverlay', () {
    testWidgets('OfflineDictionarySheet groups senses and supports synonym chain back-stack', (
      WidgetTester tester,
    ) async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: OfflineDictionarySheet(
              initialWord: 'studied',
              palette: VellumThemePalette.paper,
              lookupOverride: (word) async {
                if (word == 'studied') {
                  return const rust_dict.DictionaryEntry(
                    headword: 'study',
                    queriedWord: 'studied',
                    ipa: '/ˈstʌdi/',
                    etymology: 'From Old French estudie.',
                    senses: [
                      rust_dict.DictSense(
                        partOfSpeech: 'verb',
                        definition: 'Devote time and attention to gaining knowledge.',
                        example: 'She studied physics carefully.',
                        synonyms: ['examine'],
                      ),
                    ],
                  );
                }
                return const rust_dict.DictionaryEntry(
                  headword: 'examine',
                  queriedWord: 'examine',
                  ipa: '/ɪɡˈzæmɪn/',
                  senses: [
                    rust_dict.DictSense(
                      partOfSpeech: 'verb',
                      definition: 'Inspect closely and thoroughly.',
                      synonyms: [],
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('study'), findsOneWidget);
      expect(find.text('/ˈstʌdi/'), findsOneWidget);
      expect(find.text('From Old French estudie.'), findsOneWidget);

      // Tap synonym chip to push chain lookup & verify back button appears
      await tester.tap(find.text('examine'));
      await tester.pumpAndSettle();
      expect(find.text('Inspect closely and thoroughly.'), findsOneWidget);
      expect(find.byKey(const ValueKey('dict_back_btn')), findsOneWidget);

      // Navigate back to previous lookup
      await tester.tap(find.byKey(const ValueKey('dict_back_btn')));
      await tester.pumpAndSettle();
      expect(find.text('study'), findsOneWidget);
    });

    testWidgets('XRaySourcePeekOverlay decodes RGBA pixels, steps pages, and toggles invert', (
      WidgetTester tester,
    ) async {
      final loadedPages = <int>[];
      var closed = false;

      await tester.pumpWidget(
        MaterialApp(
          home: XRaySourcePeekOverlay(
            pdfPath: '/tmp/source.pdf',
            initialPageIndex: 0,
            totalPages: 3,
            highlightAnchors: const [
              SourceAnchorDto(
                page: 0,
                rect: NormRectDto(x0: 0.1, y0: 0.2, x1: 0.8, y1: 0.4),
              ),
            ],
            initialDarkInvert: false,
            palette: VellumThemePalette.sepia,
            onClose: () => closed = true,
            frameLoaderOverride: (pageIndex, _) async {
              loadedPages.add(pageIndex);
              return PdfRawFrame(
                width: 4,
                height: 4,
                rgbaBytes: Uint8List.fromList(
                  List<int>.filled(4 * 4 * 4, 240),
                ),
              );
            },
          ),
        ),
      );
      await tester.pump();
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 60)));
      await tester.pump();

      expect(loadedPages, [0]);
      expect(find.text('1 / 3'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('xray_next_page')));
      await tester.pump();
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 60)));
      await tester.pump();
      expect(loadedPages, [0, 1]);
      expect(find.text('2 / 3'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('xray_invert_btn')));
      await tester.pump();

      await tester.tap(find.byKey(const ValueKey('xray_close_btn')));
      await tester.pump();
      expect(closed, isTrue);
    });
  });
}
