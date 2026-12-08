import Flutter
import Vision
import UIKit

final class OcrChannelHandler: NSObject {
    private let ocrQueue = DispatchQueue(label: "com.vellum.ocr.vision", qos: .userInitiated)

    func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        guard call.method == "recognizePage",
              let args = call.arguments as? [String: Any],
              let imagePath = args["imagePath"] as? String else {
            result(FlutterMethodNotImplemented)
            return
        }

        let languages = args["languages"] as? [String] ?? ["en-US"]
        let accurate = args["accurate"] as? Bool ?? true

        ocrQueue.async {
            autoreleasepool {
                do {
                    let payload = try self.runVisionOcr(
                        fileUrl: URL(fileURLWithPath: imagePath),
                        languages: languages,
                        accurate: accurate
                    )
                    DispatchQueue.main.async { result(payload) }
                } catch {
                    DispatchQueue.main.async {
                        result(FlutterError(
                            code: "VISION_OCR_ERROR",
                            message: error.localizedDescription,
                            details: nil
                        ))
                    }
                }
            }
        }
    }

    private func runVisionOcr(
        fileUrl: URL,
        languages: [String],
        accurate: Bool
    ) throws -> [String: Any] {
        var extractedSpans: [[String: Any]] = []
        var confidenceSum: Double = 0.0
        var lineCount: Int = 0

        let request = VNRecognizeTextRequest { req, _ in
            guard let observations = req.results as? [VNRecognizedTextObservation] else { return }
            let wordRegex = try? NSRegularExpression(pattern: "\\S+")

            for obs in observations {
                guard let candidate = obs.topCandidates(1).first else { continue }
                let lineText = candidate.string
                confidenceSum += Double(candidate.confidence)
                lineCount += 1

                let nsLine = lineText as NSString
                let matches = wordRegex?.matches(
                    in: lineText,
                    range: NSRange(location: 0, length: nsLine.length)
                ) ?? []

                for match in matches {
                    guard let swiftRange = Range(match.range, in: lineText) else { continue }
                    let word = String(lineText[swiftRange])
                    let visionRect = (try? candidate.boundingBox(for: swiftRange)?.boundingBox)
                        ?? obs.boundingBox

                    // Flip Vision bottom-left [0..1] -> Vellum top-left [0..1]
                    extractedSpans.append([
                        "text": word,
                        "x0": Double(visionRect.origin.x).clamped01(),
                        "y0": Double(1.0 - (visionRect.origin.y + visionRect.size.height)).clamped01(),
                        "x1": Double(visionRect.origin.x + visionRect.size.width).clamped01(),
                        "y1": Double(1.0 - visionRect.origin.y).clamped01(),
                        "confidence": Double(candidate.confidence)
                    ])
                }
            }
        }

        request.recognitionLevel = accurate ? .accurate : .fast
        request.usesLanguageCorrection = true
        if #available(iOS 16.0, *) {
            request.automaticallyDetectsLanguage = true
            request.revision = VNRecognizeTextRequestRevision3
        } else {
            request.recognitionLanguages = languages
        }

        let handler = VNImageRequestHandler(url: fileUrl, options: [:])
        try handler.perform([request])

        return [
            "spans": extractedSpans,
            "avgConfidence": lineCount > 0 ? (confidenceSum / Double(lineCount)) : 0.0
        ]
    }
}

private extension Double {
    func clamped01() -> Double { min(max(self, 0.0), 1.0) }
}
