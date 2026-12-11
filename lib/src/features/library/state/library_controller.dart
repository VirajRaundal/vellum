import 'dart:async';
import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:vellum/src/features/reader/services/pdf_render_service.dart';
import 'package:vellum/src/rust/api/engine.dart' as rust_engine;
import 'package:vellum/src/rust/api/export.dart' as rust_export;
import 'package:vellum/src/rust/api/library.dart' as rust_lib;
import 'package:vellum/src/rust/storage/catalog.dart';
import 'package:vellum/src/rust/storage/db.dart';

@immutable
sealed class ShelfFilter {
  const ShelfFilter();
  String? get nameOrNull => switch (this) {
        AllBooksFilter() => null,
        NamedShelfFilter(:final name) => name,
      };
}

final class AllBooksFilter extends ShelfFilter {
  const AllBooksFilter();
}

final class NamedShelfFilter extends ShelfFilter {
  final String name;
  const NamedShelfFilter(this.name);
}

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
  final List<ShelfSummary> shelves;
  final List<LibraryAnnotationItem> annotations;
  final List<ActiveImportJob> activeImports;
  final ShelfFilter shelfFilter;
  final LibrarySortMode sortMode;
  final String booksRootDir;

  const LibraryState({
    required this.books,
    this.shelves = const [],
    this.annotations = const [],
    required this.activeImports,
    this.shelfFilter = const AllBooksFilter(),
    required this.sortMode,
    required this.booksRootDir,
  });

  String? get selectedTag => shelfFilter.nameOrNull;

  List<ShelfSummary> get effectiveShelves {
    if (shelves.isNotEmpty) return shelves;
    final counts = <String, int>{};
    for (final b in books) {
      for (final tag in b.tags) {
        counts[tag] = (counts[tag] ?? 0) + 1;
      }
    }
    final names = counts.keys.toList()
      ..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
    return [
      for (final name in names)
        ShelfSummary(
          tagId: name,
          name: name,
          colorHex: null,
          bookCount: counts[name] ?? 0,
        ),
    ];
  }

  List<String> get allTags {
    final set = <String>{
      for (final s in shelves) s.name,
      for (final b in books) ...b.tags,
    };
    final list = set.toList()
      ..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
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
        : books
            .where(
              (b) => b.tags.any(
                (t) => t.toLowerCase() == selectedTag!.toLowerCase(),
              ),
            )
            .toList();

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

  /// Books actively being read (progress strictly between 0% and 99%).
  List<BookCatalogItem> get readingNowBooks {
    if (selectedTag != null) return const [];
    final active = books
        .where((b) => b.progressRatio > 0.0 && b.progressRatio < 0.99)
        .toList();
    active.sort((a, b) {
      final aMs = (a.lastOpenedAtMs ?? a.importedAtMs).toInt();
      final bMs = (b.lastOpenedAtMs ?? b.importedAtMs).toInt();
      return bMs.compareTo(aMs);
    });
    return active;
  }

  /// Books shown in the main bookshelf grid (excluding Reading Now when in All Books).
  List<BookCatalogItem> get bookshelfOtherBooks {
    if (selectedTag != null) return filteredBooks;
    final readingIds = {for (final b in readingNowBooks) b.bookId};
    return filteredBooks
        .where((b) => !readingIds.contains(b.bookId))
        .toList(growable: false);
  }

  LibraryState copyWith({
    List<BookCatalogItem>? books,
    List<ShelfSummary>? shelves,
    List<LibraryAnnotationItem>? annotations,
    List<ActiveImportJob>? activeImports,
    String? selectedTag,
    bool clearSelectedTag = false,
    ShelfFilter? shelfFilter,
    LibrarySortMode? sortMode,
    String? booksRootDir,
  }) {
    final resolvedFilter = shelfFilter ??
        (clearSelectedTag
            ? const AllBooksFilter()
            : selectedTag != null
                ? NamedShelfFilter(selectedTag)
                : this.shelfFilter);
    return LibraryState(
      books: books ?? this.books,
      shelves: shelves ?? this.shelves,
      annotations: annotations ?? this.annotations,
      activeImports: activeImports ?? this.activeImports,
      shelfFilter: resolvedFilter,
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

    List<rust_engine.RepairedBookTask> repairTasks = const [];
    try {
      repairTasks = await rust_engine.repairLibraryBundles(
        booksRootDir: booksRootDir,
      );
    } catch (e, st) {
      debugPrint('Vellum library bundle repair skipped: $e\n$st');
    }

    final (books, shelves, annotations) = await _fetchCatalogSnapshot();
    if (repairTasks.isNotEmpty) {
      unawaited(_runPostRepairTasks(booksRootDir, repairTasks));
    }

    return LibraryState(
      books: books,
      shelves: shelves,
      annotations: annotations,
      activeImports: const [],
      shelfFilter: const AllBooksFilter(),
      sortMode: LibrarySortMode.recent,
      booksRootDir: booksRootDir,
    );
  }

  Future<
      (
        List<BookCatalogItem>,
        List<ShelfSummary>,
        List<LibraryAnnotationItem>,
      )> _fetchCatalogSnapshot() => (
        rust_lib.listLibraryBooks(),
        rust_lib.listLibraryShelves(),
        rust_lib.listAllAnnotations(notesOnly: false),
      ).wait;

  Future<void> refreshBooks() async {
    final current = state.valueOrNull;
    if (current == null) return;
    final (books, shelves, annotations) = await _fetchCatalogSnapshot();
    state = AsyncData(
      current.copyWith(
        books: books,
        shelves: shelves,
        annotations: annotations,
      ),
    );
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
            await _ensureCoverExists(latest.booksRootDir, resolvedBookId);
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

  Future<void> _ensureCoverExists(String booksRootDir, String bookId) async {
    final bookDir = p.join(booksRootDir, bookId);
    final coverFile = File(p.join(bookDir, 'cover.jpg'));
    final sourcePdf = p.join(bookDir, 'source.pdf');
    if (coverFile.existsSync() || !File(sourcePdf).existsSync()) return;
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

  Future<void> _runPostRepairTasks(
    String booksRootDir,
    List<rust_engine.RepairedBookTask> tasks,
  ) async {
    var generatedAnyCover = false;
    for (final task in tasks) {
      if (task.needsCover) {
        await _ensureCoverExists(booksRootDir, task.bookId);
        generatedAnyCover = true;
      }
      if (task.pendingOcrPages.isNotEmpty) {
        ref.read(pendingOcrHookProvider)?.call(
              task.bookId,
              booksRootDir,
              task.pendingOcrPages,
            );
      }
    }
    if (generatedAnyCover) {
      imageCache.clear();
      imageCache.clearLiveImages();
      await refreshBooks();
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

  Future<void> createShelf(String name, {String? colorHex}) async {
    final clean = name.trim();
    if (clean.isEmpty) return;
    await rust_lib.createShelf(name: clean, colorHex: colorHex);
    await refreshBooks();
  }

  Future<void> renameShelf(String oldName, String newName) async {
    final cleanNew = newName.trim();
    if (cleanNew.isEmpty) return;
    final current = state.valueOrNull;
    final ok = await rust_lib.renameShelf(oldName: oldName, newName: cleanNew);
    if (ok &&
        current?.selectedTag != null &&
        current!.selectedTag!.toLowerCase() == oldName.trim().toLowerCase()) {
      setSelectedTag(cleanNew);
    }
    await refreshBooks();
  }

  Future<void> deleteShelf(String name) async {
    final current = state.valueOrNull;
    await rust_lib.deleteShelf(name: name);
    if (current?.selectedTag != null &&
        current!.selectedTag!.toLowerCase() == name.trim().toLowerCase()) {
      setSelectedTag(null);
    }
    await refreshBooks();
  }

  Future<void> setBookShelves(String bookId, List<String> shelfNames) async {
    await rust_lib.setBookShelves(bookId: bookId, shelfNames: shelfNames);
    await refreshBooks();
  }

  Future<void> reorderShelves(int oldIndex, int newIndex) async {
    final current = state.valueOrNull;
    if (current == null) return;
    final list = List<ShelfSummary>.from(current.effectiveShelves);
    if (oldIndex < 0 || oldIndex >= list.length) return;
    final targetIndex = newIndex.clamp(0, list.length - 1);
    if (targetIndex == oldIndex) return;

    final moved = list.removeAt(oldIndex);
    list.insert(targetIndex, moved);
    state = AsyncData(current.copyWith(shelves: list));

    final persisted = await rust_lib.reorderShelves(
      orderedNames: [for (final s in list) s.name],
    );
    final latest = state.valueOrNull;
    if (latest != null) {
      state = AsyncData(latest.copyWith(shelves: persisted));
    }
  }

  Future<void> updateAnnotationNoteAndColor({
    required LibraryAnnotationItem item,
    required String colorToken,
    String? noteMarkdown,
  }) async {
    final trimmedNote = noteMarkdown?.trim();
    await rust_lib.upsertAnnotation(
      input: UpsertAnnotationInput(
        annotationId: item.annotationId,
        bookId: item.bookId,
        kind: item.kind,
        chapterIndex: item.chapterIndex,
        startBlockId: item.startBlockId,
        startUtf16: item.startUtf16,
        endBlockId: item.endBlockId,
        endUtf16: item.endUtf16,
        quotedText: item.quotedText,
        noteMarkdown:
            (trimmedNote == null || trimmedNote.isEmpty) ? null : trimmedNote,
        colorToken: colorToken,
        sourceAnchorsJson: item.sourceAnchorsJson,
        createdAtMs: item.createdAtMs,
      ),
    );
    await refreshBooks();
  }

  Future<void> deleteAnnotation(String annotationId) async {
    await rust_lib.deleteAnnotationTombstone(annotationId: annotationId);
    await refreshBooks();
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
