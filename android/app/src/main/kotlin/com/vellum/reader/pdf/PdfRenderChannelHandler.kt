package com.vellum.reader.pdf

import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.pdf.PdfRenderer
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.Executors
import kotlin.math.max
import kotlin.math.min

class PdfRenderChannelHandler : MethodChannel.MethodCallHandler {
    private val executor = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        if (call.method != "renderPageToFile") {
            result.notImplemented()
            return
        }

        val pdfPath = call.argument<String>("pdfPath")
        val pageIndex = call.argument<Int>("pageIndex")
        val targetWidth = call.argument<Int>("targetWidth") ?: 900
        val outPath = call.argument<String>("outPath")
        val jpegQuality = (call.argument<Int>("jpegQuality") ?: 85).coerceIn(30, 95)

        val cropMap = call.argument<Map<String, Any>>("cropRect")
        val cropX0 = (cropMap?.get("x0") as? Number ?: call.argument<Number>("cropX0") ?: 0.0)
            .toFloat().coerceIn(0f, 1f)
        val cropY0 = (cropMap?.get("y0") as? Number ?: call.argument<Number>("cropY0") ?: 0.0)
            .toFloat().coerceIn(0f, 1f)
        val cropX1 = (cropMap?.get("x1") as? Number ?: call.argument<Number>("cropX1") ?: 1.0)
            .toFloat().coerceIn(min(1f, cropX0 + 0.002f), 1f)
        val cropY1 = (cropMap?.get("y1") as? Number ?: call.argument<Number>("cropY1") ?: 1.0)
            .toFloat().coerceIn(min(1f, cropY0 + 0.002f), 1f)

        if (pdfPath.isNullOrBlank() || pageIndex == null || outPath.isNullOrBlank()) {
            result.error("INVALID_ARGS", "Missing pdfPath, pageIndex, or outPath", null)
            return
        }

        executor.execute {
            try {
                val payload = renderPageToFileSync(
                    pdfPath = pdfPath,
                    pageIndex = pageIndex,
                    targetWidth = max(64, targetWidth),
                    cropX0 = cropX0,
                    cropY0 = cropY0,
                    cropX1 = cropX1,
                    cropY1 = cropY1,
                    outPath = outPath,
                    jpegQuality = jpegQuality,
                )
                mainHandler.post { result.success(payload) }
            } catch (t: Throwable) {
                mainHandler.post {
                    result.error(
                        "PDF_RENDER_ERROR",
                        t.message ?: t.javaClass.simpleName,
                        null,
                    )
                }
            }
        }
    }

    private fun renderPageToFileSync(
        pdfPath: String,
        pageIndex: Int,
        targetWidth: Int,
        cropX0: Float,
        cropY0: Float,
        cropX1: Float,
        cropY1: Float,
        outPath: String,
        jpegQuality: Int,
    ): Map<String, Any> {
        val srcFile = File(pdfPath)
        require(srcFile.exists()) { "PDF does not exist: $pdfPath" }

        val outFile = File(outPath)
        outFile.parentFile?.mkdirs()
        val tmpFile = File("${outFile.absolutePath}.tmp")

        val pfd = ParcelFileDescriptor.open(srcFile, ParcelFileDescriptor.MODE_READ_ONLY)
        pfd.use { descriptor ->
            PdfRenderer(descriptor).use { renderer ->
                require(pageIndex in 0 until renderer.pageCount) {
                    "Page index $pageIndex out of bounds (total ${renderer.pageCount})"
                }
                renderer.openPage(pageIndex).use { page ->
                    val pageWidthPt = page.width.toDouble()
                    val pageHeightPt = page.height.toDouble()
                    val fullScale = targetWidth.toFloat() / max(1, page.width).toFloat()
                    val cropLeft = cropX0 * page.width * fullScale
                    val cropTop = cropY0 * page.height * fullScale
                    val outW = ((cropX1 - cropX0) * page.width * fullScale).toInt().coerceAtLeast(1)
                    val outH = ((cropY1 - cropY0) * page.height * fullScale).toInt().coerceAtLeast(1)

                    val bmp = Bitmap.createBitmap(outW, outH, Bitmap.Config.ARGB_8888)
                    try {
                        bmp.eraseColor(Color.WHITE)
                        val matrix = Matrix().apply {
                            postScale(fullScale, fullScale)
                            postTranslate(-cropLeft, -cropTop)
                        }
                        page.render(bmp, null, matrix, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                        FileOutputStream(tmpFile).use { fos ->
                            bmp.compress(Bitmap.CompressFormat.JPEG, jpegQuality, fos)
                        }
                        if (outFile.exists()) {
                            outFile.delete()
                        }
                        if (!tmpFile.renameTo(outFile)) {
                            tmpFile.copyTo(outFile, overwrite = true)
                            tmpFile.delete()
                        }
                    } finally {
                        bmp.recycle()
                    }

                    return mapOf(
                        "path" to outFile.absolutePath,
                        "width" to outW,
                        "height" to outH,
                        "pageWidthPt" to pageWidthPt,
                        "pageHeightPt" to pageHeightPt,
                    )
                }
            }
        }
    }
}
