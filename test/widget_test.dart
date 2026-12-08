import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:vellum/main.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/library/state/library_controller.dart';

class _EmptyTestLibraryController extends LibraryController {
  @override
  Future<LibraryState> build() async => const LibraryState(
        books: [],
        activeImports: [],
        selectedTag: null,
        sortMode: LibrarySortMode.recent,
        booksRootDir: '/tmp/vellum_test_books',
      );
}

void main() {
  testWidgets('VellumApp renders BookshelfLibraryScreen with default sepia theme', (
    WidgetTester tester,
  ) async {
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          libraryControllerProvider
              .overrideWith(_EmptyTestLibraryController.new),
        ],
        child: const VellumApp(),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('Vellum'), findsOneWidget);
    expect(find.text('Your offline shelf is empty'), findsOneWidget);

    final container = ProviderScope.containerOf(
      tester.element(find.byType(VellumApp)),
    );
    expect(container.read(typographyProvider).themeId, VellumThemeId.sepia);
    container.read(typographyProvider.notifier).setTheme(VellumThemeId.oled);
    await tester.pump();
    expect(container.read(typographyProvider).palette.isDark, isTrue);
  });
}
