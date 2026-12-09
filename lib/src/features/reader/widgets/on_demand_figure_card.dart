import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/services/pdf_render_service.dart';

typedef FigureCropRenderFn = Future<void> Function({
  required String pdfPath,
  required int pageIndex,
  required NormRectDto cropRect,
  required int targetWidthPx,
  required String outJpegPath,
});

/// Bounded 15 MB on-disk LRU cache for on-demand rendered [HybridFigureBlock] JPEGs.
class FigureCacheManager {
  static const int defaultMaxBytes = 15 * 1024 * 1024;
  final int maxBytes;
  final Directory? cacheDirOverride;

  FigureCacheManager({
    this.maxBytes = defaultMaxBytes,
    this.cacheDirOverride,
  });

  static final FigureCacheManager instance = FigureCacheManager();

  static Future<void> _writeLock = Future<void>.value();

  Future<Directory> cacheDir() async {
    if (cacheDirOverride != null) {
      if (!cacheDirOverride!.existsSync()) {
        await cacheDirOverride!.create(recursive: true);
      }
      return cacheDirOverride!;
    }
    final tmp = await getTemporaryDirectory();
    final dir = Directory(p.join(tmp.path, 'vellum_fig_cache'));
    if (!dir.existsSync()) {
      await dir.create(recursive: true);
    }
    return dir;
  }

  static String cacheKeyFor({
    required String bookId,
    required int sourcePage,
    required NormRectDto cropRect,
  }) =>
      '${bookId}_p${sourcePage}_${cropRect.hashCode}.jpg';

  Future<File> fileForKey(String key) async {
    final dir = await cacheDir();
    return File(p.join(dir.path, key));
  }

  Future<void> touchIfExists(File file) async {
    if (file.existsSync()) {
      try {
        await file.setLastModified(DateTime.now());
      } catch (_) {}
    }
  }

  /// Synchronizes cache eviction so total bytes under `vellum_fig_cache/` stay <= [maxBytes].
  Future<void> evictIfNeeded() {
    final next = _writeLock.then((_) => _runEvictionPass());
    _writeLock = next.catchError((_) {});
    return next;
  }

  Future<void> _runEvictionPass() async {
    final dir = await cacheDir();
    if (!dir.existsSync()) return;

    final entries = <({File file, int size, DateTime modified})>[];
    var totalBytes = 0;

    await for (final entity in dir.list(followLinks: false)) {
      if (entity is! File) continue;
      if (!entity.path.endsWith('.jpg')) continue;
      try {
        final stat = await entity.stat();
        totalBytes += stat.size;
        entries.add((
          file: entity,
          size: stat.size,
          modified: stat.modified,
        ));
      } catch (_) {}
    }

    if (totalBytes <= maxBytes) return;

    // Evict oldest modified files first until total size <= maxBytes.
    entries.sort((a, b) => a.modified.compareTo(b.modified));
    for (final entry in entries) {
      if (totalBytes <= maxBytes) break;
      try {
        await entry.file.delete();
        totalBytes -= entry.size;
      } catch (_) {}
    }
  }
}

class OnDemandFigureCard extends StatefulWidget {
  final String bookId;
  final String pdfPath;
  final HybridFigureBlock block;
  final VellumThemePalette palette;
  final FigureCacheManager? cacheManager;
  final FigureCropRenderFn? renderOverride;

  const OnDemandFigureCard({
    super.key,
    required this.bookId,
    required this.pdfPath,
    required this.block,
    required this.palette,
    this.cacheManager,
    this.renderOverride,
  });

  @override
  State<OnDemandFigureCard> createState() => _OnDemandFigureCardState();
}

class _OnDemandFigureCardState extends State<OnDemandFigureCard> {
  static const ColorFilter _darkInvertFilter = ColorFilter.matrix(<double>[
    -1, 0, 0, 0, 255, //
    0, -1, 0, 0, 255, //
    0, 0, -1, 0, 255, //
    0, 0, 0, 1, 0, //
  ]);

  File? _resolvedFile;
  bool _loading = true;
  bool _failed = false;

  FigureCacheManager get _cache =>
      widget.cacheManager ?? FigureCacheManager.instance;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _ensureRendered();
    });
  }

  @override
  void didUpdateWidget(covariant OnDemandFigureCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bookId != widget.bookId ||
        oldWidget.block.sourcePage != widget.block.sourcePage ||
        oldWidget.block.cropRect != widget.block.cropRect) {
      _resolvedFile = null;
      _loading = true;
      _failed = false;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _ensureRendered();
      });
    }
  }

  Future<void> _ensureRendered() async {
    final dpr = MediaQuery.maybeDevicePixelRatioOf(context) ?? 2.0;
    final screenW = (MediaQuery.maybeSizeOf(context)?.width ?? 390.0) * dpr;
    final targetWidthPx = math.min(screenW.round().clamp(120, 900), 900);

    final key = FigureCacheManager.cacheKeyFor(
      bookId: widget.bookId,
      sourcePage: widget.block.sourcePage,
      cropRect: widget.block.cropRect,
    );
    final file = await _cache.fileForKey(key);
    if (file.existsSync()) {
      await _cache.touchIfExists(file);
      if (!mounted) return;
      setState(() {
        _resolvedFile = file;
        _loading = false;
        _failed = false;
      });
      return;
    }

    if (!File(widget.pdfPath).existsSync() && widget.renderOverride == null) {
      if (!mounted) return;
      setState(() {
        _loading = false;
        _failed = true;
      });
      return;
    }

    try {
      if (widget.renderOverride != null) {
        await widget.renderOverride!(
          pdfPath: widget.pdfPath,
          pageIndex: widget.block.sourcePage,
          cropRect: widget.block.cropRect,
          targetWidthPx: targetWidthPx,
          outJpegPath: file.path,
        );
      } else {
        final cropWidth =
            math.max(0.05, widget.block.cropRect.x1 - widget.block.cropRect.x0);
        final fullWidthPx =
            (targetWidthPx / cropWidth).round().clamp(128, 3200);
        await PdfRenderService.renderPageToFile(
          pdfPath: widget.pdfPath,
          pageIndex: widget.block.sourcePage,
          cropX0: widget.block.cropRect.x0,
          cropY0: widget.block.cropRect.y0,
          cropX1: widget.block.cropRect.x1,
          cropY1: widget.block.cropRect.y1,
          targetWidth: fullWidthPx,
          jpegQuality: 85,
          outPath: file.path,
        );
      }

      await _cache.evictIfNeeded();
      if (!mounted) return;
      setState(() {
        _resolvedFile = file.existsSync() ? file : null;
        _loading = false;
        _failed = !file.existsSync();
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _loading = false;
        _failed = true;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    Widget body;
    if (_resolvedFile != null) {
      Widget img = Image.file(
        _resolvedFile!,
        fit: BoxFit.contain,
        gaplessPlayback: true,
      );
      if (widget.palette.isDark && widget.block.invertInDarkMode) {
        img = ColorFiltered(colorFilter: _darkInvertFilter, child: img);
      }
      body = AnimatedOpacity(
        opacity: 1.0,
        duration: const Duration(milliseconds: 180),
        child: img,
      );
    } else if (_loading) {
      body = Center(
        child: SizedBox(
          width: 22,
          height: 22,
          child: CircularProgressIndicator(
            strokeWidth: 2,
            color: widget.palette.mutedForeground.withValues(alpha: 0.6),
          ),
        ),
      );
    } else if (_failed) {
      body = Center(
        child: Icon(
          Icons.image_outlined,
          color: widget.palette.mutedForeground,
        ),
      );
    } else {
      body = const SizedBox.shrink();
    }

    final cap = widget.block.caption;
    if (cap == null || cap.trim().isEmpty) return body;
    return Column(
      children: [
        Expanded(child: body),
        const SizedBox(height: 4),
        Text(
          cap,
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
          textAlign: TextAlign.center,
          style: TextStyle(
            color: widget.palette.mutedForeground,
            fontSize: 12,
          ),
        ),
      ],
    );
  }
}
