import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/widgets/reader_gesture_layer.dart';
import 'package:vellum/src/features/reader/widgets/typography_sheet.dart';

void main() {
  testWidgets('VellumTypographySheet fires theme, font, slider, and toggle callbacks', (
    WidgetTester tester,
  ) async {
    var dragStarted = 0;
    final liveUpdates = <TypographySettings>[];
    final committedUpdates = <TypographySettings>[];

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Align(
            alignment: Alignment.bottomCenter,
            child: VellumTypographySheet(
              initialSettings: const TypographySettings(),
              onDragStart: () => dragStarted++,
              onLiveChanged: liveUpdates.add,
              onCommitted: committedUpdates.add,
            ),
          ),
        ),
      ),
    );

    // 1. All 4 theme swatches exist and switching theme to OLED updates callbacks.
    expect(find.text('Paper'), findsOneWidget);
    expect(find.text('Sepia'), findsOneWidget);
    expect(find.text('Dark'), findsOneWidget);
    expect(find.text('OLED'), findsOneWidget);

    await tester.tap(find.byKey(const ValueKey('theme_swatch_oled')));
    await tester.pump();
    expect(liveUpdates.last.themeId, VellumThemeId.oled);
    expect(committedUpdates.last.themeId, VellumThemeId.oled);

    // 2. Font family chips switch cleanly.
    await tester.tap(find.byKey(const ValueKey('font_chip_JetBrainsMono')));
    await tester.pump();
    expect(committedUpdates.last.fontFamily, 'JetBrainsMono');

    // 3. Dragging Font Size slider fires onDragStart, onLiveChanged, and onCommitted.
    final fontSlider = find.byKey(const ValueKey('slider_font_size'));
    await tester.drag(fontSlider, const Offset(80, 0));
    await tester.pumpAndSettle();
    expect(dragStarted, greaterThanOrEqualTo(1));
    expect(liveUpdates.last.fontSize, greaterThan(18.0));
    expect(committedUpdates.last.fontSize, greaterThan(18.0));

    // 4. Dragging Line Height and Margins sliders updates values.
    await tester.drag(
      find.byKey(const ValueKey('slider_line_height')),
      const Offset(60, 0),
    );
    await tester.pumpAndSettle();
    expect(committedUpdates.last.lineHeight, greaterThan(1.50));

    await tester.drag(
      find.byKey(const ValueKey('slider_margins')),
      const Offset(60, 0),
    );
    await tester.pumpAndSettle();
    expect(committedUpdates.last.horizontalMargin, greaterThan(22.0));

    // 5. Left/Justify and Slide/Instant segmented toggles fire callbacks.
    await tester.tap(find.text('Left'));
    await tester.pump();
    expect(committedUpdates.last.textAlign, TextAlign.left);

    await tester.tap(find.text('Instant'));
    await tester.pump();
    expect(committedUpdates.last.turnMode, PageTurnMode.instant);
  });

  testWidgets('ReaderGestureLayer routes tap zones, HUD dismissal, and two-finger X-Ray peek', (
    WidgetTester tester,
  ) async {
    var prevCount = 0;
    var nextCount = 0;
    var hudToggleCount = 0;
    var hudVisible = false;
    var blockContentHit = false;
    Offset? xRayMidpoint;
    Offset? longPressPos;

    Future<void> pumpLayer() async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 400,
              height: 600,
              child: ReaderGestureLayer(
                isHudVisible: hudVisible,
                onTryContentHitTest: (_) => blockContentHit,
                onToggleHud: () => hudToggleCount++,
                onPreviousPage: () => prevCount++,
                onNextPage: () => nextCount++,
                onLongPressWord: (pos) => longPressPos = pos,
                onXRaySourcePeek: (mid) => xRayMidpoint = mid,
                child: const SizedBox.expand(),
              ),
            ),
          ),
        ),
      );
    }

    await pumpLayer();

    // Left 25% -> previous page
    await tester.tapAt(const Offset(40, 300));
    await tester.pump();
    expect(prevCount, 1);

    // Center zones (both 0.35 and 0.50) -> toggle HUD
    await tester.tapAt(const Offset(140, 300));
    await tester.pump();
    expect(hudToggleCount, 1);

    await tester.tapAt(const Offset(200, 300));
    await tester.pump();
    expect(hudToggleCount, 2);

    // Right edge (>= 0.65) -> next page
    await tester.tapAt(const Offset(300, 300));
    await tester.pump();
    expect(nextCount, 1);

    // Content hit test absorbs tap before navigation
    blockContentHit = true;
    await tester.tapAt(const Offset(300, 300));
    await tester.pump();
    expect(nextCount, 1);
    blockContentHit = false;

    // HUD visible dismisses HUD even on Right tap
    hudVisible = true;
    await pumpLayer();
    await tester.tapAt(const Offset(320, 300));
    await tester.pump();
    expect(hudToggleCount, 3);
    expect(nextCount, 1);
    hudVisible = false;
    await pumpLayer();

    // Two-finger crisp tap triggers X-Ray Source Peek at midpoint
    final g1 = await tester.startGesture(const Offset(160, 260), pointer: 10);
    final g2 = await tester.startGesture(const Offset(240, 340), pointer: 11);
    await tester.pump(const Duration(milliseconds: 60));
    await g1.up();
    await g2.up();
    await tester.pump();
    expect(xRayMidpoint, const Offset(200, 300));

    // Long press fires onLongPressWord
    await tester.longPressAt(const Offset(220, 280));
    await tester.pump();
    expect(longPressPos, const Offset(220, 280));
  });
}
