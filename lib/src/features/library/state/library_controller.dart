import 'dart:async';
import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:vellum/src/features/reader/services/pdf_render_service.dart';
import 'package:vellum/src/rust/api/engine.dart' as rust_engine;
import 'package:vellum/src/rust/api/export.dart' as rust_export;
import 'package:vellum/src/rust/api/library.dart' as rust_lib;
import 'package:vellum/src/rust/storage/catalog.dart';

enum LibrarySortMode { recent, title, progress }

typedef PendingOcrHandler = void Function(
  String bookId,
  String booksRootDir,
  List<int> pendingOcrPages,
);

@immutable
class ActiveImportJob {
  final String jobId;
  final String sourcePath;
  final String fileName;
  final String stage;
  final int currentPage;
  final int totalPages;
  final String? bookId;
  final String? error;

  const ActiveImportJob({
    required this.jobId,
    required this.sourcePath,
    required this.fileName,
    required this.stage,
    required this.currentPage,
    required this.totalPages,
    this.bookId,
    this.error,
  });

  double get progressFraction =>
      totalPages > 0 ? (currentPage / totalPages).clamp(0.0, 1.0) : 0.0;

  ActiveImportJob copyWith({
    String? stage,
    int? currentPage,
    int? totalPages,
    String? bookId,
    String? error,
  }) {
    return ActiveImportJob(
      jobId: jobId,
      sourcePath: sourcePath,
      fileName: fileName,
      stage: stage ?? this.stage,
      currentPage: currentPage ?? this.currentPage,
      totalPages: totalPages ?? this.totalPages,
      bookId: bookId ?? this.bookId,
      error: error ?? this.error,
    );
  }
}

@immutable
class LibraryState {
  final List<BookCatalogItem> books;
  final List<ActiveImportJob> activeImports;
  final String? selectedTag;
  final LibrarySortMode sortMode;
  final String booksRootDir;

  const LibraryState({
    required this.books,
    required this.activeImports,
    required this.selectedTag,
    required this.sortMode,
    required this.booksRootDir,
  });

  List<String> get allTags {
    final set = <String>{};
    for (final b in books) {
      set.addAll(b.tags);
    }
    final list = set.toList()..sort();
    return list;
  }

  BookCatalogItem? get continueReadingBook {
    if (books.isEmpty) return null;
    final opened = books.where((b) => b.lastOpenedAtMs != null).toList();
    if (opened.isNotEmpty) {
      opened.sort(
        (a, b) => (b.lastOpenedAtMs ?? 0).compareTo(a.lastOpenedAtMs ?? 0),
      );
      return opened.first;
    }
    return books.first;
  }

  List<BookCatalogItem> get filteredBooks {
    final base = selectedTag == null
        ? List<BookCatalogItem>.from(books)
        : books.where((b) => b.tags.contains(selectedTag)).toList();

    switch (sortMode) {
      case LibrarySortMode.recent:
        base.sort((a, b) {
          final aMs = (a.lastOpenedAtMs ?? a.importedAtMs).toInt();
          final bMs = (b.lastOpenedAtMs ?? b.importedAtMs).toInt();
          return bMs.compareTo(aMs);
        });
      case LibrarySortMode.title:
        base.sort(
          (a, b) => a.title.toLowerCase().compareTo(b.title.toLowerCase()),
        );
      case LibrarySortMode.progress:
        base.sort((a, b) => b.progressRatio.compareTo(a.progressRatio));
    }
    return base;
  }

  LibraryState copyWith({
    List<BookCatalogItem>? books,
    List<ActiveImportJob>? activeImports,
    String? selectedTag,
    bool clearSelectedTag = false,
    LibrarySortMode? sortMode,
    String? booksRootDir,
  }) {
    return LibraryState(
      books: books ?? this.books,
      activeImports: activeImports ?? this.activeImports,
      selectedTag:
          clearSelectedTag ? null : (selectedTag ?? this.selectedTag),
      sortMode: sortMode ?? this.sortMode,
      booksRootDir: booksRootDir ?? this.booksRootDir,
    );
  }
}

final pendingOcrHookProvider = Provider<PendingOcrHandler?>((ref) => null);

final libraryControllerProvider =
    AsyncNotifierProvider<LibraryController, LibraryState>(
  LibraryController.new,
);

class LibraryController extends AsyncNotifier<LibraryState> {
  final List<StreamSubscription<rust_engine.ImportProgress>> _subscriptions = [];

  @override
  Future<LibraryState> build() async {
    ref.onDispose(() {
      for (final sub in _subscriptions) {
        sub.cancel();
      }
      _subscriptions.clear();
    });

    final docsDir = await getApplicationDocumentsDirectory();
    final booksRootDir = p.join(docsDir.path, 'books');
    await Directory(booksRootDir).create(recursive: true);

    final books = await rust_lib.listLibraryBooks();
    return LibraryState(
      books: books,
      activeImports: const [],
      selectedTag: null,
      sortMode: LibrarySortMode.recent,
      booksRootDir: booksRootDir,
    );
  }

  Future<void> refreshBooks() async {
    final current = state.valueOrNull;
    final books = await rust_lib.listLibraryBooks();
    if (current != null) {
      state = AsyncData(current.copyWith(books: books));
    }
  }

  void setSelectedTag(String? tag) {
    final current = state.valueOrNull;
    if (current == null) return;
    state = AsyncData(
      tag == null
          ? current.copyWith(clearSelectedTag: true)
          : current.copyWith(selectedTag: tag),
    );
  }

  void setSortMode(LibrarySortMode mode) {
    final current = state.valueOrNull;
    if (current == null) return;
    state = AsyncData(current.copyWith(sortMode: mode));
  }

  Future<void> importPdfPaths(List<String> paths) async {
    final current = state.valueOrNull ?? await future;
    final cleanPaths = paths
        .map((e) => e.trim())
        .where((e) => e.isNotEmpty)
        .toList();
    if (cleanPaths.isEmpty) return;

    for (var i = 0; i < cleanPaths.length; i++) {
      final path = cleanPaths[i];
      final jobId = '${DateTime.now().microsecondsSinceEpoch}_$i';
      final initialJob = ActiveImportJob(
        jobId: jobId,
        sourcePath: path,
        fileName: p.basename(path),
        stage: 'preparing',
        currentPage: 0,
        totalPages: 0,
      );

      final latest = state.valueOrNull ?? current;
      state = AsyncData(
        latest.copyWith(
          activeImports: [...latest.activeImports, initialJob],
        ),
      );

      final stream = rust_engine.importPdfBook(
        pdfPath: path,
        booksRootDir: latest.booksRootDir,
      );

      late final StreamSubscription<rust_engine.ImportProgress> sub;
      var lastOcrPages = const <int>[];
      var resolvedBookId = '';

      sub = stream.listen(
        (progress) {
          resolvedBookId = progress.bookId;
          if (progress.pendingOcrPages.isNotEmpty) {
            lastOcrPages = progress.pendingOcrPages.toList(growable: false);
          }
          _updateJob(
            jobId,
            (job) => job.copyWith(
              stage: progress.stage,
              currentPage: progress.currentPage,
              totalPages: progress.totalPages,
              bookId: progress.bookId.isEmpty ? null : progress.bookId,
            ),
          );
        },
        onError: (Object err) async {
          _updateJob(
            jobId,
            (job) => job.copyWith(stage: 'error', error: '$err'),
          );
          _subscriptions.remove(sub);
          await _cleanupTempPickerCache(path);
        },
        onDone: () async {
          _removeJob(jobId);
          _subscriptions.remove(sub);
          if (resolvedBookId.isNotEmpty) {
            final bookDir = p.join(latest.booksRootDir, resolvedBookId);
            final coverFile = File(p.join(bookDir, 'cover.jpg'));
            final sourcePdf = p.join(bookDir, 'source.pdf');
            if (!coverFile.existsSync() && File(sourcePdf).existsSync()) {
              try {
                await PdfRenderService.renderPageToFile(
                  pdfPath: sourcePdf,
                  pageIndex: 0,
                  targetWidth: 300,
                  outPath: coverFile.path,
                  jpegQuality: 75,
                );
              } catch (e, st) {
                debugPrint('Vellum cover render failed: $e\n$st');
              }
            }
          }
          await _cleanupTempPickerCache(path);
          await refreshBooks();
          if (lastOcrPages.isNotEmpty && resolvedBookId.isNotEmpty) {
            ref.read(pendingOcrHookProvider)?.call(
                  resolvedBookId,
                  latest.booksRootDir,
                  lastOcrPages,
                );
          }
        },
      );
      _subscriptions.add(sub);
    }
  }

  Future<void> updateBookMetadata({
    required String bookId,
    required String title,
    String? author,
  }) async {
    final current = state.valueOrNull ?? await future;
    final cleanTitle = title.trim();
    if (cleanTitle.isEmpty) return;
    final cleanAuthor = author?.trim();
    await rust_lib.updateBookMetadata(
      bookId: bookId,
      booksRootDir: current.booksRootDir,
      title: cleanTitle,
      author: (cleanAuthor == null || cleanAuthor.isEmpty) ? null : cleanAuthor,
    );
    await refreshBooks();
  }

  Future<PdfCompactResult> compactBookSourcePdf(String bookId) async {
    final current = state.valueOrNull ?? await future;
    final sourcePdf = p.join(current.booksRootDir, bookId, 'source.pdf');
    return PdfRenderService.compactPdfToFile(
      pdfPath: sourcePdf,
      outPath: sourcePdf,
    );
  }

  Future<void> _cleanupTempPickerCache(String sourcePath) async {
    try {
      final normalized = sourcePath.replaceAll('\\', '/');
      if (normalized.contains('/cache/file_picker/') ||
          normalized.contains('/file_picker/')) {
        final f = File(sourcePath);
        if (f.existsSync()) {
          await f.delete();
        }
      }
      if (_subscriptions.isEmpty) {
        await FilePicker.platform.clearTemporaryFiles();
      }
    } catch (_) {
      // Ignore platforms without file_picker cache implementation (e.g. widget tests).
    }
  }

  Future<void> deleteBook(String bookId) async {
    final current = state.valueOrNull;
    if (current == null) return;

    await rust_lib.deleteBookTombstone(bookId: bookId);
    final dir = Directory(p.join(current.booksRootDir, bookId));
    if (dir.existsSync()) {
      await dir.delete(recursive: true);
    }
    state = AsyncData(
      current.copyWith(
        books: current.books
            .where((b) => b.bookId != bookId)
            .toList(growable: false),
      ),
    );
  }

  Future<rust_export.ExportResult> exportEpub(
    BookCatalogItem book, {
    bool universalImageCompat = true,
  }) async {
    final current = state.valueOrNull ?? await future;
    final tmpDir = await getTemporaryDirectory();
    final safeName = _sanitizeFileName(book.title);
    final outPath = p.join(tmpDir.path, '$safeName.epub');
    return rust_export.exportEpubFile(
      booksRootDir: current.booksRootDir,
      bookId: book.bookId,
      outputEpubPath: outPath,
      universalImageCompat: universalImageCompat,
    );
  }

  Future<rust_export.ExportResult> exportMarkdown(
    BookCatalogItem book, {
    bool obsidianCallouts = true,
    bool includeFrontmatter = true,
    bool includeBookmarks = true,
    bool includePdfPageNumbers = true,
  }) async {
    final current = state.valueOrNull ?? await future;
    final tmpDir = await getTemporaryDirectory();
    final safeName = _sanitizeFileName(book.title);
    final outPath = p.join(tmpDir.path, '$safeName-highlights.md');
    return rust_export.exportHighlightsMarkdownFile(
      booksRootDir: current.booksRootDir,
      bookId: book.bookId,
      outputMdPath: outPath,
      obsidianCallouts: obsidianCallouts,
      includeFrontmatter: includeFrontmatter,
      includeBookmarks: includeBookmarks,
      includePdfPageNumbers: includePdfPageNumbers,
    );
  }

  void _updateJob(
    String jobId,
    ActiveImportJob Function(ActiveImportJob) transform,
  ) {
    final current = state.valueOrNull;
    if (current == null) return;
    state = AsyncData(
      current.copyWith(
        activeImports: [
          for (final job in current.activeImports)
            job.jobId == jobId ? transform(job) : job,
        ],
      ),
    );
  }

  void _removeJob(String jobId) {
    final current = state.valueOrNull;
    if (current == null) return;
    state = AsyncData(
      current.copyWith(
        activeImports: current.activeImports
            .where((j) => j.jobId != jobId)
            .toList(growable: false),
      ),
    );
  }

  static String _sanitizeFileName(String raw) {
    final cleaned =
        raw.trim().replaceAll(RegExp(r'[^a-zA-Z0-9._-]+'), '_');
    return cleaned.isEmpty ? 'vellum_book' : cleaned;
  }
}
