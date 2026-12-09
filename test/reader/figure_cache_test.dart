import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/widgets/on_demand_figure_card.dart';

// Valid 1x1 transparent PNG bytes so Image.file decodes cleanly in widget tests.
final List<int> _transparent1x1Png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
);

void main() {
  test('FigureCacheManager evicts least recently modified files past budget',
      () async {
    final tmp = await Directory.systemTemp.createTemp('vellum_fig_lru_');
    try {
      final manager = FigureCacheManager(
        maxBytes: 2500,
        cacheDirOverride: tmp,
      );

      final f1 = File('${tmp.path}/old_p0_1.jpg');
      final f2 = File('${tmp.path}/mid_p1_2.jpg');
      final f3 = File('${tmp.path}/new_p2_3.jpg');

      await f1.writeAsBytes(List<int>.filled(1000, 1));
      await f1.setLastModified(DateTime(2025, 1, 1));
      await f2.writeAsBytes(List<int>.filled(1000, 2));
      await f2.setLastModified(DateTime(2025, 1, 2));
      await f3.writeAsBytes(List<int>.filled(1000, 3));
      await f3.setLastModified(DateTime(2025, 1, 3));

      await manager.evictIfNeeded();

      expect(f1.existsSync(), isFalse);
      expect(f2.existsSync(), isTrue);
      expect(f3.existsSync(), isTrue);
    } finally {
      await tmp.delete(recursive: true);
    }
  });

  testWidgets('OnDemandFigureCard renders once and serves subsequent build from cache',
      (WidgetTester tester) async {
    final tmp = (await tester.runAsync(
      () => Directory.systemTemp.createTemp('vellum_fig_card_'),
    ))!;
    try {
      final manager = FigureCacheManager(cacheDirOverride: tmp);
      var renderCount = 0;

      const block = HybridFigureBlock(
        id: 7,
        kind: HybridKindDto.figure,
        sourcePage: 2,
        cropRect: NormRectDto(x0: 0.1, y0: 0.2, x1: 0.9, y1: 0.5),
        aspectRatio: 1.8,
        caption: 'Figure 1: Cache check',
      );

      Widget buildCard() => MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 300,
                height: 200,
                child: OnDemandFigureCard(
                  bookId: 'bk-cache',
                  pdfPath: '${tmp.path}/source.pdf',
                  block: block,
                  palette: VellumThemePalette.sepia,
                  cacheManager: manager,
                  renderOverride: ({
                    required String pdfPath,
                    required int pageIndex,
                    required NormRectDto cropRect,
                    required int targetWidthPx,
                    required String outJpegPath,
                  }) async {
                    renderCount++;
                    expect(pageIndex, 2);
                    expect(targetWidthPx, lessThanOrEqualTo(900));
                    await File(outJpegPath).writeAsBytes(_transparent1x1Png);
                  },
                ),
              ),
            ),
          );

      await tester.pumpWidget(buildCard());
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 220));

      expect(renderCount, 1);
      expect(find.text('Figure 1: Cache check'), findsOneWidget);

      // Re-mount card with same key: must serve straight from disk cache.
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpWidget(buildCard());
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 220));

      expect(renderCount, 1);
    } finally {
      await tester.runAsync(() => tmp.delete(recursive: true));
    }
  });
}
