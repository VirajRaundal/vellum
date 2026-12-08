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
  await RustLib.init();

  final docsDir = await getApplicationDocumentsDirectory();
  final unpacked = await OfflineAssetUnpacker.ensureUnpacked();

  await Future.wait([
    rust_lib.initLibraryDb(dbPath: p.join(docsDir.path, 'vellum_library.db')),
    if (unpacked.dictDbPath != null)
      rust_dict.initOfflineDictionary(dictDbPath: unpacked.dictDbPath!),
    if (unpacked.dehyphenFstPath != null)
      rust_engine.initDehyphenDictionary(fstZstPath: unpacked.dehyphenFstPath!),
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
