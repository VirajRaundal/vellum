import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:vellum/src/core/storage/asset_unpacker.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/library/library_screen.dart';
import 'package:vellum/src/features/library/ocr_coordinator.dart';
import 'package:vellum/src/features/library/share_intent_wrapper.dart';
import 'package:vellum/src/features/library/state/library_controller.dart';
import 'package:vellum/src/rust/api/dictionary.dart' as rust_dict;
import 'package:vellum/src/rust/api/engine.dart' as rust_engine;
import 'package:vellum/src/rust/api/library.dart' as rust_lib;
import 'package:vellum/src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  try {
    await RustLib.init();

    final docsDir = await getApplicationDocumentsDirectory();
    final unpacked = await OfflineAssetUnpacker.ensureUnpacked();

    await Future.wait([
      rust_lib.initLibraryDb(dbPath: p.join(docsDir.path, 'vellum_library.db')),
      if (unpacked.dictDbPath != null)
        rust_dict.initOfflineDictionary(dictDbPath: unpacked.dictDbPath!),
      if (unpacked.dehyphenFstPath != null)
        rust_engine.initDehyphenDictionary(
          fstZstPath: unpacked.dehyphenFstPath!,
        ),
    ]);

    runApp(
      ProviderScope(
        overrides: [
          pendingOcrHookProvider.overrideWith((ref) {
            final coordinator = ref.read(ocrCoordinatorProvider);
            return (bookId, booksRootDir, pages) {
              coordinator.runProgressiveOcr(
                bookId: bookId,
                booksRootDir: booksRootDir,
                pendingOcrPages: pages,
                onBatchCommitted: () {
                  ref.read(libraryControllerProvider.notifier).refreshBooks();
                },
              );
            };
          }),
        ],
        child: const VellumApp(),
      ),
    );
  } catch (err, st) {
    debugPrint('Vellum startup failed: $err\n$st');
    runApp(_StartupErrorApp(error: err));
  }
}

class VellumApp extends ConsumerWidget {
  const VellumApp({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final palette = ref.watch(typographyProvider).palette;
    return MaterialApp(
      title: 'Vellum',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        brightness: palette.brightness,
        scaffoldBackgroundColor: palette.background,
        colorScheme: ColorScheme.fromSeed(
          seedColor: palette.accent,
          brightness: palette.brightness,
        ),
        useMaterial3: true,
      ),
      home: const ShareIntentWrapper(child: BookshelfLibraryScreen()),
    );
  }
}

class _StartupErrorApp extends StatelessWidget {
  final Object error;
  const _StartupErrorApp({required this.error});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      debugShowCheckedModeBanner: false,
      home: Scaffold(
        backgroundColor: const Color(0xFFF6F1E7),
        body: SafeArea(
          child: Center(
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const Icon(
                    Icons.error_outline_rounded,
                    size: 48,
                    color: Color(0xFF9E3B33),
                  ),
                  const SizedBox(height: 16),
                  const Text(
                    'Vellum failed to initialize',
                    style: TextStyle(
                      fontSize: 18,
                      fontWeight: FontWeight.w600,
                      color: Color(0xFF2B2118),
                    ),
                  ),
                  const SizedBox(height: 8),
                  Text(
                    '$error',
                    textAlign: TextAlign.center,
                    style: const TextStyle(
                      fontSize: 13,
                      color: Color(0xFF5C4D3C),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
