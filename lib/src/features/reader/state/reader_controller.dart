import 'dart:async';
import 'dart:io';
import 'dart:isolate';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/pagination/paginator.dart';
import 'package:vellum/src/features/reader/selection/selection_resolver.dart';
import 'package:vellum/src/rust/api/library.dart' as rust_lib;
import 'package:vellum/src/rust/storage/catalog.dart';
import 'package:vellum/src/rust/storage/db.dart';

@immutable
class ReaderOpenArgs {
  final String bookId;
  final ReadingAnchor? initialAnchor;
  final Size initialViewportSize;
  final EdgeInsets initialContentInsets;

  const ReaderOpenArgs({
    required this.bookId,
    this.initialAnchor,
    this.initialViewportSize = const Size(390, 844),
    this.initialContentInsets = const EdgeInsets.fromLTRB(0, 64, 0, 88),
  });

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ReaderOpenArgs &&
          bookId == other.bookId &&
          initialAnchor == other.initialAnchor;

  @override
  int get hashCode => Object.hash(bookId, initialAnchor);
}

@immutable
class VirtualPageRef {
  final ChapterWindowEntry entry;
  final PageSlice slice;

  const VirtualPageRef({required this.entry, required this.slice});
}

@immutable
class ChapterWindowEntry {
  final ChapterDoc chapter;
  final List<PageSlice> pages;
  final List<HighlightRange> highlights;
  final List<StoredHighlight> rawAnnotations;
  final bool isComplete;

  const ChapterWindowEntry({
    required this.chapter,
    required this.pages,
    required this.highlights,
    this.rawAnnotations = const [],
    required this.isComplete,
  });

  ChapterWindowEntry copyWith({
    ChapterDoc? chapter,
    List<PageSlice>? pages,
    List<HighlightRange>? highlights,
    List<StoredHighlight>? rawAnnotations,
    bool? isComplete,
  }) {
    return ChapterWindowEntry(
      chapter: chapter ?? this.chapter,
      pages: pages ?? this.pages,
      highlights: highlights ?? this.highlights,
      rawAnnotations: rawAnnotations ?? this.rawAnnotations,
      isComplete: isComplete ?? this.isComplete,
    );
  }
}

@immutable
class ReaderState {
  final BookManifest manifest;
  final String bookDir;
  final int currentChapterIndex;
  final ChapterWindowEntry? prevChapter;
  final ChapterWindowEntry currentChapter;
  final ChapterWindowEntry? nextChapter;
  final List<VirtualPageRef> virtualPages;
  final int currentVirtualIndex;
  final ReadingAnchor currentAnchor;
  final TypographySettings committedTypography;
  final TypographySettings livePreviewTypography;
  final bool isScrubbingTypography;
  final ReadingAnchor? lockedPreviewAnchor;
  final Size viewportSize;
  final EdgeInsets contentInsets;

  const ReaderState({
    required this.manifest,
    required this.bookDir,
    required this.currentChapterIndex,
    required this.prevChapter,
    required this.currentChapter,
    required this.nextChapter,
    required this.virtualPages,
    required this.currentVirtualIndex,
    required this.currentAnchor,
    required this.committedTypography,
    required this.livePreviewTypography,
    required this.isScrubbingTypography,
    required this.lockedPreviewAnchor,
    required this.viewportSize,
    this.contentInsets = const EdgeInsets.fromLTRB(0, 64, 0, 88),
  });

  VirtualPageRef? get currentPageRef =>
      (currentVirtualIndex >= 0 && currentVirtualIndex < virtualPages.length)
          ? virtualPages[currentVirtualIndex]
          : null;

  int get currentChapterPageNumber {
    final prevLen = prevChapter?.pages.length ?? 0;
    final idx = (currentVirtualIndex - prevLen)
        .clamp(0, math.max(0, currentChapter.pages.length - 1))
        .toInt();
    return idx + 1;
  }

  int get currentChapterTotalPages =>
      math.max(1, currentChapter.pages.length);

  int get minutesLeftInChapter {
    final total = currentChapterTotalPages;
    final current = currentChapterPageNumber;
    final remainingFraction = ((total - current + 1) / total).clamp(0.0, 1.0);
    final remainingWords = currentChapter.chapter.wordCount * remainingFraction;
    return math.max(1, (remainingWords / 235.0).ceil());
  }

  double get bookProgressRatio {
    final totalWords = manifest.totalWords;
    if (totalWords <= 0) return 0.0;
    var wordsBefore = 0;
    for (final meta in manifest.chapters) {
      if (meta.chapterIndex < currentChapterIndex) {
        wordsBefore += meta.wordCount;
      }
    }
    final chFraction =
        currentChapterPageNumber / math.max(1, currentChapterTotalPages);
    final wordsHere = currentChapter.chapter.wordCount * chFraction;
    return ((wordsBefore + wordsHere) / totalWords).clamp(0.0, 1.0);
  }

  ReaderState copyWith({
    BookManifest? manifest,
    int? currentChapterIndex,
    ChapterWindowEntry? prevChapter,
    bool clearPrev = false,
    ChapterWindowEntry? currentChapter,
    ChapterWindowEntry? nextChapter,
    bool clearNext = false,
    List<VirtualPageRef>? virtualPages,
    int? currentVirtualIndex,
    ReadingAnchor? currentAnchor,
    TypographySettings? committedTypography,
    TypographySettings? livePreviewTypography,
    bool? isScrubbingTypography,
    ReadingAnchor? lockedPreviewAnchor,
    bool clearLockedAnchor = false,
    Size? viewportSize,
    EdgeInsets? contentInsets,
  }) {
    return ReaderState(
      manifest: manifest ?? this.manifest,
      bookDir: bookDir,
      currentChapterIndex: currentChapterIndex ?? this.currentChapterIndex,
      prevChapter: clearPrev ? null : (prevChapter ?? this.prevChapter),
      currentChapter: currentChapter ?? this.currentChapter,
      nextChapter: clearNext ? null : (nextChapter ?? this.nextChapter),
      virtualPages: virtualPages ?? this.virtualPages,
      currentVirtualIndex: currentVirtualIndex ?? this.currentVirtualIndex,
      currentAnchor: currentAnchor ?? this.currentAnchor,
      committedTypography: committedTypography ?? this.committedTypography,
      livePreviewTypography:
          livePreviewTypography ?? this.livePreviewTypography,
      isScrubbingTypography:
          isScrubbingTypography ?? this.isScrubbingTypography,
      lockedPreviewAnchor: clearLockedAnchor
          ? null
          : (lockedPreviewAnchor ?? this.lockedPreviewAnchor),
      viewportSize: viewportSize ?? this.viewportSize,
      contentInsets: contentInsets ?? this.contentInsets,
    );
  }
}

Future<BookManifest> _decodeManifestInIsolate(String rawJson) =>
    Isolate.run(() => BookManifest.fromJsonString(rawJson));

Future<ChapterDoc> _decodeChapterInIsolate(String rawJson) =>
    Isolate.run(() => ChapterDoc.fromJsonString(rawJson));

final readerControllerProvider = AutoDisposeAsyncNotifierProviderFamily<
    ReaderController, ReaderState, ReaderOpenArgs>(
  ReaderController.new,
);

class ReaderController
    extends AutoDisposeFamilyAsyncNotifier<ReaderState, ReaderOpenArgs> {
  final TextPainterPool painterPool = TextPainterPool(maxPages: 5);
  Timer? _saveDebounceTimer;
  Timer? _prewarmTimer;
  int _generation = 0;

  @override
  Future<ReaderState> build(ReaderOpenArgs arg) async {
    ref.onDispose(() {
      _generation++;
      _saveDebounceTimer?.cancel();
      _prewarmTimer?.cancel();
      painterPool.clear();
    });

    final docsDir = await getApplicationDocumentsDirectory();
    final bookDir = p.join(docsDir.path, 'books', arg.bookId);
    final manifestJson =
        await File(p.join(bookDir, 'manifest.json')).readAsString();
    final manifest = await _decodeManifestInIsolate(manifestJson);

    ReadingAnchor startAnchor = arg.initialAnchor ??
        const ReadingAnchor(chapterIndex: 0, blockId: 0, utf16Offset: 0);
    if (arg.initialAnchor == null) {
      final stored = await rust_lib.getReadingAnchor(bookId: arg.bookId);
      if (stored != null) {
        startAnchor = ReadingAnchor(
          chapterIndex: stored.chapterIndex,
          blockId: stored.blockId,
          utf16Offset: stored.utf16Offset,
        );
      }
    }

    final maxChapter = math.max(0, manifest.chapters.length - 1);
    final targetChapter = startAnchor.chapterIndex.clamp(0, maxChapter);
    if (targetChapter != startAnchor.chapterIndex) {
      startAnchor = ReadingAnchor(
        chapterIndex: targetChapter,
        blockId: 0,
        utf16Offset: 0,
      );
    }

    final typography = ref.read(typographyProvider);
    final viewportSize = arg.initialViewportSize;
    final contentInsets = arg.initialContentInsets;
    final currentEntry = await _loadAndPaginateChapter(
      bookId: arg.bookId,
      bookDir: bookDir,
      manifest: manifest,
      chapterIndex: targetChapter,
      typography: typography,
      viewportSize: viewportSize,
      contentInsets: contentInsets,
      generation: _generation,
    );

    final initialPageIdx = findPageForAnchor(currentEntry.pages, startAnchor);
    final virtualPages = _flattenWindow(null, currentEntry, null);
    if (initialPageIdx < virtualPages.length) {
      painterPool.warmPage(virtualPages[initialPageIdx].slice);
    }

    _schedulePrewarmAdjacent(targetChapter);

    return ReaderState(
      manifest: manifest,
      bookDir: bookDir,
      currentChapterIndex: targetChapter,
      prevChapter: null,
      currentChapter: currentEntry,
      nextChapter: null,
      virtualPages: virtualPages,
      currentVirtualIndex: initialPageIdx,
      currentAnchor: startAnchor,
      committedTypography: typography,
      livePreviewTypography: typography,
      isScrubbingTypography: false,
      lockedPreviewAnchor: null,
      viewportSize: viewportSize,
      contentInsets: contentInsets,
    );
  }

  /// Handles `PageView.onPageChanged` settlement, debouncing position saves by
  /// 400ms and rebasing the 3-chapter rolling window on chapter cross-overs.
  /// Returns a rebased virtual page index if the window shifted `prevChapter`.
  Future<int?> onVirtualPageSettled(int virtualIndex) async {
    final current = state.valueOrNull;
    if (current == null ||
        virtualIndex < 0 ||
        virtualIndex >= current.virtualPages.length) {
      return null;
    }

    final refPage = current.virtualPages[virtualIndex];
    final slice = refPage.slice;
    painterPool.warmPage(slice);

    final newAnchor = slice.firstAnchor;
    final settledChapter = slice.chapterIndex;

    if (settledChapter == current.currentChapterIndex) {
      final updated = current.copyWith(
        currentVirtualIndex: virtualIndex,
        currentAnchor: newAnchor,
      );
      state = AsyncData(updated);
      _scheduleSaveReadingPosition(updated);
      return null;
    }

    // Crossed a chapter boundary: rebase the 3-chapter window around settledChapter.
    final movingForward = settledChapter > current.currentChapterIndex;
    ChapterWindowEntry? nextPrev;
    late final ChapterWindowEntry newCurrent;
    ChapterWindowEntry? nextNext;

    if (movingForward &&
        current.nextChapter != null &&
        current.nextChapter!.chapter.chapterIndex == settledChapter) {
      nextPrev = current.currentChapter;
      newCurrent = current.nextChapter!;
      nextNext = null;
    } else if (!movingForward &&
        current.prevChapter != null &&
        current.prevChapter!.chapter.chapterIndex == settledChapter) {
      nextPrev = null;
      newCurrent = current.prevChapter!;
      nextNext = current.currentChapter;
    } else {
      newCurrent = await _loadAndPaginateChapter(
        bookId: current.manifest.bookId,
        bookDir: current.bookDir,
        manifest: current.manifest,
        chapterIndex: settledChapter,
        typography: current.committedTypography,
        viewportSize: current.viewportSize,
        contentInsets: current.contentInsets,
        generation: _generation,
      );
    }

    final rebasedPages = _flattenWindow(nextPrev, newCurrent, nextNext);
    final localPage = slice.pageIndex
        .clamp(0, math.max(0, newCurrent.pages.length - 1))
        .toInt();
    final rebasedVirtualIdx = (nextPrev?.pages.length ?? 0) + localPage;

    final updated = current.copyWith(
      currentChapterIndex: settledChapter,
      prevChapter: nextPrev,
      clearPrev: nextPrev == null,
      currentChapter: newCurrent,
      nextChapter: nextNext,
      clearNext: nextNext == null,
      virtualPages: rebasedPages,
      currentVirtualIndex: rebasedVirtualIdx,
      currentAnchor: newAnchor,
    );
    state = AsyncData(updated);
    _scheduleSaveReadingPosition(updated);
    _schedulePrewarmAdjacent(settledChapter);

    return rebasedVirtualIdx != virtualIndex ? rebasedVirtualIdx : null;
  }

  /// Jumps directly to an immutable [ReadingAnchor] (from TOC or FTS search),
  /// returning the resolved virtual page index for the attached `PageController`.
  Future<int> jumpToAnchor(ReadingAnchor target) async {
    final current = state.valueOrNull;
    if (current == null) return 0;

    final maxChapter = math.max(0, current.manifest.chapters.length - 1);
    final chapterIdx = target.chapterIndex.clamp(0, maxChapter);

    if (chapterIdx == current.currentChapterIndex) {
      final localIdx = findPageForAnchor(current.currentChapter.pages, target);
      final virtualIdx = (current.prevChapter?.pages.length ?? 0) + localIdx;
      final updated = current.copyWith(
        currentVirtualIndex: virtualIdx,
        currentAnchor: target,
      );
      state = AsyncData(updated);
      _scheduleSaveReadingPosition(updated);
      return virtualIdx;
    }

    final gen = ++_generation;
    _prewarmTimer?.cancel();

    final entry = await _loadAndPaginateChapter(
      bookId: current.manifest.bookId,
      bookDir: current.bookDir,
      manifest: current.manifest,
      chapterIndex: chapterIdx,
      typography: current.committedTypography,
      viewportSize: current.viewportSize,
      contentInsets: current.contentInsets,
      generation: gen,
    );
    if (gen != _generation) return current.currentVirtualIndex;

    final localIdx = findPageForAnchor(entry.pages, target);
    final virtualPages = _flattenWindow(null, entry, null);
    final updated = current.copyWith(
      currentChapterIndex: chapterIdx,
      clearPrev: true,
      currentChapter: entry,
      clearNext: true,
      virtualPages: virtualPages,
      currentVirtualIndex: localIdx,
      currentAnchor: target,
    );
    state = AsyncData(updated);
    _scheduleSaveReadingPosition(updated);
    _schedulePrewarmAdjacent(chapterIdx);
    return localIdx;
  }

  /// Locks the user's current anchor before scrubbing typography sliders.
  void beginTypographyScrub() {
    final current = state.valueOrNull;
    if (current == null || current.isScrubbingTypography) return;
    state = AsyncData(
      current.copyWith(
        isScrubbingTypography: true,
        lockedPreviewAnchor: current.currentAnchor,
      ),
    );
  }

  /// Fast-path 120fps live slider feedback: updates the preview state and
  /// theme palette immediately without running full-chapter repagination.
  void updateLiveTypographyPreview(TypographySettings next) {
    final current = state.valueOrNull;
    if (current == null) return;

    ref.read(typographyProvider.notifier).update(next);
    final layoutChanged = current.committedTypography.requiresRepagination(next);
    if (!layoutChanged) {
      state = AsyncData(
        current.copyWith(
          committedTypography: next,
          livePreviewTypography: next,
        ),
      );
      return;
    }

    state = AsyncData(
      current.copyWith(
        livePreviewTypography: next,
        isScrubbingTypography: true,
        lockedPreviewAnchor:
            current.lockedPreviewAnchor ?? current.currentAnchor,
      ),
    );
  }

  /// Commits released typography settings, repaginating on the UI isolate in
  /// 2.5ms chunks when layout metrics changed and returning the new page index.
  Future<int?> commitTypography(TypographySettings next) async {
    ref.read(typographyProvider.notifier).update(next);
    final current = state.valueOrNull;
    if (current == null) return null;

    final layoutChanged = current.committedTypography.requiresRepagination(next);
    final anchor = current.lockedPreviewAnchor ?? current.currentAnchor;

    if (!layoutChanged) {
      painterPool.evictChapter(current.currentChapterIndex);
      if (current.prevChapter != null) {
        painterPool.evictChapter(current.prevChapter!.chapter.chapterIndex);
      }
      if (current.nextChapter != null) {
        painterPool.evictChapter(current.nextChapter!.chapter.chapterIndex);
      }
      painterPool.registerChapter(
        current.currentChapter.chapter,
        next,
        current.viewportSize.width,
      );
      if (current.currentPageRef != null) {
        painterPool.warmPage(current.currentPageRef!.slice);
      }
      state = AsyncData(
        current.copyWith(
          committedTypography: next,
          livePreviewTypography: next,
          isScrubbingTypography: false,
          clearLockedAnchor: true,
        ),
      );
      return null;
    }

    final gen = ++_generation;
    _prewarmTimer?.cancel();
    painterPool.clear();

    final repaginated = await _paginateChapter(
      chapter: current.currentChapter.chapter,
      rawAnnotations: current.currentChapter.rawAnnotations,
      highlights: current.currentChapter.highlights,
      typography: next,
      viewportSize: current.viewportSize,
      contentInsets: current.contentInsets,
      generation: gen,
    );
    if (gen != _generation) return null;

    final targetIdx = findPageForAnchor(repaginated.pages, anchor);
    final flattened = _flattenWindow(null, repaginated, null);
    if (targetIdx < flattened.length) {
      painterPool.warmPage(flattened[targetIdx].slice);
    }

    state = AsyncData(
      current.copyWith(
        clearPrev: true,
        currentChapter: repaginated,
        clearNext: true,
        virtualPages: flattened,
        currentVirtualIndex: targetIdx,
        currentAnchor: anchor,
        committedTypography: next,
        livePreviewTypography: next,
        isScrubbingTypography: false,
        clearLockedAnchor: true,
      ),
    );
    _schedulePrewarmAdjacent(current.currentChapterIndex);
    return targetIdx;
  }

  /// Handles viewport size or safe-area inset changes cleanly.
  Future<int?> updateViewportSize(Size size, [EdgeInsets? insets]) async {
    final current = state.valueOrNull;
    if (current == null || size.width <= 0 || size.height <= 0) return null;
    final nextInsets = insets ?? current.contentInsets;
    final sizeSame = (current.viewportSize.width - size.width).abs() < 1.0 &&
        (current.viewportSize.height - size.height).abs() < 1.0;
    final insetsSame =
        (current.contentInsets.top - nextInsets.top).abs() < 1.0 &&
            (current.contentInsets.bottom - nextInsets.bottom).abs() < 1.0;
    if (sizeSame && insetsSame) {
      return null;
    }

    final gen = ++_generation;
    _prewarmTimer?.cancel();
    painterPool.clear();

    final repaginated = await _paginateChapter(
      chapter: current.currentChapter.chapter,
      rawAnnotations: current.currentChapter.rawAnnotations,
      highlights: current.currentChapter.highlights,
      typography: current.committedTypography,
      viewportSize: size,
      contentInsets: nextInsets,
      generation: gen,
    );
    if (gen != _generation) return null;

    final targetIdx =
        findPageForAnchor(repaginated.pages, current.currentAnchor);
    final flattened = _flattenWindow(null, repaginated, null);

    state = AsyncData(
      current.copyWith(
        viewportSize: size,
        contentInsets: nextInsets,
        clearPrev: true,
        currentChapter: repaginated,
        clearNext: true,
        virtualPages: flattened,
        currentVirtualIndex: targetIdx,
      ),
    );
    _schedulePrewarmAdjacent(current.currentChapterIndex);
    return targetIdx;
  }

  Future<int> reloadAfterReflow() async {
    final current = state.valueOrNull;
    if (current == null) return 0;

    final gen = ++_generation;
    _prewarmTimer?.cancel();
    painterPool.clear();

    final manifestJson =
        await File(p.join(current.bookDir, 'manifest.json')).readAsString();
    final freshManifest = await _decodeManifestInIsolate(manifestJson);

    var remappedAnchor = current.currentAnchor;
    try {
      final stored =
          await rust_lib.getReadingAnchor(bookId: freshManifest.bookId);
      if (stored != null) {
        remappedAnchor = ReadingAnchor(
          chapterIndex: stored.chapterIndex,
          blockId: stored.blockId,
          utf16Offset: stored.utf16Offset,
        );
      }
    } catch (_) {}

    final maxChapter = math.max(0, freshManifest.chapters.length - 1);
    final targetChapter = remappedAnchor.chapterIndex.clamp(0, maxChapter);
    if (targetChapter != remappedAnchor.chapterIndex) {
      remappedAnchor = ReadingAnchor(
        chapterIndex: targetChapter,
        blockId: 0,
        utf16Offset: 0,
      );
    }

    final entry = await _loadAndPaginateChapter(
      bookId: freshManifest.bookId,
      bookDir: current.bookDir,
      manifest: freshManifest,
      chapterIndex: targetChapter,
      typography: current.committedTypography,
      viewportSize: current.viewportSize,
      contentInsets: current.contentInsets,
      generation: gen,
    );
    if (gen != _generation) return current.currentVirtualIndex;

    final targetIdx = findPageForAnchor(entry.pages, remappedAnchor);
    final virtualPages = _flattenWindow(null, entry, null);
    if (targetIdx < virtualPages.length) {
      painterPool.warmPage(virtualPages[targetIdx].slice);
    }

    state = AsyncData(
      current.copyWith(
        manifest: freshManifest,
        currentChapterIndex: targetChapter,
        clearPrev: true,
        currentChapter: entry,
        clearNext: true,
        virtualPages: virtualPages,
        currentVirtualIndex: targetIdx,
        currentAnchor: remappedAnchor,
      ),
    );
    _schedulePrewarmAdjacent(targetChapter);
    return targetIdx;
  }

  Future<void> reloadCurrentChapterHighlights() async {
    final current = state.valueOrNull;
    if (current == null) return;
    final raw = await _loadRawAnnotations(
      current.manifest.bookId,
      current.currentChapterIndex,
    );
    final highlights = _expandHighlights(
      current.currentChapter.chapter,
      raw,
      current.committedTypography.palette.isDark,
    );
    final updatedCurrent = current.currentChapter.copyWith(
      rawAnnotations: raw,
      highlights: highlights,
    );
    final flattened = _flattenWindow(
      current.prevChapter,
      updatedCurrent,
      current.nextChapter,
    );
    state = AsyncData(
      current.copyWith(
        currentChapter: updatedCurrent,
        virtualPages: flattened,
      ),
    );
  }

  /// Saves or updates a highlight (including optional Markdown note) with
  /// immediate 1-frame in-memory state update and Rust SQLite persistence.
  Future<void> saveHighlightAnnotation({
    required ActiveTextSelection selection,
    required HighlightColorToken color,
    String? noteMarkdown,
  }) async {
    final current = state.valueOrNull;
    if (current == null) return;
    final norm = selection.normalized;
    final payload = SelectionResolver.extractPayload(
      selection: norm,
      chapter: current.currentChapter.chapter,
    );
    if (payload.quotedText.isEmpty) return;

    final nowMs = DateTime.now().millisecondsSinceEpoch;
    final annotationId = norm.existingAnnotationId ??
        'hl_${current.currentChapterIndex}_${norm.start.blockId}_${norm.start.utf16Offset}_$nowMs';

    final newStored = StoredHighlight(
      annotationId: annotationId,
      bookId: current.manifest.bookId,
      kind: AnnotationKind.highlight,
      chapterIndex: current.currentChapterIndex,
      startBlockId: norm.start.blockId,
      startUtf16: norm.start.utf16Offset,
      endBlockId: norm.end.blockId,
      endUtf16: norm.end.utf16Offset,
      quotedText: payload.quotedText,
      noteMarkdown: noteMarkdown,
      colorToken: color.token,
      sourceAnchorsJson: payload.sourceAnchorsJson,
      createdAtMs: PlatformInt64Util.from(nowMs),
      updatedAtHlc: '',
    );

    final updatedRaw = [
      for (final existing in current.currentChapter.rawAnnotations)
        if (existing.annotationId != annotationId) existing,
      newStored,
    ];
    final updatedHighlights = _expandHighlights(
      current.currentChapter.chapter,
      updatedRaw,
      current.committedTypography.palette.isDark,
    );
    final updatedCurrent = current.currentChapter.copyWith(
      rawAnnotations: updatedRaw,
      highlights: updatedHighlights,
    );
    state = AsyncData(
      current.copyWith(
        currentChapter: updatedCurrent,
        virtualPages: _flattenWindow(
          current.prevChapter,
          updatedCurrent,
          current.nextChapter,
        ),
      ),
    );

    try {
      await rust_lib.upsertAnnotation(
        input: UpsertAnnotationInput(
          annotationId: annotationId,
          bookId: current.manifest.bookId,
          kind: AnnotationKind.highlight,
          chapterIndex: current.currentChapterIndex,
          startBlockId: norm.start.blockId,
          startUtf16: norm.start.utf16Offset,
          endBlockId: norm.end.blockId,
          endUtf16: norm.end.utf16Offset,
          quotedText: payload.quotedText,
          noteMarkdown: noteMarkdown,
          colorToken: color.token,
          sourceAnchorsJson: payload.sourceAnchorsJson,
          createdAtMs: PlatformInt64Util.from(nowMs),
        ),
      );
    } catch (_) {
      // Non-fatal in disconnected environments.
    }
  }

  /// Deletes an existing highlight immediately from memory and tombstones it in SQLite.
  Future<void> deleteHighlightAnnotation(String annotationId) async {
    final current = state.valueOrNull;
    if (current == null) return;

    final updatedRaw = current.currentChapter.rawAnnotations
        .where((h) => h.annotationId != annotationId)
        .toList(growable: false);
    final updatedHighlights = _expandHighlights(
      current.currentChapter.chapter,
      updatedRaw,
      current.committedTypography.palette.isDark,
    );
    final updatedCurrent = current.currentChapter.copyWith(
      rawAnnotations: updatedRaw,
      highlights: updatedHighlights,
    );
    state = AsyncData(
      current.copyWith(
        currentChapter: updatedCurrent,
        virtualPages: _flattenWindow(
          current.prevChapter,
          updatedCurrent,
          current.nextChapter,
        ),
      ),
    );

    try {
      await rust_lib.deleteAnnotationTombstone(annotationId: annotationId);
    } catch (_) {
      // Non-fatal in disconnected environments.
    }
  }

  void _schedulePrewarmAdjacent(int anchorChapter) {
    _prewarmTimer?.cancel();
    _prewarmTimer = Timer(const Duration(milliseconds: 350), () {
      _prewarmAdjacent(anchorChapter, _generation);
    });
  }

  Future<void> _prewarmAdjacent(int anchorChapter, int gen) async {
    final current = state.valueOrNull;
    if (current == null ||
        gen != _generation ||
        current.currentChapterIndex != anchorChapter) {
      return;
    }

    final totalChapters = current.manifest.chapters.length;
    var updated = current;

    if (anchorChapter - 1 >= 0 && updated.prevChapter == null) {
      final prevEntry = await _loadAndPaginateChapter(
        bookId: updated.manifest.bookId,
        bookDir: updated.bookDir,
        manifest: updated.manifest,
        chapterIndex: anchorChapter - 1,
        typography: updated.committedTypography,
        viewportSize: updated.viewportSize,
        contentInsets: updated.contentInsets,
        generation: gen,
      );
      if (gen != _generation) return;
      final latest = state.valueOrNull;
      if (latest == null || latest.currentChapterIndex != anchorChapter) return;
      final delta = prevEntry.pages.length;
      updated = latest.copyWith(
        prevChapter: prevEntry,
        virtualPages: _flattenWindow(
          prevEntry,
          latest.currentChapter,
          latest.nextChapter,
        ),
        currentVirtualIndex: latest.currentVirtualIndex + delta,
      );
      state = AsyncData(updated);
    }

    if (anchorChapter + 1 < totalChapters && updated.nextChapter == null) {
      final nextEntry = await _loadAndPaginateChapter(
        bookId: updated.manifest.bookId,
        bookDir: updated.bookDir,
        manifest: updated.manifest,
        chapterIndex: anchorChapter + 1,
        typography: updated.committedTypography,
        viewportSize: updated.viewportSize,
        contentInsets: updated.contentInsets,
        generation: gen,
      );
      if (gen != _generation) return;
      final latest = state.valueOrNull;
      if (latest == null || latest.currentChapterIndex != anchorChapter) return;
      updated = latest.copyWith(
        nextChapter: nextEntry,
        virtualPages: _flattenWindow(
          latest.prevChapter,
          latest.currentChapter,
          nextEntry,
        ),
      );
      state = AsyncData(updated);
    }
  }

  void _scheduleSaveReadingPosition(ReaderState snapshot) {
    _saveDebounceTimer?.cancel();
    _saveDebounceTimer = Timer(const Duration(milliseconds: 400), () async {
      try {
        await rust_lib.saveReadingPosition(
          bookId: snapshot.manifest.bookId,
          chapterIndex: snapshot.currentAnchor.chapterIndex,
          blockId: snapshot.currentAnchor.blockId,
          utf16Offset: snapshot.currentAnchor.utf16Offset,
          progressRatio: snapshot.bookProgressRatio,
          sourceAnchorJson: null,
        );
      } catch (_) {
        // Non-fatal in disconnected tests.
      }
    });
  }

  Future<ChapterWindowEntry> _loadAndPaginateChapter({
    required String bookId,
    required String bookDir,
    required BookManifest manifest,
    required int chapterIndex,
    required TypographySettings typography,
    required Size viewportSize,
    EdgeInsets contentInsets = const EdgeInsets.fromLTRB(0, 64, 0, 88),
    required int generation,
  }) async {
    final relPath = chapterIndex < manifest.chapters.length
        ? manifest.chapters[chapterIndex].fileName
        : 'chapters/ch_${(chapterIndex + 1).toString().padLeft(4, '0')}.json';
    final chapterPath =
        relPath.startsWith('chapters/') || relPath.startsWith('chapters\\')
            ? p.join(bookDir, relPath)
            : p.join(bookDir, 'chapters', relPath);
    final rawJson = await File(chapterPath).readAsString();
    final chapter = await _decodeChapterInIsolate(rawJson);
    final raw = await _loadRawAnnotations(bookId, chapterIndex);
    final highlights = _expandHighlights(
      chapter,
      raw,
      typography.palette.isDark,
    );

    return _paginateChapter(
      chapter: chapter,
      rawAnnotations: raw,
      highlights: highlights,
      typography: typography,
      viewportSize: viewportSize,
      contentInsets: contentInsets,
      generation: generation,
    );
  }

  Future<ChapterWindowEntry> _paginateChapter({
    required ChapterDoc chapter,
    required List<StoredHighlight> rawAnnotations,
    required List<HighlightRange> highlights,
    required TypographySettings typography,
    required Size viewportSize,
    EdgeInsets contentInsets = const EdgeInsets.fromLTRB(0, 64, 0, 88),
    required int generation,
  }) async {
    final paginator = ChapterPaginator(
      settings: typography,
      viewportWidth: viewportSize.width,
      viewportHeight: viewportSize.height,
      topPadding: contentInsets.top,
      bottomPadding: contentInsets.bottom,
      painterPool: painterPool,
    );
    var latestPages = const <PageSlice>[];
    await for (final batch in paginator.paginateIncremental(chapter)) {
      if (generation != _generation) break;
      latestPages = batch;
    }

    return ChapterWindowEntry(
      chapter: chapter,
      pages: latestPages,
      rawAnnotations: rawAnnotations,
      highlights: highlights,
      isComplete: true,
    );
  }

  Future<List<StoredHighlight>> _loadRawAnnotations(
    String bookId,
    int chapterIndex,
  ) async {
    try {
      return await rust_lib.listChapterAnnotations(
        bookId: bookId,
        chapterIndex: chapterIndex,
      );
    } catch (_) {
      return const [];
    }
  }

  List<HighlightRange> _expandHighlights(
    ChapterDoc chapter,
    List<StoredHighlight> rawRows,
    bool isDark,
  ) {
    final ranges = <HighlightRange>[];
    for (final h in rawRows) {
      final color = HighlightColorToken.fromToken(h.colorToken).swatch(isDark);
      for (final b in chapter.blocks) {
        if (b.id < h.startBlockId || b.id > h.endBlockId) continue;
        final textLen = switch (b) {
          HeadingBlock(:final text) => text.length,
          ParagraphBlock(:final text) => text.length,
          BlockquoteBlock(:final text) => text.length,
          CodeBlock(:final text) => text.length,
          _ => 0,
        };
        if (textLen == 0) continue;
        final s = (b.id == h.startBlockId ? h.startUtf16 : 0).clamp(0, textLen);
        final e = (b.id == h.endBlockId ? h.endUtf16 : textLen).clamp(s, textLen);
        if (e > s) {
          ranges.add(
            HighlightRange(
              annotationId: h.annotationId,
              blockId: b.id,
              startUtf16: s,
              endUtf16: e,
              color: color,
            ),
          );
        }
      }
    }
    return ranges;
  }

  static List<VirtualPageRef> _flattenWindow(
    ChapterWindowEntry? prev,
    ChapterWindowEntry current,
    ChapterWindowEntry? next,
  ) {
    return <VirtualPageRef>[
      if (prev != null)
        for (final s in prev.pages) VirtualPageRef(entry: prev, slice: s),
      for (final s in current.pages) VirtualPageRef(entry: current, slice: s),
      if (next != null)
        for (final s in next.pages) VirtualPageRef(entry: next, slice: s),
    ];
  }
}
