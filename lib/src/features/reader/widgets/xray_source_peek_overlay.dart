import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/rust/api/engine.dart' as rust_engine;

typedef XRayFrameLoaderFn = Future<rust_engine.XRayFrame> Function(
  int pageIndex,
  int targetWidthPx,
);

Future<void> showXRaySourcePeekOverlay({
  required BuildContext context,
  required String pdfPath,
  required int initialPageIndex,
  required int totalPages,
  required List<SourceAnchorDto> highlightAnchors,
  required VellumThemePalette palette,
  XRayFrameLoaderFn? frameLoaderOverride,
}) {
  return Navigator.of(context).push<void>(
    PageRouteBuilder<void>(
      opaque: false,
      barrierColor: Colors.black.withValues(alpha: 0.78),
      pageBuilder: (ctx, _, __) => XRaySourcePeekOverlay(
        pdfPath: pdfPath,
        initialPageIndex: initialPageIndex,
        totalPages: totalPages,
        highlightAnchors: highlightAnchors,
        initialDarkInvert: palette.isDark,
        palette: palette,
        frameLoaderOverride: frameLoaderOverride,
        onClose: () => Navigator.of(ctx).pop(),
      ),
      transitionsBuilder: (_, anim, __, child) =>
          FadeTransition(opacity: anim, child: child),
    ),
  );
}

class XRaySourcePeekOverlay extends StatefulWidget {
  final String pdfPath;
  final int initialPageIndex;
  final int totalPages;
  final List<SourceAnchorDto> highlightAnchors;
  final bool initialDarkInvert;
  final VellumThemePalette palette;
  final XRayFrameLoaderFn? frameLoaderOverride;
  final VoidCallback onClose;

  const XRaySourcePeekOverlay({
    super.key,
    required this.pdfPath,
    required this.initialPageIndex,
    required this.totalPages,
    required this.highlightAnchors,
    required this.initialDarkInvert,
    required this.palette,
    required this.onClose,
    this.frameLoaderOverride,
  });

  @override
  State<XRaySourcePeekOverlay> createState() => _XRaySourcePeekOverlayState();
}

class _XRaySourcePeekOverlayState extends State<XRaySourcePeekOverlay> {
  static const ColorFilter _nightInvertMatrix = ColorFilter.matrix(<double>[
    -1, 0, 0, 0, 255, //
    0, -1, 0, 0, 255, //
    0, 0, -1, 0, 255, //
    0, 0, 0, 1, 0, //
  ]);

  late int _currentPageIndex;
  late bool _nightInvert;
  ui.Image? _gpuImage;
  bool _loading = true;
  String? _error;
  int _loadGeneration = 0;

  @override
  void initState() {
    super.initState();
    final maxPage = math.max(0, widget.totalPages - 1);
    _currentPageIndex = widget.initialPageIndex.clamp(0, maxPage);
    _nightInvert = widget.initialDarkInvert;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        _loadPage(_currentPageIndex);
      }
    });
  }

  @override
  void dispose() {
    _loadGeneration++;
    _gpuImage?.dispose();
    _gpuImage = null;
    super.dispose();
  }

  Future<void> _loadPage(int pageIndex) async {
    final gen = ++_loadGeneration;
    setState(() {
      _loading = true;
      _error = null;
    });

    try {
      final size = MediaQuery.sizeOf(context);
      final dpr = MediaQuery.devicePixelRatioOf(context);
      final targetWidthPx = (size.width * dpr).round().clamp(720, 1600);
      final loader = widget.frameLoaderOverride ??
          (int pIdx, int widthPx) => rust_engine.renderXrayFrame(
                pdfPath: widget.pdfPath,
                pageIndex: pIdx,
                targetWidthPx: widthPx,
              );

      final frame = await loader(pageIndex, targetWidthPx);
      if (!mounted || gen != _loadGeneration) return;

      final decoded = await _decodeRgbaImage(frame);
      if (!mounted || gen != _loadGeneration) {
        decoded.dispose();
        return;
      }

      final previous = _gpuImage;
      setState(() {
        _gpuImage = decoded;
        _loading = false;
      });
      previous?.dispose();
    } catch (e) {
      if (!mounted || gen != _loadGeneration) return;
      setState(() {
        _loading = false;
        _error = '$e';
      });
    }
  }

  Future<ui.Image> _decodeRgbaImage(rust_engine.XRayFrame frame) {
    final completer = Completer<ui.Image>();
    ui.decodeImageFromPixels(
      frame.rgbaBytes,
      frame.width,
      frame.height,
      ui.PixelFormat.rgba8888,
      completer.complete,
    );
    return completer.future;
  }

  void _stepPage(int delta) {
    final maxPage = math.max(0, widget.totalPages - 1);
    final next = (_currentPageIndex + delta).clamp(0, maxPage);
    if (next == _currentPageIndex) return;
    setState(() => _currentPageIndex = next);
    _loadPage(next);
  }

  @override
  Widget build(BuildContext context) {
    final pageAnchors = widget.highlightAnchors
        .where((a) => a.page == _currentPageIndex)
        .map((a) => a.rect)
        .toList(growable: false);

    return Scaffold(
      backgroundColor: Colors.black.withValues(alpha: 0.88),
      body: SafeArea(
        child: Column(
          children: [
            // Top bar
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
              child: Row(
                children: [
                  IconButton(
                    key: const ValueKey('xray_close_btn'),
                    icon: const Icon(Icons.close_rounded, color: Colors.white),
                    onPressed: widget.onClose,
                  ),
                  const SizedBox(width: 4),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const Text(
                          'X-Ray Source Peek',
                          style: TextStyle(
                            color: Colors.white,
                            fontSize: 15,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        Text(
                          'PDF Page ${_currentPageIndex + 1} of ${math.max(1, widget.totalPages)}',
                          style: TextStyle(
                            color: Colors.white.withValues(alpha: 0.72),
                            fontSize: 12,
                          ),
                        ),
                      ],
                    ),
                  ),
                  IconButton(
                    key: const ValueKey('xray_invert_btn'),
                    tooltip: 'Night Invert',
                    icon: Icon(
                      _nightInvert
                          ? Icons.light_mode_rounded
                          : Icons.dark_mode_rounded,
                      color: _nightInvert ? Colors.amber : Colors.white,
                    ),
                    onPressed: () =>
                        setState(() => _nightInvert = !_nightInvert),
                  ),
                ],
              ),
            ),

            // Pinch-zoomable source page with spotlight cutout
            Expanded(
              child: Center(
                child: _loading && _gpuImage == null
                    ? CircularProgressIndicator(color: widget.palette.accent)
                    : _error != null
                        ? Padding(
                            padding: const EdgeInsets.all(24),
                            child: Text(
                              'Unable to render PDF page: $_error',
                              style: const TextStyle(color: Colors.white70),
                              textAlign: TextAlign.center,
                            ),
                          )
                        : _gpuImage == null
                            ? const SizedBox.shrink()
                            : InteractiveViewer(
                                minScale: 1.0,
                                maxScale: 4.5,
                                child: AspectRatio(
                                  aspectRatio:
                                      _gpuImage!.width / _gpuImage!.height,
                                  child: Stack(
                                    fit: StackFit.expand,
                                    children: [
                                      ColorFiltered(
                                        colorFilter: _nightInvert
                                            ? _nightInvertMatrix
                                            : const ColorFilter.mode(
                                                Colors.transparent,
                                                BlendMode.dst,
                                              ),
                                        child: RawImage(
                                          image: _gpuImage,
                                          fit: BoxFit.contain,
                                        ),
                                      ),
                                      if (pageAnchors.isNotEmpty)
                                        CustomPaint(
                                          painter: _SpotlightCutoutPainter(
                                            rects: pageAnchors,
                                            accentColor: widget.palette.accent,
                                          ),
                                        ),
                                    ],
                                  ),
                                ),
                              ),
              ),
            ),

            // Bottom page stepper
            Padding(
              padding: const EdgeInsets.fromLTRB(20, 8, 20, 14),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  FilledButton.tonalIcon(
                    key: const ValueKey('xray_prev_page'),
                    onPressed:
                        _currentPageIndex > 0 ? () => _stepPage(-1) : null,
                    icon: const Icon(Icons.chevron_left_rounded),
                    label: const Text('Prev Page'),
                  ),
                  const SizedBox(width: 16),
                  Text(
                    '${_currentPageIndex + 1} / ${math.max(1, widget.totalPages)}',
                    style: const TextStyle(
                      color: Colors.white,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  const SizedBox(width: 16),
                  FilledButton.tonalIcon(
                    key: const ValueKey('xray_next_page'),
                    onPressed: _currentPageIndex + 1 < widget.totalPages
                        ? () => _stepPage(1)
                        : null,
                    icon: const Icon(Icons.chevron_right_rounded),
                    label: const Text('Next Page'),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SpotlightCutoutPainter extends CustomPainter {
  final List<NormRectDto> rects;
  final Color accentColor;

  const _SpotlightCutoutPainter({
    required this.rects,
    required this.accentColor,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final cutoutPath = Path()
      ..fillType = PathFillType.evenOdd
      ..addRect(Offset.zero & size);

    final highlightRects = <RRect>[];
    for (final nr in rects) {
      final r = RRect.fromLTRBR(
        nr.x0 * size.width - 4.0,
        nr.y0 * size.height - 4.0,
        nr.x1 * size.width + 4.0,
        nr.y1 * size.height + 4.0,
        const Radius.circular(6),
      );
      cutoutPath.addRRect(r);
      highlightRects.add(r);
    }

    canvas.drawPath(
      cutoutPath,
      Paint()..color = Colors.black.withValues(alpha: 0.45),
    );

    final borderPaint = Paint()
      ..color = accentColor
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.0;
    for (final r in highlightRects) {
      canvas.drawRRect(r, borderPaint);
    }
  }

  @override
  bool shouldRepaint(covariant _SpotlightCutoutPainter oldDelegate) =>
      oldDelegate.rects != rects || oldDelegate.accentColor != accentColor;
}
