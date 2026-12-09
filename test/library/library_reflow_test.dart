import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/library/library_screen.dart';
import 'package:vellum/src/features/library/state/library_controller.dart';
import 'package:vellum/src/features/library/widgets/global_search_sheet.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/services/pdf_render_service.dart';
import 'package:vellum/src/features/reflow_studio/models/reflow_config_dto.dart';
import 'package:vellum/src/features/reflow_studio/widgets/pdf_margin_crop_canvas.dart';
import 'package:vellum/src/rust/storage/catalog.dart';
import 'package:vellum/src/rust/storage/db.dart';

class _StubLibraryController extends LibraryController {
  @override
  Future<void> reorderShelves(int oldIndex, int newIndex) async {
    final current = state.valueOrNull;
    if (current == null) return;
    final list = List<ShelfSummary>.from(current.effectiveShelves);
    final targetIndex = newIndex.clamp(0, list.length - 1);
    final moved = list.removeAt(oldIndex);
    list.insert(targetIndex, moved);
    state = AsyncData(current.copyWith(shelves: list));
  }

  @override
  Future<LibraryState> build() async => LibraryState(
        books: [
          BookCatalogItem(
            bookId: 'b1',
            contentSha256: 'abc',
            title: 'Quantum Field Theory',
            author: 'A. Zee',
            language: 'en',
            totalSourcePages: 240,
            totalChapters: 12,
            totalWords: 80000,
            coverRelPath: null,
            sourcePdfArchived: true,
            reflowRevision: 1,
            importedAtMs: PlatformInt64Util.from(1000),
            lastOpenedAtMs: PlatformInt64Util.from(2000),
            currentChapterIndex: 1,
            currentBlockId: 4,
            currentUtf16Offset: 0,
            progressRatio: 0.42,
            furthestRatio: 0.42,
            tags: const ['Physics', 'Reference'],
          ),
          BookCatalogItem(
            bookId: 'b2',
            contentSha256: 'def',
            title: 'Engineering Compilers',
            author: 'Keith Cooper',
            language: 'en',
            totalSourcePages: 320,
            totalChapters: 14,
            totalWords: 95000,
            coverRelPath: null,
            sourcePdfArchived: false,
            reflowRevision: 1,
            importedAtMs: PlatformInt64Util.from(900),
            lastOpenedAtMs: null,
            currentChapterIndex: null,
            currentBlockId: null,
            currentUtf16Offset: null,
            progressRatio: 0.0,
            furthestRatio: 0.0,
            tags: const ['CS'],
          ),
        ],
        shelves: const [
          ShelfSummary(tagId: 't1', name: 'Physics', colorHex: null, bookCount: 1),
          ShelfSummary(tagId: 't2', name: 'CS', colorHex: null, bookCount: 1),
        ],
        annotations: [
          LibraryAnnotationItem(
            annotationId: 'ann-1',
            bookId: 'b1',
            bookTitle: 'Quantum Field Theory',
            bookAuthor: 'A. Zee',
            kind: AnnotationKind.highlight,
            chapterIndex: 0,
            startBlockId: 2,
            startUtf16: 0,
            endBlockId: 2,
            endUtf16: 24,
            quotedText: 'Fields are operator-valued distributions.',
            noteMarkdown: 'Key concept for Chapter 1',
            colorToken: 'amber',
            sourceAnchorsJson: '[]',
            createdAtMs: PlatformInt64Util.from(1700000000000),
            updatedAtHlc: '001-0-dev',
          ),
        ],
        activeImports: const [
          ActiveImportJob(
            jobId: 'j1',
            sourcePath: '/tmp/incoming.pdf',
            fileName: 'incoming.pdf',
            stage: 'extracting',
            currentPage: 5,
            totalPages: 20,
          ),
        ],
        sortMode: LibrarySortMode.recent,
        booksRootDir: '/tmp/books',
      );
}

void main() {
  test('ReflowConfigDto round-trips wire JSON and presets', () {
    const initial = ReflowConfigDto();
    final academic = initial.applyProfilePreset(ReflowLayoutProfile.academic);
    expect(academic.profile.wireValue, 'academic_multi_column');
    expect(academic.detectFootnotes, isTrue);

    final decodedJson =
        jsonDecode(academic.toRustJsonString()) as Map<String, dynamic>;
    final parsed = ReflowConfigDto.fromJson(decodedJson);
    expect(parsed, academic);
    expect(ReflowCropRect.trim8Percent.x0, 0.08);
    expect(ReflowCropRect.trim8Percent.x1, 0.92);
  });

  testWidgets('GlobalSearchSheet debounces query, parses FTS5 sentinels, and jumps to anchor', (
    WidgetTester tester,
  ) async {
    String? jumpedBookId;
    ReadingAnchor? jumpedAnchor;

    final span = buildHighlightedSnippetSpan(
      'Gravity \x01curves\x02 spacetime',
      VellumThemePalette.sepia,
    );
    expect(span.children!.length, 3);

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: GlobalSearchSheet(
            palette: VellumThemePalette.sepia,
            onSelectHit: (bookId, anchor) {
              jumpedBookId = bookId;
              jumpedAnchor = anchor;
            },
            searchOverride: ({
              String? bookId,
              required String rawQuery,
              required int limit,
            }) async =>
                const [
              FtsSearchHit(
                bookId: 'book-42',
                chapterIndex: 3,
                blockId: 17,
                snippet: 'Gravity \x01curves\x02 spacetime',
              ),
            ],
          ),
        ),
      ),
    );

    await tester.enterText(
      find.byKey(const ValueKey('global_search_input')),
      'curves',
    );
    await tester.pump(const Duration(milliseconds: 120));
    await tester.pump();

    expect(find.text('Chapter 4 · Paragraph 17'), findsOneWidget);
    await tester.tap(find.text('Chapter 4 · Paragraph 17'));
    await tester.pump();
    expect(jumpedBookId, 'book-42');
    expect(
      jumpedAnchor,
      const ReadingAnchor(chapterIndex: 3, blockId: 17, utf16Offset: 0),
    );
  });

  testWidgets('BookshelfLibraryScreen renders Shelves, Reading Now, Other PDFs, Notes tab, and actions sheet', (
    WidgetTester tester,
  ) async {
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          libraryControllerProvider.overrideWith(_StubLibraryController.new),
        ],
        child: const MaterialApp(home: BookshelfLibraryScreen()),
      ),
    );
    await tester.pump();
    await tester.pump();

    expect(find.text('Shelves'), findsOneWidget);
    expect(find.text('Reading Now'), findsOneWidget);
    expect(find.text('Other PDFs'), findsOneWidget);
    expect(find.text('Physics'), findsOneWidget);
    expect(find.text('incoming.pdf'), findsOneWidget);

    // "All Books" is pinned left of user shelves; long-press dragging reorders shelves.
    final allBooksX = tester.getTopLeft(find.byKey(const ValueKey('shelf_chip_all'))).dx;
    final physicsBeforeX = tester.getTopLeft(find.byKey(const ValueKey('shelf_chip_Physics'))).dx;
    final csBeforeX = tester.getTopLeft(find.byKey(const ValueKey('shelf_chip_CS'))).dx;
    expect(allBooksX, lessThan(physicsBeforeX));
    expect(physicsBeforeX, lessThan(csBeforeX));

    final gesture = await tester.startGesture(
      tester.getCenter(find.byKey(const ValueKey('shelf_chip_CS'))),
    );
    await tester.pump(const Duration(milliseconds: 600));
    await gesture.moveTo(
      tester.getCenter(find.byKey(const ValueKey('shelf_chip_Physics'))) -
          const Offset(24, 0),
    );
    await tester.pump();
    await gesture.up();
    await tester.pumpAndSettle();

    expect(
      tester.getTopLeft(find.byKey(const ValueKey('shelf_chip_all'))).dx,
      equals(allBooksX),
    );
    expect(
      tester.getTopLeft(find.byKey(const ValueKey('shelf_chip_CS'))).dx,
      lessThan(tester.getTopLeft(find.byKey(const ValueKey('shelf_chip_Physics'))).dx),
    );

    // Dragging the shelves strip horizontally scrolls "All Books" too.
    await tester.drag(
      find.byKey(const ValueKey('shelves_scroll_view')),
      const Offset(-80, 0),
    );
    await tester.pump();
    final scrollView = tester.widget<CustomScrollView>(
      find.byKey(const ValueKey('shelves_scroll_view')),
    );
    expect(scrollView.scrollDirection, Axis.horizontal);
    expect(scrollView.slivers.length, 3);

    // Scroll grid card into view before long pressing to open actions sheet
    final cardTitle = find.text('Engineering Compilers').last;
    await tester.ensureVisible(cardTitle);
    await tester.pump();
    await tester.longPress(cardTitle);
    await tester.pumpAndSettle();
    expect(find.text('Shelves & Folders'), findsOneWidget);
    expect(find.text('Edit Title & Author'), findsOneWidget);
    expect(find.text('Compact Original PDF'), findsOneWidget);
    expect(find.text('Export Clean EPUB 3'), findsOneWidget);
    expect(find.text('Export Highlights (.md)'), findsOneWidget);
    expect(find.text('Remove from Library'), findsOneWidget);

    await tester.tap(find.text('Edit Title & Author'));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('edit_book_title_field')), findsOneWidget);
    expect(find.byKey(const ValueKey('edit_book_author_field')), findsOneWidget);
    expect(find.byKey(const ValueKey('save_book_metadata_btn')), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();

    // Switch to Notes & Highlights tab and verify highlight + note display
    await tester.tap(find.text('Notes'));
    await tester.pumpAndSettle();
    expect(find.text('Notes & Highlights'), findsOneWidget);
    expect(find.text('Fields are operator-valued distributions.'), findsOneWidget);
    expect(find.text('Key concept for Chapter 1'), findsOneWidget);
  });

  testWidgets('PdfMarginCropCanvas drags edge handle and clamps crop rectangle', (
    WidgetTester tester,
  ) async {
    var latestCrop = ReflowCropRect.fullPage;

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SizedBox(
            width: 300,
            height: 400,
            child: StatefulBuilder(
              builder: (context, setState) => PdfMarginCropCanvas(
                pdfPath: '/tmp/source.pdf',
                pageIndex: 0,
                cropRect: latestCrop,
                nightInvert: false,
                palette: VellumThemePalette.paper,
                onCropChanged: (r) => setState(() => latestCrop = r),
                frameLoaderOverride: (_, __) async => PdfRawFrame(
                  width: 30,
                  height: 40,
                  rgbaBytes: Uint8List.fromList(
                    List<int>.filled(30 * 40 * 4, 250),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );

    await tester.pump();
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 60)),
    );
    await tester.pump();

    final leftHandle = find.byKey(const ValueKey('crop_handle_left'));
    expect(leftHandle, findsOneWidget);
    await tester.drag(leftHandle, const Offset(45, 0));
    await tester.pump();
    expect(latestCrop.x0, greaterThan(0.05));
    expect(latestCrop.x0, lessThanOrEqualTo(0.75));
  });
}
