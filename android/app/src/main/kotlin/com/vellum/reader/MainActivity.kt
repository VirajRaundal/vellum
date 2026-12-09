package com.vellum.reader

import com.vellum.reader.ocr.OcrChannelHandler
import com.vellum.reader.pdf.PdfRenderChannelHandler
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val messenger = flutterEngine.dartExecutor.binaryMessenger
        MethodChannel(
            messenger,
            "com.vellum.reader/ocr",
        ).setMethodCallHandler(OcrChannelHandler(applicationContext))
        MethodChannel(
            messenger,
            "com.vellum.reader/pdf_render",
        ).setMethodCallHandler(PdfRenderChannelHandler())
    }
}
