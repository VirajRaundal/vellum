import 'dart:io';
import 'dart:math' as math;
import 'dart:ui';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/library/widgets/global_search_sheet.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/pagination/paginator.dart';
import 'package:vellum/src/features/reader/physics/vellum_page_physics.dart';
import 'package:vellum/src/features/reader/selection/selection_resolver.dart';
import 'package:vellum/src/features/reader/selection/selection_toolbar.dart';
import 'package:vellum/src/features/reader/selection/text_selection_overlay.dart';
import 'package:vellum/src/features/reader/state/reader_controller.dart';
import 'package:vellum/src/features/reader/widgets/offline_dictionary_sheet.dart';
import 'package:vellum/src/features/reader/widgets/reader_gesture_layer.dart';
import 'package:vellum/src/features/reader/widgets/typography_sheet.dart';
import 'package:vellum/src/features/reader/widgets/vellum_page_painter.dart';
import 'package:vellum/src/features/reader/widgets/xray_source_peek_overlay.dart';
import 'package:vellum/src/features/reflow_studio/models/reflow_config_dto.dart';
import 'package:vellum/src/features/reflow_studio/reflow_studio_screen.dart';
import 'package:wakelock_plus/wakelock_plus.dart';

class VellumReaderScreen extends ConsumerStatefulWidget {
  final String bookId;
  final ReadingAnchor? initialAnchor;
  final VoidCallback? onOpenToc;
  final VoidCallback? onOpenSearch;
  final void Function(ReaderState state, Offset midpoint)? onOpenXRayPeek;

  const VellumReaderScreen({
    super.key,
    required this.bookId,
    this.initialAnchor,
    this.onOpenToc,
    this.onOpenSearch,
    this.onOpenXRayPeek,
  });

  @override
  ConsumerState<VellumReaderScreen> createState() => _VellumReaderScreenState();
}

class _VellumReaderScreenState extends ConsumerState<VellumReaderScreen> {
  late ReaderOpenArgs _openArgs;
  PageController? _pageController;
  bool _hudVisible = false;
  bool _initializedOpenArgs = false;
  ActiveTextSelection? _activeSelection;

  static const double _minTopReadingMargin = 56.0;
  static const double _minBottomNavReserve = 48.0;
  static const double _footerContentClearance = 40.0;

  EdgeInsets _computeReaderInsets(BuildContext context) {
    final viewPad = MediaQuery.viewPaddingOf(context);
    final topMargin = math.max(_minTopReadingMargin, viewPad.top + 18.0);
    final bottomFooterBase =
        math.max(_minBottomNavReserve, viewPad.bottom + 8.0);
    return EdgeInsets.fromLTRB(
      0,
      topMargin,
      0,
      bottomFooterBase + _footerContentClearance,
    );
  }

  @override
  void initState() {
    super.initState();
    SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    try {
      WakelockPlus.enable();
    } catch (_) {
      // Ignore in test environments without platform channels.
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (!_initializedOpenArgs) {
      final size = MediaQuery.sizeOf(context);
      _openArgs = ReaderOpenArgs(
        bookId: widget.bookId,
        initialAnchor: widget.initialAnchor,
        initialViewportSize: size,
        initialContentInsets: _computeReaderInsets(context),
      );
      _initializedOpenArgs = true;
    }
  }

  @override
  void dispose() {
    _pageController?.dispose();
    SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    try {
      WakelockPlus.disable();
    } catch (_) {
      // Ignore in test environments without platform channels.
    }
    super.dispose();
  }

  PageController _ensurePageController(int initialPage) {
    return _pageController ??= PageController(initialPage: initialPage);
  }

  void _syncPageController(int targetIndex) {
    final controller = _pageController;
    if (controller == null || !controller.hasClients) return;
    final currentPage = controller.page?.round();
    if (currentPage != targetIndex) {
      controller.jumpToPage(targetIndex);
    }
  }

  void _navigateRelative(int delta, ReaderState state) {
    final controller = _pageController;
    if (controller == null || !controller.hasClients) return;
    final target = (state.currentVirtualIndex + delta)
        .clamp(0, state.virtualPages.length - 1);
    if (target == state.currentVirtualIndex) return;
    if (_hudVisible) {
      setState(() => _hudVisible = false);
    }
    if (state.committedTypography.turnMode == PageTurnMode.instant) {
      controller.jumpToPage(target);
    } else {
      controller.animateToPage(
        target,
        duration: const Duration(milliseconds: 240),
        curve: Curves.easeOutCubic,
      );
    }
  }

  bool _handleContentHitTest(Offset localPosition, ReaderState state) {
    if (_activeSelection != null) {
      setState(() => _activeSelection = null);
      return true;
    }

    final pageRef = state.currentPageRef;
    if (pageRef == null) return false;
    final controller = ref.read(readerControllerProvider(_openArgs).notifier);
    final hit = hitTestPageSlice(
      slice: pageRef.slice,
      chapter: pageRef.entry.chapter,
      painterPool: controller.painterPool,
      localPosition: localPosition,
      viewportWidth: state.viewportSize.width,
    );
    if (hit == null) return false;

    if (hit.footnoteId != null) {
      final payload = pageRef.entry.chapter.footnotes[hit.footnoteId!];
      if (payload != null) {
        _showFootnotePopover(payload, state.committedTypography.palette);
        return true;
      }
    }

    // Reopen highlight toolbar when tapping an existing saved highlight.
    final tapPoint = SelectionPoint(
      blockId: hit.blockId,
      utf16Offset: hit.utf16Offset,
    );
    for (final hl in pageRef.entry.rawAnnotations) {
      final start = SelectionPoint(
        blockId: hl.startBlockId,
        utf16Offset: hl.startUtf16,
      );
      final end = SelectionPoint(
        blockId: hl.endBlockId,
        utf16Offset: hl.endUtf16,
      );
      if (tapPoint.compareTo(start) >= 0 && tapPoint.compareTo(end) <= 0) {
        setState(() {
          _activeSelection = ActiveTextSelection(
            start: start,
            end: end,
            existingAnnotationId: hl.annotationId,
            colorToken: HighlightColorToken.fromToken(hl.colorToken),
            existingNoteMarkdown: hl.noteMarkdown,
          );
        });
        return true;
      }
    }

    return false;
  }

  void _handleLongPressWord(Offset localPosition, ReaderState state) {
    final pageRef = state.currentPageRef;
    if (pageRef == null) return;
    final controller = ref.read(readerControllerProvider(_openArgs).notifier);
    final wordSelection = SelectionResolver.selectWordAtOffset(
      slice: pageRef.slice,
      chapter: pageRef.entry.chapter,
      painterPool: controller.painterPool,
      localPosition: localPosition,
      viewportWidth: state.viewportSize.width,
    );
    if (wordSelection == null) return;

    HapticFeedback.mediumImpact();
    setState(() {
      _hudVisible = false;
      _activeSelection = wordSelection;
    });
  }

  Future<void> _openXRayPeek(
    ReaderState state, {
    Offset? tapPosition,
    ActiveTextSelection? selection,
  }) async {
    if (widget.onOpenXRayPeek != null && selection == null) {
      widget.onOpenXRayPeek!(
        state,
        tapPosition ?? Offset(state.viewportSize.width * 0.5, state.viewportSize.height * 0.5),
      );
      return;
    }

    final pageRef = state.currentPageRef;
    final chapter = pageRef?.entry.chapter ?? state.currentChapter.chapter;
    var anchors = <SourceAnchorDto>[];

    if (selection != null) {
      anchors = SelectionResolver.extractPayload(
        selection: selection,
        chapter: chapter,
      ).sourceAnchors;
    } else if (pageRef != null) {
      if (tapPosition != null) {
        final controller = ref.read(readerControllerProvider(_openArgs).notifier);
        final hit = hitTestPageSlice(
          slice: pageRef.slice,
          chapter: chapter,
          painterPool: controller.painterPool,
          localPosition: tapPosition,
          viewportWidth: state.viewportSize.width,
        );
        if (hit != null) {
          for (final b in chapter.blocks) {
            if (b.id == hit.blockId) {
              anchors = b.sourceMap;
              break;
            }
          }
        }
      }
      if (anchors.isEmpty) {
        for (final el in pageRef.slice.elements) {
          for (final b in chapter.blocks) {
            if (b.id == el.blockId && b.sourceMap.isNotEmpty) {
              anchors = b.sourceMap;
              break;
            }
          }
          if (anchors.isNotEmpty) break;
        }
      }
    }

    final fallbackPage = state.currentChapterIndex < state.manifest.chapters.length
        ? state.manifest.chapters[state.currentChapterIndex].startSourcePage
        : 0;
    final initialPage = anchors.isNotEmpty ? anchors.first.page : fallbackPage;

    await showXRaySourcePeekOverlay(
      context: context,
      pdfPath: p.join(state.bookDir, 'source.pdf'),
      initialPageIndex: initialPage,
      totalPages: state.manifest.totalSourcePages,
      highlightAnchors: anchors,
      palette: state.committedTypography.palette,
    );
  }

  Future<void> _openInBookSearch(ReaderState state) async {
    if (widget.onOpenSearch != null) {
      widget.onOpenSearch!();
      return;
    }
    await showGlobalSearchSheet(
      context: context,
      bookIdFilter: state.manifest.bookId,
      bookTitle: state.manifest.title,
      palette: state.committedTypography.palette,
      onSelectHit: (_, anchor) async {
        final idx = await ref
            .read(readerControllerProvider(_openArgs).notifier)
            .jumpToAnchor(anchor);
        if (mounted) {
          setState(() => _hudVisible = false);
          _syncPageController(idx);
        }
      },
    );
  }

  Future<void> _openTocSheet(ReaderState state) async {
    if (widget.onOpenToc != null) {
      widget.onOpenToc!();
      return;
    }
    final palette = state.committedTypography.palette;
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: palette.hudSurface,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(22)),
      ),
      builder: (ctx) => SafeArea(
        child: SizedBox(
          height: MediaQuery.sizeOf(ctx).height * 0.68,
          child: ListView(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 24),
            children: [
              Text(
                'Table of Contents',
                style: TextStyle(
                  color: palette.foreground,
                  fontSize: 18,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 10),
              for (final ch in state.manifest.chapters)
                ListTile(
                  dense: true,
                  title: Text(
                    ch.title,
                    style: TextStyle(
                      color: ch.chapterIndex == state.currentChapterIndex
                          ? palette.accent
                          : palette.foreground,
                      fontWeight: ch.chapterIndex == state.currentChapterIndex
                          ? FontWeight.w700
                          : FontWeight.w500,
                    ),
                  ),
                  trailing: Text(
                    'p. ${ch.startSourcePage + 1}',
                    style: TextStyle(
                      color: palette.mutedForeground,
                      fontSize: 12,
                    ),
                  ),
                  onTap: () async {
                    Navigator.of(ctx).pop();
                    final idx = await ref
                        .read(readerControllerProvider(_openArgs).notifier)
                        .jumpToAnchor(
                          ReadingAnchor(
                            chapterIndex: ch.chapterIndex,
                            blockId: 0,
                          ),
                        );
                    if (mounted) {
                      setState(() => _hudVisible = false);
                      _syncPageController(idx);
                    }
                  },
                ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _openReflowStudio(ReaderState state) async {
    final result = await Navigator.of(context).push<ReflowStudioResult>(
      MaterialPageRoute<ReflowStudioResult>(
        builder: (_) => ReflowStudioScreen(
          bookId: state.manifest.bookId,
          booksRootDir: p.dirname(state.bookDir),
          pdfPath: p.join(state.bookDir, 'source.pdf'),
          totalSourcePages: state.manifest.totalSourcePages,
          initialConfig: ReflowConfigDto.fromJson(state.manifest.reflowConfig),
          palette: state.committedTypography.palette,
        ),
      ),
    );
    if (result == null || !mounted) return;
    final newIdx = await ref
        .read(readerControllerProvider(_openArgs).notifier)
        .reloadAfterReflow();
    if (!mounted) return;
    _syncPageController(newIdx);
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(
          'Re-reflowed (rev ${result.newRevision}) in ${result.elapsedMs}ms',
        ),
      ),
    );
  }

  Future<void> _showFootnotePopover(
    FootnotePayloadDto footnote,
    VellumThemePalette palette,
  ) {
    return showModalBottomSheet<void>(
      context: context,
      backgroundColor: palette.hudSurface,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      builder: (ctx) => SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(20, 16, 20, 24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 4,
                    ),
                    decoration: BoxDecoration(
                      color: palette.footnotePill,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Text(
                      'Note ${footnote.marker}',
                      style: TextStyle(
                        color: palette.accent,
                        fontWeight: FontWeight.w700,
                        fontSize: 12,
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Text(
                    'Source p. ${footnote.sourcePage + 1}',
                    style: TextStyle(
                      color: palette.mutedForeground,
                      fontSize: 12,
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              Text(
                footnote.text,
                style: TextStyle(
                  color: palette.foreground,
                  fontSize: 15,
                  height: 1.5,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _openTypographySheet(ReaderState state) async {
    final notifier = ref.read(readerControllerProvider(_openArgs).notifier);
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: Colors.transparent,
      barrierColor: Colors.black.withValues(alpha: 0.12),
      isScrollControlled: true,
      builder: (_) => VellumTypographySheet(
        initialSettings: state.committedTypography,
        onDragStart: notifier.beginTypographyScrub,
        onLiveChanged: notifier.updateLiveTypographyPreview,
        onCommitted: (next) async {
          final targetIdx = await notifier.commitTypography(next);
          if (targetIdx != null && mounted) {
            _syncPageController(targetIdx);
          }
        },
      ),
    );

    // Ensure scrub overlay clears if sheet dismissed mid-drag.
    final latest = ref.read(readerControllerProvider(_openArgs)).valueOrNull;
    if (latest != null && latest.isScrubbingTypography) {
      final targetIdx =
          await notifier.commitTypography(latest.livePreviewTypography);
      if (targetIdx != null && mounted) {
        _syncPageController(targetIdx);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final asyncState = ref.watch(readerControllerProvider(_openArgs));
    final themePalette = ref.watch(typographyProvider).palette;

    return Scaffold(
      backgroundColor: themePalette.background,
      body: LayoutBuilder(
        builder: (context, constraints) {
          final size = Size(constraints.maxWidth, constraints.maxHeight);
          return asyncState.when(
            loading: () => Center(
              child: CircularProgressIndicator(color: themePalette.accent),
            ),
            error: (err, _) => Center(
              child: Padding(
                padding: const EdgeInsets.all(24),
                child: Text(
                  'Unable to open book: $err',
                  style: TextStyle(color: themePalette.foreground),
                  textAlign: TextAlign.center,
                ),
              ),
            ),
            data: (state) {
              WidgetsBinding.instance.addPostFrameCallback((_) {
                if (!mounted) return;
                final notifier =
                    ref.read(readerControllerProvider(_openArgs).notifier);
                final latestInsets = _computeReaderInsets(context);
                if ((state.viewportSize.width - size.width).abs() > 1.0 ||
                    (state.viewportSize.height - size.height).abs() > 1.0 ||
                    (state.contentInsets.top - latestInsets.top).abs() > 1.0 ||
                    (state.contentInsets.bottom - latestInsets.bottom).abs() >
                        1.0) {
                  notifier
                      .updateViewportSize(size, latestInsets)
                      .then((rebased) {
                    if (rebased != null && mounted) {
                      _syncPageController(rebased);
                    }
                  });
                }
              });

              final controller =
                  ref.read(readerControllerProvider(_openArgs).notifier);
              final pageController =
                  _ensurePageController(state.currentVirtualIndex);
              final palette = state.livePreviewTypography.palette;

              return Stack(
                children: [
                  ReaderGestureLayer(
                    isHudVisible: _hudVisible,
                    onTryContentHitTest: (pos) =>
                        _handleContentHitTest(pos, state),
                    onToggleHud: () =>
                        setState(() => _hudVisible = !_hudVisible),
                    onPreviousPage: () => _navigateRelative(-1, state),
                    onNextPage: () => _navigateRelative(1, state),
                    onLongPressWord: (pos) =>
                        _handleLongPressWord(pos, state),
                    onXRaySourcePeek: (midpoint) =>
                        _openXRayPeek(state, tapPosition: midpoint),
                    child: PageView.builder(
                      controller: pageController,
                      physics: _activeSelection != null
                          ? const NeverScrollableScrollPhysics()
                          : (state.committedTypography.turnMode ==
                                  PageTurnMode.instant
                              ? const ClampingScrollPhysics()
                              : const VellumPagePhysics()),
                      itemCount: state.virtualPages.length,
                      onPageChanged: (index) async {
                        if (_hudVisible && mounted) {
                          setState(() => _hudVisible = false);
                        }
                        final rebased =
                            await controller.onVirtualPageSettled(index);
                        if (rebased != null && mounted) {
                          WidgetsBinding.instance.addPostFrameCallback((_) {
                            if (mounted) _syncPageController(rebased);
                          });
                        }
                      },
                      itemBuilder: (context, index) {
                        final pageRef = state.virtualPages[index];
                        controller.painterPool.warmPage(pageRef.slice);
                        return RepaintBoundary(
                          child: _VellumRenderedPage(
                            pageRef: pageRef,
                            bookDir: state.bookDir,
                            painterPool: controller.painterPool,
                            palette: palette,
                            viewportWidth: size.width,
                          ),
                        );
                      },
                    ),
                  ),

                  // Minimalist reading footer + always-accessible controls toggle button
                  if (!state.isScrubbingTypography && _activeSelection == null)
                    Positioned(
                      left: state.committedTypography.horizontalMargin,
                      right: state.committedTypography.horizontalMargin,
                      bottom: math.max(
                        8.0,
                        state.contentInsets.bottom - _footerContentClearance,
                      ),
                      child: Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                            IgnorePointer(
                              child: Text(
                                '${state.minutesLeftInChapter} min left in chapter',
                                style: TextStyle(
                                  color: palette.mutedForeground,
                                  fontSize: 11,
                                  fontWeight: FontWeight.w500,
                                ),
                              ),
                            ),
                            Tooltip(
                              message: _hudVisible
                                  ? 'Hide controls'
                                  : 'Show controls',
                              child: InkWell(
                                key: const ValueKey('reader_hud_toggle_btn'),
                                onTap: () =>
                                    setState(() => _hudVisible = !_hudVisible),
                                borderRadius: BorderRadius.circular(16),
                                child: Padding(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 6,
                                    vertical: 4,
                                  ),
                                  child: AnimatedContainer(
                                    duration: const Duration(milliseconds: 160),
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 10,
                                      vertical: 3,
                                    ),
                                    decoration: BoxDecoration(
                                      color: _hudVisible
                                          ? palette.accent.withValues(alpha: 0.16)
                                          : palette.hudSurface
                                              .withValues(alpha: 0.72),
                                      borderRadius: BorderRadius.circular(14),
                                      border: Border.all(
                                        color: _hudVisible
                                            ? palette.accent
                                                .withValues(alpha: 0.45)
                                            : palette.mutedForeground
                                                .withValues(alpha: 0.24),
                                      ),
                                    ),
                                    child: Icon(
                                      _hudVisible
                                          ? Icons.close_rounded
                                          : Icons.more_horiz_rounded,
                                      size: 16,
                                      color: _hudVisible
                                          ? palette.accent
                                          : palette.mutedForeground,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                            IgnorePointer(
                              child: Text(
                                '${state.currentChapterPageNumber}/${state.currentChapterTotalPages} · ${(state.bookProgressRatio * 100).round()}%',
                                style: TextStyle(
                                  color: palette.mutedForeground,
                                  fontSize: 11,
                                  fontWeight: FontWeight.w500,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),

                  // 120fps Anchor-Locked live preview during Reflow slider drag
                  if (state.isScrubbingTypography &&
                      state.lockedPreviewAnchor != null)
                    Positioned.fill(
                      child: IgnorePointer(
                        child: AnchorPreviewViewport(
                          chapter: state.currentChapter.chapter,
                          lockedAnchor: state.lockedPreviewAnchor!,
                          settings: state.livePreviewTypography,
                          width: size.width,
                          height: size.height,
                          topPadding: state.contentInsets.top,
                        ),
                      ),
                    ),

                  // Text selection overlay + handles + floating highlight toolbar
                  if (_activeSelection != null && state.currentPageRef != null)
                    Positioned.fill(
                      child: VellumTextSelectionOverlay(
                        selection: _activeSelection!,
                        slice: state.currentPageRef!.slice,
                        chapter: state.currentPageRef!.entry.chapter,
                        painterPool: controller.painterPool,
                        palette: palette,
                        viewportWidth: size.width,
                        viewportHeight: size.height,
                        onSelectionChanged: (next) =>
                            setState(() => _activeSelection = next),
                        onSelectHighlightColor: (color) async {
                          final sel = _activeSelection;
                          if (sel == null) return;
                          await controller.saveHighlightAnnotation(
                            selection: sel,
                            color: color,
                            noteMarkdown: sel.existingNoteMarkdown,
                          );
                          if (mounted) {
                            setState(() => _activeSelection = null);
                          }
                        },
                        onDeleteHighlight: _activeSelection!.isExistingHighlight
                            ? () async {
                                final id = _activeSelection!.existingAnnotationId!;
                                await controller.deleteHighlightAnnotation(id);
                                if (mounted) {
                                  setState(() => _activeSelection = null);
                                }
                              }
                            : null,
                        onOpenNote: () async {
                          final sel = _activeSelection;
                          if (sel == null) return;
                          final payload = SelectionResolver.extractPayload(
                            selection: sel,
                            chapter: state.currentPageRef!.entry.chapter,
                          );
                          final noteResult = await showHighlightNoteSheet(
                            context: context,
                            palette: palette,
                            quotedText: payload.quotedText,
                            initialColor: sel.colorToken,
                            initialNoteMarkdown: sel.existingNoteMarkdown,
                          );
                          if (noteResult == null) return;
                          await controller.saveHighlightAnnotation(
                            selection: sel,
                            color: noteResult.color,
                            noteMarkdown: noteResult.noteMarkdown,
                          );
                          if (mounted) {
                            setState(() => _activeSelection = null);
                          }
                        },
                        onDefineWord: (word) => showOfflineDictionarySheet(
                          context: context,
                          word: word,
                          palette: palette,
                        ),
                        onCopy: () {
                          final sel = _activeSelection;
                          if (sel == null) return;
                          final payload = SelectionResolver.extractPayload(
                            selection: sel,
                            chapter: state.currentPageRef!.entry.chapter,
                          );
                          Clipboard.setData(
                            ClipboardData(text: payload.quotedText),
                          );
                          setState(() => _activeSelection = null);
                        },
                        onSourcePeek: () {
                          final sel = _activeSelection;
                          setState(() => _activeSelection = null);
                          if (sel != null) {
                            _openXRayPeek(state, selection: sel);
                          }
                        },
                        onDismiss: () => setState(() => _activeSelection = null),
                      ),
                    ),

                  // Top & Bottom Floating Glass HUD
                  _FloatingGlassHud(
                    visible: _hudVisible &&
                        !state.isScrubbingTypography &&
                        _activeSelection == null,
                    state: state,
                    palette: palette,
                    onBack: () => Navigator.of(context).maybePop(),
                    onOpenToc: () => _openTocSheet(state),
                    onOpenSearch: () => _openInBookSearch(state),
                    onOpenReflow: () => _openReflowStudio(state),
                    onOpenXRay: () => _openXRayPeek(state),
                    onOpenTypography: () => _openTypographySheet(state),
                  ),
                ],
              );
            },
          );
        },
      ),
    );
  }
}

class _VellumRenderedPage extends StatelessWidget {
  final VirtualPageRef pageRef;
  final String bookDir;
  final TextPainterPool painterPool;
  final VellumThemePalette palette;
  final double viewportWidth;

  const _VellumRenderedPage({
    required this.pageRef,
    required this.bookDir,
    required this.painterPool,
    required this.palette,
    required this.viewportWidth,
  });

  static const ColorFilter _darkInvertFilter = ColorFilter.matrix(<double>[
    -1, 0, 0, 0, 255, //
    0, -1, 0, 0, 255, //
    0, 0, -1, 0, 255, //
    0, 0, 0, 1, 0, //
  ]);

  @override
  Widget build(BuildContext context) {
    final slice = pageRef.slice;
    final visualElements = slice.elements.whereType<VisualBlockSlice>();

    return Container(
      color: palette.background,
      child: Stack(
        fit: StackFit.expand,
        children: [
          CustomPaint(
            painter: VellumPagePainter(
              slice: slice,
              chapter: pageRef.entry.chapter,
              painterPool: painterPool,
              highlights: pageRef.entry.highlights,
              highlightColor: palette.accent,
            ),
          ),
          for (final vis in visualElements)
            Positioned(
              left: vis.insetLeft,
              top: vis.yOffset,
              width: (viewportWidth - vis.insetLeft * 2).clamp(20.0, 2000.0),
              height: vis.height,
              child: _buildVisualWidget(vis.block),
            ),
        ],
      ),
    );
  }

  Widget _buildVisualWidget(SemanticBlock block) {
    switch (block) {
      case HybridFigureBlock(
          :final assetPath,
          :final invertInDarkMode,
          :final caption,
        ):
        final file = File(p.join(bookDir, assetPath));
        Widget img = file.existsSync()
            ? Image.file(file, fit: BoxFit.contain)
            : Center(
                child: Icon(
                  Icons.image_outlined,
                  color: palette.mutedForeground,
                ),
              );
        if (palette.isDark && invertInDarkMode) {
          img = ColorFiltered(colorFilter: _darkInvertFilter, child: img);
        }
        if (caption == null || caption.trim().isEmpty) return img;
        return Column(
          children: [
            Expanded(child: img),
            const SizedBox(height: 4),
            Text(
              caption,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              textAlign: TextAlign.center,
              style: TextStyle(
                color: palette.mutedForeground,
                fontSize: 12,
              ),
            ),
          ],
        );

      case SceneBreakBlock(:final glyph):
        return Center(
          child: Text(
            glyph ?? '*  *  *',
            style: TextStyle(
              color: palette.mutedForeground,
              fontSize: 16,
              letterSpacing: 3.0,
            ),
          ),
        );

      default:
        return const SizedBox.shrink();
    }
  }
}

class _FloatingGlassHud extends StatelessWidget {
  final bool visible;
  final ReaderState state;
  final VellumThemePalette palette;
  final VoidCallback onBack;
  final VoidCallback? onOpenToc;
  final VoidCallback? onOpenSearch;
  final VoidCallback onOpenReflow;
  final VoidCallback onOpenXRay;
  final VoidCallback onOpenTypography;

  const _FloatingGlassHud({
    required this.visible,
    required this.state,
    required this.palette,
    required this.onBack,
    required this.onOpenToc,
    required this.onOpenSearch,
    required this.onOpenReflow,
    required this.onOpenXRay,
    required this.onOpenTypography,
  });

  @override
  Widget build(BuildContext context) {
    return Stack(
      children: [
        // Top Floating Glass Bar
        Positioned(
          top: 0,
          left: 0,
          right: 0,
          child: AnimatedSlide(
            offset: visible ? Offset.zero : const Offset(0, -1.2),
            duration: const Duration(milliseconds: 220),
            curve: Curves.easeOutCubic,
            child: AnimatedOpacity(
              opacity: visible ? 1.0 : 0.0,
              duration: const Duration(milliseconds: 180),
              child: IgnorePointer(
                ignoring: !visible,
                child: Padding(
                  padding: EdgeInsets.fromLTRB(
                    12,
                    math.max(12.0, MediaQuery.viewPaddingOf(context).top + 6.0),
                    12,
                    0,
                  ),
                  child: ClipRRect(
                      borderRadius: BorderRadius.circular(18),
                      child: BackdropFilter(
                        filter: ImageFilter.blur(sigmaX: 14, sigmaY: 14),
                        child: Container(
                          height: 54,
                          padding: const EdgeInsets.symmetric(horizontal: 6),
                          color: palette.hudSurface,
                          child: Row(
                            children: [
                              IconButton(
                                icon: Icon(
                                  Icons.arrow_back_ios_new_rounded,
                                  color: palette.foreground,
                                  size: 20,
                                ),
                                onPressed: onBack,
                              ),
                              Expanded(
                                child: Column(
                                  mainAxisAlignment: MainAxisAlignment.center,
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      state.currentChapter.chapter.title,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: palette.foreground,
                                        fontSize: 13,
                                        fontWeight: FontWeight.w700,
                                      ),
                                    ),
                                    Text(
                                      state.manifest.title,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: palette.mutedForeground,
                                        fontSize: 11,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                              IconButton(
                                icon: Icon(
                                  Icons.toc_rounded,
                                  color: palette.foreground,
                                ),
                                tooltip: 'Table of Contents',
                                onPressed: onOpenToc,
                              ),
                              IconButton(
                                icon: Icon(
                                  Icons.search_rounded,
                                  color: palette.foreground,
                                ),
                                tooltip: 'Search Book',
                                onPressed: onOpenSearch,
                              ),
                              IconButton(
                                key: const ValueKey('hud_reflow_btn'),
                                icon: Icon(
                                  Icons.tune_rounded,
                                  color: palette.foreground,
                                ),
                                tooltip: 'Reflow Studio',
                                onPressed: onOpenReflow,
                              ),
                              IconButton(
                                icon: Icon(
                                  Icons.layers_outlined,
                                  color: palette.accent,
                                ),
                                tooltip: 'X-Ray Source Peek',
                                onPressed: onOpenXRay,
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
              ),
            ),
          ),
        ),

        // Bottom Floating Glass Bar
        Positioned(
          bottom: 0,
          left: 0,
          right: 0,
          child: AnimatedSlide(
            offset: visible ? Offset.zero : const Offset(0, 1.2),
            duration: const Duration(milliseconds: 220),
            curve: Curves.easeOutCubic,
            child: AnimatedOpacity(
              opacity: visible ? 1.0 : 0.0,
              duration: const Duration(milliseconds: 180),
              child: IgnorePointer(
                ignoring: !visible,
                child: Padding(
                  padding: EdgeInsets.fromLTRB(
                    12,
                    0,
                    12,
                    math.max(
                      48.0,
                      state.contentInsets.bottom - 2.0,
                    ),
                  ),
                  child: ClipRRect(
                      borderRadius: BorderRadius.circular(18),
                      child: BackdropFilter(
                        filter: ImageFilter.blur(sigmaX: 14, sigmaY: 14),
                        child: Container(
                          height: 58,
                          padding: const EdgeInsets.symmetric(horizontal: 16),
                          color: palette.hudSurface,
                          child: Row(
                            mainAxisAlignment: MainAxisAlignment.spaceBetween,
                            children: [
                              Column(
                                mainAxisAlignment: MainAxisAlignment.center,
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    'Chapter ${state.currentChapterIndex + 1} of ${state.manifest.chapters.length}',
                                    style: TextStyle(
                                      color: palette.foreground,
                                      fontSize: 12,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                  Text(
                                    '${(state.bookProgressRatio * 100).round()}% read · ${state.minutesLeftInChapter} min left',
                                    style: TextStyle(
                                      color: palette.mutedForeground,
                                      fontSize: 11,
                                    ),
                                  ),
                                ],
                              ),
                              FilledButton.tonalIcon(
                                onPressed: onOpenTypography,
                                style: FilledButton.styleFrom(
                                  backgroundColor:
                                      palette.accent.withValues(alpha: 0.16),
                                  foregroundColor: palette.accent,
                                ),
                                icon: const Icon(Icons.text_fields_rounded, size: 18),
                                label: const Text('Aa'),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}
