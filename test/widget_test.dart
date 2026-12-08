import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:vellum/main.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';

void main() {
  testWidgets('VellumApp renders ready shell with default sepia theme', (
    WidgetTester tester,
  ) async {
    await tester.pumpWidget(const ProviderScope(child: VellumApp()));

    expect(find.text('Vellum Core Ready'), findsOneWidget);

    final container = ProviderScope.containerOf(
      tester.element(find.byType(VellumApp)),
    );
    expect(container.read(typographyProvider).themeId, VellumThemeId.sepia);
    expect(container.read(typographyProvider).palette.isDark, isFalse);

    container.read(typographyProvider.notifier).setTheme(VellumThemeId.oled);
    await tester.pump();
    expect(container.read(typographyProvider).palette.isDark, isTrue);
    expect(
      container.read(typographyProvider).palette.background,
      const Color(0xFF000000),
    );
  });
}
