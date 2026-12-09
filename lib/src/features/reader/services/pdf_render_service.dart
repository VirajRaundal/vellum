import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

@immutable
class PdfRenderedFile {
  final String path;
  final int width;
  final int height;
  final double pageWidthPt;
  final double pageHeightPt;

  const PdfRenderedFile({
    required this.path,
    required this.width,
    required this.height,
    required this.pageWidthPt,
    required this.pageHeightPt,
  });
}

@immutable
class PdfRawFrame {
  final int width;
  final int height;
  final Uint8List rgbaBytes;

  const PdfRawFrame({
    required this.width,
    required this.height,
    required this.rgbaBytes,
  });
}

@immutable
class PdfCompactResult {
  final int originalBytes;
  final int compactedBytes;
  final bool replaced;
  final int pageCount;

  const PdfCompactResult({
    required this.originalBytes,
    required this.compactedBytes,
    required this.replaced,
    required this.pageCount,
  });
}

class PdfRenderService {
  static const MethodChannel _channel =
      MethodChannel('com.vellum.reader/pdf_render');

  static Future<PdfRenderedFile> renderPageToFile({
    required String pdfPath,
    required int pageIndex,
    required int targetWidth,
    required String outPath,
    double cropX0 = 0.0,
    double cropY0 = 0.0,
    double cropX1 = 1.0,
    double cropY1 = 1.0,
    int jpegQuality = 85,
  }) async {
    final result = await _channel.invokeMapMethod<String, dynamic>(
      'renderPageToFile',
      <String, dynamic>{
        'pdfPath': pdfPath,
        'pageIndex': pageIndex,
        'targetWidth': targetWidth,
        'outPath': outPath,
        'jpegQuality': jpegQuality,
        'cropX0': cropX0,
        'cropY0': cropY0,
        'cropX1': cropX1,
        'cropY1': cropY1,
        'cropRect': <String, double>{
          'x0': cropX0,
          'y0': cropY0,
          'x1': cropX1,
          'y1': cropY1,
        },
      },
    );

    if (result == null) {
      throw StateError('pdf_render channel returned null for $pdfPath#$pageIndex');
    }

    return PdfRenderedFile(
      path: result['path'] as String? ?? outPath,
      width: (result['width'] as num? ?? targetWidth).toInt(),
      height: (result['height'] as num? ?? targetWidth).toInt(),
      pageWidthPt: (result['pageWidthPt'] as num? ?? 612.0).toDouble(),
      pageHeightPt: (result['pageHeightPt'] as num? ?? 792.0).toDouble(),
    );
  }

  static Future<ui.Image> renderPageUiImage({
    required String pdfPath,
    required int pageIndex,
    required int targetWidth,
    int jpegQuality = 88,
  }) async {
    final tmpDir = await getTemporaryDirectory();
    final scratchPath = p.join(
      tmpDir.path,
      'vellum_render_${DateTime.now().microsecondsSinceEpoch}_$pageIndex.jpg',
    );
    try {
      await renderPageToFile(
        pdfPath: pdfPath,
        pageIndex: pageIndex,
        targetWidth: targetWidth,
        outPath: scratchPath,
        jpegQuality: jpegQuality,
      );
      final bytes = await File(scratchPath).readAsBytes();
      final codec = await ui.instantiateImageCodec(bytes);
      try {
        final frameInfo = await codec.getNextFrame();
        return frameInfo.image;
      } finally {
        codec.dispose();
      }
    } finally {
      final f = File(scratchPath);
      if (f.existsSync()) {
        await f.delete();
      }
    }
  }

  static Future<ui.Image> decodeRawFrame(PdfRawFrame frame) {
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

  static Future<PdfCompactResult> compactPdfToFile({
    required String pdfPath,
    String? outPath,
    int dpi = 150,
    int jpegQuality = 72,
  }) async {
    final result = await _channel.invokeMapMethod<String, dynamic>(
      'compactPdfToFile',
      <String, dynamic>{
        'pdfPath': pdfPath,
        'outPath': outPath ?? pdfPath,
        'dpi': dpi,
        'jpegQuality': jpegQuality,
      },
    );
    if (result == null) {
      throw StateError('compactPdfToFile returned null for $pdfPath');
    }
    return PdfCompactResult(
      originalBytes: (result['originalBytes'] as num? ?? 0).toInt(),
      compactedBytes: (result['compactedBytes'] as num? ?? 0).toInt(),
      replaced: result['replaced'] as bool? ?? false,
      pageCount: (result['pageCount'] as num? ?? 0).toInt(),
    );
  }
}
