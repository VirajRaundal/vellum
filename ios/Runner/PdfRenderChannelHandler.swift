import Flutter
import PDFKit
import UIKit

final class PdfRenderChannelHandler: NSObject {
    private let renderQueue = DispatchQueue(label: "com.vellum.reader.pdf_render", qos: .userInitiated)

    func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        guard call.method == "renderPageToFile",
              let args = call.arguments as? [String: Any],
              let pdfPath = args["pdfPath"] as? String,
              let pageIndex = args["pageIndex"] as? Int,
              let outPath = args["outPath"] as? String else {
            result(FlutterMethodNotImplemented)
            return
        }

        let targetWidth = max(64, (args["targetWidth"] as? NSNumber)?.intValue ?? 900)
        let jpegQuality = min(max((args["jpegQuality"] as? NSNumber)?.intValue ?? 85, 30), 95)

        let cropDict = args["cropRect"] as? [String: Any]
        let rawX0 = (cropDict?["x0"] as? NSNumber)?.doubleValue
            ?? (args["cropX0"] as? NSNumber)?.doubleValue ?? 0.0
        let rawY0 = (cropDict?["y0"] as? NSNumber)?.doubleValue
            ?? (args["cropY0"] as? NSNumber)?.doubleValue ?? 0.0
        let rawX1 = (cropDict?["x1"] as? NSNumber)?.doubleValue
            ?? (args["cropX1"] as? NSNumber)?.doubleValue ?? 1.0
        let rawY1 = (cropDict?["y1"] as? NSNumber)?.doubleValue
            ?? (args["cropY1"] as? NSNumber)?.doubleValue ?? 1.0

        let cropX0 = min(max(rawX0, 0.0), 1.0)
        let cropY0 = min(max(rawY0, 0.0), 1.0)
        let cropX1 = min(max(rawX1, min(1.0, cropX0 + 0.002)), 1.0)
        let cropY1 = min(max(rawY1, min(1.0, cropY0 + 0.002)), 1.0)

        renderQueue.async {
            autoreleasepool {
                do {
                    let payload = try self.renderPageToFileSync(
                        pdfPath: pdfPath,
                        pageIndex: pageIndex,
                        targetWidth: targetWidth,
                        cropX0: cropX0,
                        cropY0: cropY0,
                        cropX1: cropX1,
                        cropY1: cropY1,
                        outPath: outPath,
                        jpegQuality: jpegQuality
                    )
                    DispatchQueue.main.async { result(payload) }
                } catch {
                    DispatchQueue.main.async {
                        result(FlutterError(
                            code: "PDF_RENDER_ERROR",
                            message: error.localizedDescription,
                            details: nil
                        ))
                    }
                }
            }
        }
    }

    private func renderPageToFileSync(
        pdfPath: String,
        pageIndex: Int,
        targetWidth: Int,
        cropX0: Double,
        cropY0: Double,
        cropX1: Double,
        cropY1: Double,
        outPath: String,
        jpegQuality: Int
    ) throws -> [String: Any] {
        let srcUrl = URL(fileURLWithPath: pdfPath)
        guard let document = PDFDocument(url: srcUrl) else {
            throw NSError(
                domain: "PdfRenderChannelHandler",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Failed to open PDF: \(pdfPath)"]
            )
        }
        guard pageIndex >= 0, pageIndex < document.pageCount, let page = document.page(at: pageIndex) else {
            throw NSError(
                domain: "PdfRenderChannelHandler",
                code: 2,
                userInfo: [NSLocalizedDescriptionKey: "Page index \(pageIndex) out of bounds"]
            )
        }

        let bounds = page.bounds(for: .cropBox)
        let pageW = max(1.0, Double(bounds.width))
        let pageH = max(1.0, Double(bounds.height))
        let fullScale = Double(targetWidth) / pageW
        let cropLeft = cropX0 * pageW * fullScale
        let cropTop = cropY0 * pageH * fullScale
        let outW = max(1, Int(((cropX1 - cropX0) * pageW * fullScale).rounded()))
        let outH = max(1, Int(((cropY1 - cropY0) * pageH * fullScale).rounded()))

        let format = UIGraphicsImageRendererFormat()
        format.scale = 1.0
        format.opaque = true
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: outW, height: outH), format: format)
        let uiImage = renderer.image { ctx in
            let cgCtx = ctx.cgContext
            cgCtx.saveGState()
            UIColor.white.setFill()
            cgCtx.fill(CGRect(x: 0, y: 0, width: outW, height: outH))

            cgCtx.translateBy(x: -cropLeft, y: (pageH * fullScale) - cropTop)
            cgCtx.scaleBy(x: fullScale, y: -fullScale)
            cgCtx.translateBy(x: -bounds.minX, y: -bounds.minY)
            page.draw(with: .cropBox, to: cgCtx)
            cgCtx.restoreGState()
        }

        guard let jpegData = uiImage.jpegData(compressionQuality: CGFloat(jpegQuality) / 100.0) else {
            throw NSError(
                domain: "PdfRenderChannelHandler",
                code: 3,
                userInfo: [NSLocalizedDescriptionKey: "JPEG encoding failed"]
            )
        }

        let outUrl = URL(fileURLWithPath: outPath)
        try FileManager.default.createDirectory(
            at: outUrl.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try jpegData.write(to: outUrl, options: .atomic)

        return [
            "path": outUrl.path,
            "width": outW,
            "height": outH,
            "pageWidthPt": pageW,
            "pageHeightPt": pageH
        ]
    }
}
