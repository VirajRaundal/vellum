package com.vellum.reader.ocr

import android.content.Context
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Handler
import android.os.Looper
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.TextRecognizer
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors

class OcrChannelHandler(
    private val appContext: Context,
) : MethodChannel.MethodCallHandler {

    companion object {
        private val recognizer: TextRecognizer by lazy {
            TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
        }
        private val ocrExecutor = Executors.newSingleThreadExecutor()
    }

    private val mainHandler = Handler(Looper.getMainLooper())

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        if (call.method != "recognizePage") {
            result.notImplemented()
            return
        }

        val imagePath = call.argument<String>("imagePath")
        if (imagePath.isNullOrBlank()) {
            result.error("INVALID_ARGS", "imagePath is required", null)
            return
        }

        ocrExecutor.execute {
            try {
                val payload = runMlKitOcr(imagePath)
                mainHandler.post { result.success(payload) }
            } catch (e: Exception) {
                mainHandler.post {
                    result.error(
                        "MLKIT_OCR_ERROR",
                        e.message ?: "Offline text recognition failed",
                        null,
                    )
                }
            }
        }
    }

    private fun runMlKitOcr(imagePath: String): Map<String, Any> {
        val file = File(imagePath)
        val boundsOpts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(imagePath, boundsOpts)
        val imgWidth = boundsOpts.outWidth.coerceAtLeast(1).toDouble()
        val imgHeight = boundsOpts.outHeight.coerceAtLeast(1).toDouble()

        val image = InputImage.fromFilePath(appContext, Uri.fromFile(file))
        val visionText = Tasks.await(recognizer.process(image))

        val spans = ArrayList<Map<String, Any>>(128)
        var confidenceSum = 0.0
        var lineCount = 0

        for (block in visionText.textBlocks) {
            for (line in block.lines) {
                val lineConf = (line.confidence ?: 0.85f).toDouble().coerceIn(0.0, 1.0)
                confidenceSum += lineConf
                lineCount++

                for (element in line.elements) {
                    val text = element.text.trim()
                    if (text.isEmpty()) continue
                    val box = element.boundingBox ?: line.boundingBox ?: continue
                    val elemConf = (element.confidence ?: 0.85f).toDouble().coerceIn(0.0, 1.0)

                    spans.add(
                        mapOf(
                            "text" to text,
                            "x0" to (box.left / imgWidth).coerceIn(0.0, 1.0),
                            "y0" to (box.top / imgHeight).coerceIn(0.0, 1.0),
                            "x1" to (box.right / imgWidth).coerceIn(0.0, 1.0),
                            "y1" to (box.bottom / imgHeight).coerceIn(0.0, 1.0),
                            "confidence" to elemConf,
                        ),
                    )
                }
            }
        }

        val avgConfidence = if (lineCount > 0) confidenceSum / lineCount else 0.0
        return mapOf(
            "spans" to spans,
            "avgConfidence" to avgConfidence,
        )
    }
}
