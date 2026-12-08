import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/pagination/paginator.dart';
import 'package:vellum/src/features/reader/selection/selection_resolver.dart';
import 'package:vellum/src/features/reader/selection/selection_toolbar.dart';

class VellumTextSelectionOverlay extends StatefulWidget {
  final ActiveTextSelection selection;
  final PageSlice slice;
  final ChapterDoc chapter;
  final TextPainterPool painterPool;
  final VellumThemePalette palette;
  final double viewportWidth;
  final double viewportHeight;
  final ValueChanged<ActiveTextSelection> onSelectionChanged;
  final ValueChanged<HighlightColorToken> onSelectHighlightColor;
  final VoidCallback? onDeleteHighlight;
  final VoidCallback onOpenNote;
  final ValueChanged<String>? onDefineWord;
  final VoidCallback onCopy;
  final VoidCallback onSourcePeek;
  final VoidCallback onDismiss;

  const VellumTextSelectionOverlay({
    super.key,
    required this.selection,
    required this.slice,
    required this.chapter,
    required this.painterPool,
    required this.palette,
    required this.viewportWidth,
    required this.viewportHeight,
    required this.onSelectionChanged,
    required this.onSelectHighlightColor,
    this.onDeleteHighlight,
    required this.onOpenNote,
    this.onDefineWord,
    required this.onCopy,
    required this.onSourcePeek,
    required this.onDismiss,
  });

  @override
  State<VellumTextSelectionOverlay> createState() =>
      _VellumTextSelectionOverlayState();
}

class _VellumTextSelectionOverlayState
    extends State<VellumTextSelectionOverlay> {
  bool _isDragging = false;
  SelectionPoint? _lastHapticPoint;

  void _dragHandle({
    required bool isStartHandle,
    required DragUpdateDetails details,
  }) {
    final RenderBox? box = context.findRenderObject() as RenderBox?;
    if (box == null) return;
    final local = box.globalToLocal(details.globalPosition);

    final pt = SelectionResolver.pointFromOffset(
      slice: widget.slice,
      chapter: widget.chapter,
      painterPool: widget.painterPool,
      localPosition: local,
      viewportWidth: widget.viewportWidth,
      verticalProbeOffset: -26.0,
    );
    if (pt == null) return;

    final updated = (isStartHandle
            ? widget.selection.copyWith(start: pt)
            : widget.selection.copyWith(end: pt))
        .normalized;

    if (updated != widget.selection) {
      if (_lastHapticPoint != pt) {
        _lastHapticPoint = pt;
        HapticFeedback.selectionClick();
      }
      widget.onSelectionChanged(updated);
    }
  }

  @override
  Widget build(BuildContext context) {
    final geometry = SelectionResolver.computeGeometry(
      selection: widget.selection,
      slice: widget.slice,
      chapter: widget.chapter,
      painterPool: widget.painterPool,
      viewportWidth: widget.viewportWidth,
    );

    if (geometry.isEmpty) {
      return const SizedBox.shrink();
    }

    final payload = SelectionResolver.extractPayload(
      selection: widget.selection,
      chapter: widget.chapter,
    );
    final singleWord = SelectionResolver.extractSingleWord(payload.quotedText);

    // Auto-flip floating toolbar above selection, or below if top space < 118px.
    const toolbarEstimatedHeight = 96.0;
    final placeBelow = geometry.boundingRect.top < 118.0;
    final toolbarTop = placeBelow
        ? (geometry.boundingRect.bottom + 14.0)
            .clamp(12.0, widget.viewportHeight - toolbarEstimatedHeight - 16.0)
        : (geometry.boundingRect.top - toolbarEstimatedHeight - 14.0)
            .clamp(12.0, widget.viewportHeight - toolbarEstimatedHeight - 16.0);
    final toolbarCenterX = geometry.boundingRect.center.dx;

    return Stack(
      children: [
        // Tap outside selection dismisses active overlay
        Positioned.fill(
          child: GestureDetector(
            behavior: HitTestBehavior.translucent,
            onTap: widget.onDismiss,
            child: CustomPaint(
              painter: _ActiveSelectionPainter(
                geometry: geometry,
                washColor: widget.selection.colorToken
                    .wash(widget.palette.isDark),
                handleColor: widget.palette.accent,
              ),
            ),
          ),
        ),

        // Start handle (44x44px hit target centered beneath start bottomLeft)
        Positioned(
          left: geometry.startHandleAnchor.dx - 22.0,
          top: geometry.startHandleAnchor.dy - 4.0,
          width: 44.0,
          height: 44.0,
          child: GestureDetector(
            key: const ValueKey('selection_handle_start'),
            behavior: HitTestBehavior.opaque,
            onPanStart: (_) {
              HapticFeedback.selectionClick();
              setState(() => _isDragging = true);
            },
            onPanUpdate: (d) =>
                _dragHandle(isStartHandle: true, details: d),
            onPanEnd: (_) => setState(() => _isDragging = false),
            onPanCancel: () => setState(() => _isDragging = false),
            child: CustomPaint(
              painter: _TeardropHandlePainter(
                color: widget.palette.accent,
                isStart: true,
              ),
            ),
          ),
        ),

        // End handle (44x44px hit target)
        Positioned(
          left: geometry.endHandleAnchor.dx - 22.0,
          top: geometry.endHandleAnchor.dy - 4.0,
          width: 44.0,
          height: 44.0,
          child: GestureDetector(
            key: const ValueKey('selection_handle_end'),
            behavior: HitTestBehavior.opaque,
            onPanStart: (_) {
              HapticFeedback.selectionClick();
              setState(() => _isDragging = true);
            },
            onPanUpdate: (d) =>
                _dragHandle(isStartHandle: false, details: d),
            onPanEnd: (_) => setState(() => _isDragging = false),
            onPanCancel: () => setState(() => _isDragging = false),
            child: CustomPaint(
              painter: _TeardropHandlePainter(
                color: widget.palette.accent,
                isStart: false,
              ),
            ),
          ),
        ),

        // Auto-flipping floating toolbar (hidden automatically while dragging)
        if (!_isDragging)
          Positioned(
            top: toolbarTop,
            left: (toolbarCenterX - 150.0)
                .clamp(12.0, math.max(12.0, widget.viewportWidth - 312.0)),
            child: SelectionFloatingToolbar(
              palette: widget.palette,
              activeColor: widget.selection.colorToken,
              isExistingHighlight: widget.selection.isExistingHighlight,
              singleWord: singleWord,
              onSelectColor: widget.onSelectHighlightColor,
              onDeleteHighlight: widget.onDeleteHighlight,
              onNote: widget.onOpenNote,
              onDefineWord: widget.onDefineWord,
              onCopy: widget.onCopy,
              onSourcePeek: widget.onSourcePeek,
            ),
          ),
      ],
    );
  }
}

class _ActiveSelectionPainter extends CustomPainter {
  final SelectionGeometry geometry;
  final Color washColor;
  final Color handleColor;

  const _ActiveSelectionPainter({
    required this.geometry,
    required this.washColor,
    required this.handleColor,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final fillPaint = Paint()..color = washColor;
    for (final rect in geometry.highlightBoxes) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(rect, const Radius.circular(3)),
        fillPaint,
      );
    }

    final stemPaint = Paint()
      ..color = handleColor
      ..strokeWidth = 2.0;

    canvas.drawLine(
      geometry.startHandleAnchor.translate(0, -geometry.startLineHeight),
      geometry.startHandleAnchor,
      stemPaint,
    );
    canvas.drawLine(
      geometry.endHandleAnchor.translate(0, -geometry.endLineHeight),
      geometry.endHandleAnchor,
      stemPaint,
    );
  }

  @override
  bool shouldRepaint(covariant _ActiveSelectionPainter oldDelegate) =>
      oldDelegate.geometry != geometry ||
      oldDelegate.washColor != washColor ||
      oldDelegate.handleColor != handleColor;
}

class _TeardropHandlePainter extends CustomPainter {
  final Color color;
  final bool isStart;

  const _TeardropHandlePainter({required this.color, required this.isStart});

  @override
  void paint(Canvas canvas, Size size) {
    final cx = size.width * 0.5;
    final topY = 6.0;
    const radius = 8.0;
    final circleCenter = Offset(
      isStart ? cx - 2.0 : cx + 2.0,
      topY + radius + 5.0,
    );

    final path = Path()
      ..moveTo(cx, topY)
      ..quadraticBezierTo(
        circleCenter.dx + radius,
        topY + 4.0,
        circleCenter.dx + radius,
        circleCenter.dy,
      )
      ..arcToPoint(
        Offset(circleCenter.dx - radius, circleCenter.dy),
        radius: const Radius.circular(radius),
      )
      ..quadraticBezierTo(
        circleCenter.dx - radius,
        topY + 4.0,
        cx,
        topY,
      )
      ..close();

    canvas.drawPath(path, Paint()..color = color);
  }

  @override
  bool shouldRepaint(covariant _TeardropHandlePainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.isStart != isStart;
}
