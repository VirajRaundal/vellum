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
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.charset.StandardCharsets
import java.util.Locale
import java.util.concurrent.Executors
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

class PdfRenderChannelHandler : MethodChannel.MethodCallHandler {
    private val executor = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "renderPageToFile" -> handleRenderPageToFile(call, result)
            "compactPdfToFile" -> handleCompactPdfToFile(call, result)
            else -> result.notImplemented()
        }
    }

    private fun handleRenderPageToFile(call: MethodCall, result: MethodChannel.Result) {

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

    private fun handleCompactPdfToFile(call: MethodCall, result: MethodChannel.Result) {
        val pdfPath = call.argument<String>("pdfPath")
        val outPath = call.argument<String>("outPath") ?: pdfPath
        val dpi = (call.argument<Int>("dpi") ?: 150).coerceIn(72, 240)
        val jpegQuality = (call.argument<Int>("jpegQuality") ?: 72).coerceIn(35, 92)

        if (pdfPath.isNullOrBlank() || outPath.isNullOrBlank()) {
            result.error("INVALID_ARGS", "Missing pdfPath or outPath", null)
            return
        }

        executor.execute {
            try {
                val payload = compactPdfToFileSync(
                    pdfPath = pdfPath,
                    outPath = outPath,
                    dpi = dpi,
                    jpegQuality = jpegQuality,
                )
                mainHandler.post { result.success(payload) }
            } catch (t: Throwable) {
                mainHandler.post {
                    result.error(
                        "PDF_COMPACT_ERROR",
                        t.message ?: t.javaClass.simpleName,
                        null,
                    )
                }
            }
        }
    }

    private fun compactPdfToFileSync(
        pdfPath: String,
        outPath: String,
        dpi: Int,
        jpegQuality: Int,
    ): Map<String, Any> {
        val srcFile = File(pdfPath)
        require(srcFile.exists()) { "PDF does not exist: $pdfPath" }
        val originalBytes = srcFile.length()

        val outFile = File(outPath)
        outFile.parentFile?.mkdirs()
        val tmpFile = File("${outFile.absolutePath}.compact.tmp")
        if (tmpFile.exists()) {
            tmpFile.delete()
        }

        var pageCount = 0
        try {
            val scale = dpi / 72.0f
            val offsets = ArrayList<Long>()
            val kidRefs = StringBuilder()

            val pfd = ParcelFileDescriptor.open(srcFile, ParcelFileDescriptor.MODE_READ_ONLY)
            pfd.use { descriptor ->
                PdfRenderer(descriptor).use { renderer ->
                    pageCount = renderer.pageCount
                    require(pageCount > 0) { "PDF has zero pages" }

                    BufferedOutputStream(FileOutputStream(tmpFile), 64 * 1024).use { bos ->
                        var pos = 0L
                        fun writeBytes(bytes: ByteArray) {
                            bos.write(bytes)
                            pos += bytes.size
                        }
                        fun writeAscii(s: String) {
                            writeBytes(s.toByteArray(StandardCharsets.US_ASCII))
                        }

                        // Binary header comment + reserve slots for 1 (Catalog) and 2 (Pages)
                        writeBytes("%PDF-1.4\n%\u00E2\u00E3\u00CF\u00D3\n".toByteArray(StandardCharsets.ISO_8859_1))
                        offsets.add(0L) // obj 0 (unused placeholder)
                        offsets.add(0L) // obj 1 (Catalog, written at end)
                        offsets.add(0L) // obj 2 (Pages, written at end)

                        for (i in 0 until pageCount) {
                            val pageObjId = 3 + i * 3
                            val contentObjId = 4 + i * 3
                            val imgObjId = 5 + i * 3
                            if (i > 0) kidRefs.append(' ')
                            kidRefs.append("$pageObjId 0 R")

                            renderer.openPage(i).use { page ->
                                val wPt = max(1, page.width)
                                val hPt = max(1, page.height)
                                val rawOutW = (wPt * scale).roundToInt().coerceIn(480, 1600)
                                val effScale = rawOutW.toFloat() / wPt.toFloat()
                                val outH = (hPt * effScale).roundToInt().coerceAtLeast(1)

                                val bmp = Bitmap.createBitmap(rawOutW, outH, Bitmap.Config.ARGB_8888)
                                val jpegBytes: ByteArray
                                try {
                                    bmp.eraseColor(Color.WHITE)
                                    val matrix = Matrix().apply { postScale(effScale, effScale) }
                                    page.render(bmp, null, matrix, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                                    val baos = ByteArrayOutputStream(64 * 1024)
                                    bmp.compress(Bitmap.CompressFormat.JPEG, jpegQuality, baos)
                                    jpegBytes = baos.toByteArray()
                                } finally {
                                    bmp.recycle()
                                }

                                // Page object
                                offsets.add(pos)
                                writeAscii(
                                    "$pageObjId 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 $wPt $hPt] " +
                                        "/Resources << /XObject << /Im1 $imgObjId 0 R >> >> " +
                                        "/Contents $contentObjId 0 R >>\nendobj\n"
                                )

                                // Page content stream
                                val cmd = String.format(Locale.US, "q %d 0 0 %d 0 0 cm /Im1 Do Q\n", wPt, hPt)
                                offsets.add(pos)
                                writeAscii(
                                    "$contentObjId 0 obj\n<< /Length ${cmd.length} >>\nstream\n${cmd}endstream\nendobj\n"
                                )

                                // JPEG Image XObject stream
                                offsets.add(pos)
                                writeAscii(
                                    "$imgObjId 0 obj\n<< /Type /XObject /Subtype /Image " +
                                        "/Width $rawOutW /Height $outH " +
                                        "/ColorSpace /DeviceRGB /BitsPerComponent 8 " +
                                        "/Filter /DCTDecode /Length ${jpegBytes.size} >>\nstream\n"
                                )
                                writeBytes(jpegBytes)
                                writeAscii("\nendstream\nendobj\n")
                            }
                        }

                        // Obj 1: Catalog
                        offsets[1] = pos
                        writeAscii("1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n")

                        // Obj 2: Pages
                        offsets[2] = pos
                        writeAscii("2 0 obj\n<< /Type /Pages /Count $pageCount /Kids [$kidRefs] >>\nendobj\n")

                        val xrefOffset = pos
                        val totalObjs = offsets.size
                        writeAscii("xref\n0 $totalObjs\n")
                        writeAscii("0000000000 65535 f \n")
                        for (idx in 1 until totalObjs) {
                            writeAscii(String.format(Locale.US, "%010d 00000 n \n", offsets[idx]))
                        }
                        writeAscii("trailer\n<< /Size $totalObjs /Root 1 0 R >>\nstartxref\n$xrefOffset\n%%EOF\n")
                        bos.flush()
                    }
                }
            }

            val compactedBytes = tmpFile.length()
            val shouldReplace = compactedBytes in 1 until originalBytes
            if (shouldReplace) {
                if (outFile.exists()) {
                    outFile.delete()
                }
                if (!tmpFile.renameTo(outFile)) {
                    tmpFile.copyTo(outFile, overwrite = true)
                    tmpFile.delete()
                }
            } else {
                tmpFile.delete()
            }

            return mapOf(
                "originalBytes" to originalBytes,
                "compactedBytes" to if (shouldReplace) outFile.length() else originalBytes,
                "replaced" to shouldReplace,
                "pageCount" to pageCount,
            )
        } catch (t: Throwable) {
            if (tmpFile.exists()) {
                tmpFile.delete()
            }
            throw t
        }
    }
}
