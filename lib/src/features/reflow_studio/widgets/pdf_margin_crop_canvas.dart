import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reflow_studio/models/reflow_config_dto.dart';
import 'package:vellum/src/rust/api/engine.dart' as rust_engine;

typedef ReflowPreviewFrameLoaderFn = Future<rust_engine.XRayFrame> Function(
  int pageIndex,
  int targetWidthPx,
);

class PdfMarginCropCanvas extends StatefulWidget {
  final String pdfPath;
  final int pageIndex;
  final ReflowCropRect cropRect;
  final bool nightInvert;
  final VellumThemePalette palette;
  final ValueChanged<ReflowCropRect> onCropChanged;
  final ReflowPreviewFrameLoaderFn? frameLoaderOverride;

  const PdfMarginCropCanvas({
    super.key,
    required this.pdfPath,
    required this.pageIndex,
    required this.cropRect,
    required this.nightInvert,
    required this.palette,
    required this.onCropChanged,
    this.frameLoaderOverride,
  });

  @override
  State<PdfMarginCropCanvas> createState() => _PdfMarginCropCanvasState();
}

class _PdfMarginCropCanvasState extends State<PdfMarginCropCanvas> {
  static const ColorFilter _nightInvertFilter = ColorFilter.matrix(<double>[
    -1, 0, 0, 0, 255, //
    0, -1, 0, 0, 255, //
    0, 0, -1, 0, 255, //
    0, 0, 0, 1, 0, //
  ]);

  ui.Image? _gpuImage;
  bool _loading = true;
  int _loadGeneration = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _loadFrame(widget.pageIndex);
    });
  }

  @override
  void didUpdateWidget(covariant PdfMarginCropCanvas oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.pageIndex != widget.pageIndex ||
        oldWidget.pdfPath != widget.pdfPath) {
      _loadFrame(widget.pageIndex);
    }
  }

  @override
  void dispose() {
    _loadGeneration++;
    _gpuImage?.dispose();
    _gpuImage = null;
    super.dispose();
  }

  Future<void> _loadFrame(int pageIndex) async {
    final gen = ++_loadGeneration;
    setState(() => _loading = true);
    try {
      final loader = widget.frameLoaderOverride ??
          (int pIdx, int widthPx) => rust_engine.renderXrayFrame(
                pdfPath: widget.pdfPath,
                pageIndex: pIdx,
                targetWidthPx: widthPx,
              );
      final frame = await loader(pageIndex, 900);
      if (!mounted || gen != _loadGeneration) return;

      final completer = Completer<ui.Image>();
      ui.decodeImageFromPixels(
        frame.rgbaBytes,
        frame.width,
        frame.height,
        ui.PixelFormat.rgba8888,
        completer.complete,
      );
      final img = await completer.future;
      if (!mounted || gen != _loadGeneration) {
        img.dispose();
        return;
      }
      final prev = _gpuImage;
      setState(() {
        _gpuImage = img;
        _loading = false;
      });
      prev?.dispose();
    } catch (_) {
      if (mounted && gen == _loadGeneration) {
        setState(() => _loading = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_gpuImage == null) {
      return Center(
        child: _loading
            ? CircularProgressIndicator(color: widget.palette.accent)
            : Icon(
                Icons.picture_as_pdf_outlined,
                color: widget.palette.mutedForeground,
                size: 40,
              ),
      );
    }

    final aspect = _gpuImage!.width / _gpuImage!.height;
    final crop = widget.cropRect;

    return Center(
      child: AspectRatio(
        aspectRatio: aspect,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final w = constraints.maxWidth;
            final h = constraints.maxHeight;
            final left = crop.x0 * w;
            final top = crop.y0 * h;
            final right = crop.x1 * w;
            final bottom = crop.y1 * h;

            return Stack(
              fit: StackFit.expand,
              children: [
                ColorFiltered(
                  colorFilter: widget.nightInvert
                      ? _nightInvertFilter
                      : const ColorFilter.mode(
                          Colors.transparent,
                          BlendMode.dst,
                        ),
                  child: RawImage(image: _gpuImage, fit: BoxFit.fill),
                ),

                // Dimmed exclusion mask + L-shaped corner brackets
                CustomPaint(
                  painter: _CropMaskPainter(
                    cropRect: Rect.fromLTRB(left, top, right, bottom),
                    accentColor: widget.palette.accent,
                  ),
                ),

                // Percentage edge badges
                _EdgePercentBadge(
                  left: left + 6,
                  top: (top + bottom) * 0.5 - 10,
                  label: 'L ${(crop.x0 * 100).round()}%',
                  accent: widget.palette.accent,
                ),
                _EdgePercentBadge(
                  left: (left + right) * 0.5 - 20,
                  top: top + 6,
                  label: 'T ${(crop.y0 * 100).round()}%',
                  accent: widget.palette.accent,
                ),
                _EdgePercentBadge(
                  left: math.max(0.0, right - 48),
                  top: (top + bottom) * 0.5 - 10,
                  label: 'R ${((1.0 - crop.x1) * 100).round()}%',
                  accent: widget.palette.accent,
                ),
                _EdgePercentBadge(
                  left: (left + right) * 0.5 - 20,
                  top: math.max(0.0, bottom - 26),
                  label: 'B ${((1.0 - crop.y1) * 100).round()}%',
                  accent: widget.palette.accent,
                ),

                // Left 44px draggable handle
                Positioned(
                  left: left - 22,
                  top: (top + bottom) * 0.5 - 22,
                  width: 44,
                  height: 44,
                  child: _EdgeHandle(
                    key: const ValueKey('crop_handle_left'),
                    isHorizontalBar: false,
                    accent: widget.palette.accent,
                    onDragDelta: (d) {
                      final next = (crop.x0 + d.dx / w)
                          .clamp(0.0, crop.x1 - 0.25);
                      widget.onCropChanged(crop.copyWith(x0: next));
                    },
                  ),
                ),

                // Right 44px draggable handle
                Positioned(
                  left: right - 22,
                  top: (top + bottom) * 0.5 - 22,
                  width: 44,
                  height: 44,
                  child: _EdgeHandle(
                    key: const ValueKey('crop_handle_right'),
                    isHorizontalBar: false,
                    accent: widget.palette.accent,
                    onDragDelta: (d) {
                      final next = (crop.x1 + d.dx / w)
                          .clamp(crop.x0 + 0.25, 1.0);
                      widget.onCropChanged(crop.copyWith(x1: next));
                    },
                  ),
                ),

                // Top 44px draggable handle
                Positioned(
                  left: (left + right) * 0.5 - 22,
                  top: top - 22,
                  width: 44,
                  height: 44,
                  child: _EdgeHandle(
                    key: const ValueKey('crop_handle_top'),
                    isHorizontalBar: true,
                    accent: widget.palette.accent,
                    onDragDelta: (d) {
                      final next = (crop.y0 + d.dy / h)
                          .clamp(0.0, crop.y1 - 0.25);
                      widget.onCropChanged(crop.copyWith(y0: next));
                    },
                  ),
                ),

                // Bottom 44px draggable handle
                Positioned(
                  left: (left + right) * 0.5 - 22,
                  top: bottom - 22,
                  width: 44,
                  height: 44,
                  child: _EdgeHandle(
                    key: const ValueKey('crop_handle_bottom'),
                    isHorizontalBar: true,
                    accent: widget.palette.accent,
                    onDragDelta: (d) {
                      final next = (crop.y1 + d.dy / h)
                          .clamp(crop.y0 + 0.25, 1.0);
                      widget.onCropChanged(crop.copyWith(y1: next));
                    },
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}

class _EdgeHandle extends StatelessWidget {
  final bool isHorizontalBar;
  final Color accent;
  final ValueChanged<Offset> onDragDelta;

  const _EdgeHandle({
    super.key,
    required this.isHorizontalBar,
    required this.accent,
    required this.onDragDelta,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onPanUpdate: (details) => onDragDelta(details.delta),
      child: Center(
        child: Container(
          width: isHorizontalBar ? 28 : 8,
          height: isHorizontalBar ? 8 : 28,
          decoration: BoxDecoration(
            color: accent,
            borderRadius: BorderRadius.circular(4),
            border: Border.all(color: Colors.white, width: 1.5),
          ),
        ),
      ),
    );
  }
}

class _EdgePercentBadge extends StatelessWidget {
  final double left;
  final double top;
  final String label;
  final Color accent;

  const _EdgePercentBadge({
    required this.left,
    required this.top,
    required this.label,
    required this.accent,
  });

  @override
  Widget build(BuildContext context) {
    return Positioned(
      left: left,
      top: top,
      child: IgnorePointer(
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 2),
          decoration: BoxDecoration(
            color: Colors.black.withValues(alpha: 0.72),
            borderRadius: BorderRadius.circular(6),
            border: Border.all(color: accent.withValues(alpha: 0.7), width: 0.8),
          ),
          child: Text(
            label,
            style: const TextStyle(
              color: Colors.white,
              fontSize: 10,
              fontWeight: FontWeight.w700,
            ),
          ),
        ),
      ),
    );
  }
}

class _CropMaskPainter extends CustomPainter {
  final Rect cropRect;
  final Color accentColor;

  const _CropMaskPainter({
    required this.cropRect,
    required this.accentColor,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final maskPath = Path()
      ..fillType = PathFillType.evenOdd
      ..addRect(Offset.zero & size)
      ..addRect(cropRect);

    canvas.drawPath(
      maskPath,
      Paint()..color = Colors.black.withValues(alpha: 0.50),
    );

    canvas.drawRect(
      cropRect,
      Paint()
        ..color = accentColor.withValues(alpha: 0.8)
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.4,
    );

    // L-shaped corner brackets
    const bLen = 16.0;
    final bracketPaint = Paint()
      ..color = accentColor
      ..style = PaintingStyle.stroke
      ..strokeWidth = 3.0
      ..strokeCap = StrokeCap.square;

    final l = cropRect.left;
    final t = cropRect.top;
    final r = cropRect.right;
    final b = cropRect.bottom;

    // Top-left
    canvas.drawLine(Offset(l, t), Offset(l + bLen, t), bracketPaint);
    canvas.drawLine(Offset(l, t), Offset(l, t + bLen), bracketPaint);
    // Top-right
    canvas.drawLine(Offset(r, t), Offset(r - bLen, t), bracketPaint);
    canvas.drawLine(Offset(r, t), Offset(r, t + bLen), bracketPaint);
    // Bottom-left
    canvas.drawLine(Offset(l, b), Offset(l + bLen, b), bracketPaint);
    canvas.drawLine(Offset(l, b), Offset(l, b - bLen), bracketPaint);
    // Bottom-right
    canvas.drawLine(Offset(r, b), Offset(r - bLen, b), bracketPaint);
    canvas.drawLine(Offset(r, b), Offset(r, b - bLen), bracketPaint);
  }

  @override
  bool shouldRepaint(covariant _CropMaskPainter oldDelegate) =>
      oldDelegate.cropRect != cropRect ||
      oldDelegate.accentColor != accentColor;
}
