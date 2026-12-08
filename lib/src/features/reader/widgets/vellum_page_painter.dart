import 'package:flutter/material.dart';
import 'package:vellum/src/features/reader/pagination/models.dart';
import 'package:vellum/src/features/reader/pagination/paginator.dart';

class VellumPagePainter extends CustomPainter {
  final PageSlice slice;
  final ChapterDoc chapter;
  final TextPainterPool painterPool;
  final List<HighlightRange> highlights;
  final Color highlightColor;

  VellumPagePainter({
    required this.slice,
    required this.chapter,
    required this.painterPool,
    required this.highlights,
    required this.highlightColor,
  });

  @override
  void paint(Canvas canvas, Size size) {
    for (final el in slice.elements) {
      if (el is! TextBlockSlice) continue;

      final tp = painterPool.acquire(chapter.chapterIndex, el.blockId);
      final clipRect = Rect.fromLTWH(
        el.insetLeft,
        el.yOffset,
        size.width - (el.insetLeft * 2),
        el.height,
      );

      canvas.save();
      canvas.clipRect(clipRect);
      canvas.translate(el.insetLeft, el.yOffset - el.clipTop);

      for (final hl in highlights) {
        if (hl.blockId != el.blockId) continue;
        final boxes = tp.getBoxesForSelection(
          TextSelection(baseOffset: hl.startUtf16, extentOffset: hl.endUtf16),
        );
        final paint = Paint()..color = hl.color.withValues(alpha: 0.35);
        for (final box in boxes) {
          canvas.drawRRect(
            RRect.fromRectAndRadius(box.toRect(), const Radius.circular(3)),
            paint,
          );
        }
      }

      tp.paint(canvas, Offset.zero);
      canvas.restore();
    }
  }

  @override
  bool shouldRepaint(covariant VellumPagePainter old) =>
      old.slice != slice || old.highlights != highlights;
}
