import Flutter
import PDFKit
import UIKit

final class PdfRenderChannelHandler: NSObject {
    private let renderQueue = DispatchQueue(label: "com.vellum.reader.pdf_render", qos: .userInitiated)

    func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        switch call.method {
        case "renderPageToFile":
            handleRenderPageToFile(call, result)
        case "compactPdfToFile":
            handleCompactPdfToFile(call, result)
        default:
            result(FlutterMethodNotImplemented)
        }
    }

    private func handleRenderPageToFile(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        guard let args = call.arguments as? [String: Any],
              let pdfPath = args["pdfPath"] as? String,
              let pageIndex = args["pageIndex"] as? Int,
              let outPath = args["outPath"] as? String else {
            result(FlutterError(code: "INVALID_ARGS", message: "Missing pdfPath, pageIndex, or outPath", details: nil))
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

    private func handleCompactPdfToFile(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        guard let args = call.arguments as? [String: Any],
              let pdfPath = args["pdfPath"] as? String else {
            result(FlutterError(code: "INVALID_ARGS", message: "Missing pdfPath", details: nil))
            return
        }
        let outPath = (args["outPath"] as? String) ?? pdfPath
        let dpi = min(max((args["dpi"] as? NSNumber)?.intValue ?? 150, 72), 240)
        let jpegQuality = min(max((args["jpegQuality"] as? NSNumber)?.intValue ?? 72, 35), 92)

        renderQueue.async {
            autoreleasepool {
                do {
                    let payload = try self.compactPdfToFileSync(
                        pdfPath: pdfPath,
                        outPath: outPath,
                        dpi: dpi,
                        jpegQuality: jpegQuality
                    )
                    DispatchQueue.main.async { result(payload) }
                } catch {
                    DispatchQueue.main.async {
                        result(FlutterError(
                            code: "PDF_COMPACT_ERROR",
                            message: error.localizedDescription,
                            details: nil
                        ))
                    }
                }
            }
        }
    }

    private func compactPdfToFileSync(
        pdfPath: String,
        outPath: String,
        dpi: Int,
        jpegQuality: Int
    ) throws -> [String: Any] {
        let fm = FileManager.default
        let srcUrl = URL(fileURLWithPath: pdfPath)
        let attrs = try fm.attributesOfItem(atPath: pdfPath)
        let originalBytes = (attrs[.size] as? NSNumber)?.int64Value ?? 0

        let outUrl = URL(fileURLWithPath: outPath)
        try fm.createDirectory(at: outUrl.deletingLastPathComponent(), withIntermediateDirectories: true)
        let tmpUrl = URL(fileURLWithPath: outPath + ".compact.tmp")
        try? fm.removeItem(at: tmpUrl)

        guard let document = PDFDocument(url: srcUrl), document.pageCount > 0 else {
            throw NSError(
                domain: "PdfRenderChannelHandler",
                code: 4,
                userInfo: [NSLocalizedDescriptionKey: "Failed opening PDF for compaction"]
            )
        }

        let pageCount = document.pageCount
        let scale = Double(dpi) / 72.0
        var outData = Data()
        outData.append(contentsOf: [0x25, 0x50, 0x44, 0x46, 0x2D, 0x31, 0x2E, 0x34, 0x0A, 0x25, 0xE2, 0xE3, 0xCF, 0xD3, 0x0A])

        var offsets: [Int] = [0, 0, 0]
        var kids: [String] = []

        do {
            for i in 0..<pageCount {
                guard let page = document.page(at: i) else { continue }
                let pageObjId = 3 + i * 3
                let contentObjId = 4 + i * 3
                let imgObjId = 5 + i * 3
                kids.append("\(pageObjId) 0 R")

                let bounds = page.bounds(for: .cropBox)
                let wPt = max(1, Int(bounds.width.rounded()))
                let hPt = max(1, Int(bounds.height.rounded()))
                let outW = min(max(Int((Double(wPt) * scale).rounded()), 480), 1600)
                let effScale = Double(outW) / Double(wPt)
                let outH = max(1, Int((Double(hPt) * effScale).rounded()))

                let jpegData: Data = try autoreleasepool {
                    let format = UIGraphicsImageRendererFormat()
                    format.scale = 1.0
                    format.opaque = true
                    let renderer = UIGraphicsImageRenderer(size: CGSize(width: outW, height: outH), format: format)
                    let img = renderer.image { ctx in
                        let cg = ctx.cgContext
                        cg.saveGState()
                        UIColor.white.setFill()
                        cg.fill(CGRect(x: 0, y: 0, width: outW, height: outH))
                        cg.translateBy(x: 0, y: Double(hPt) * effScale)
                        cg.scaleBy(x: effScale, y: -effScale)
                        cg.translateBy(x: -bounds.minX, y: -bounds.minY)
                        page.draw(with: .cropBox, to: cg)
                        cg.restoreGState()
                    }
                    guard let data = img.jpegData(compressionQuality: CGFloat(jpegQuality) / 100.0) else {
                        throw NSError(domain: "PdfRenderChannelHandler", code: 5, userInfo: [NSLocalizedDescriptionKey: "JPEG encode failed"])
                    }
                    return data
                }

                offsets.append(outData.count)
                outData.append(Data("\(pageObjId) 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 \(wPt) \(hPt)] /Resources << /XObject << /Im1 \(imgObjId) 0 R >> >> /Contents \(contentObjId) 0 R >>\nendobj\n".utf8))

                let cmd = "q \(wPt) 0 0 \(hPt) 0 0 cm /Im1 Do Q\n"
                offsets.append(outData.count)
                outData.append(Data("\(contentObjId) 0 obj\n<< /Length \(cmd.utf8.count) >>\nstream\n\(cmd)endstream\nendobj\n".utf8))

                offsets.append(outData.count)
                outData.append(Data("\(imgObjId) 0 obj\n<< /Type /XObject /Subtype /Image /Width \(outW) /Height \(outH) /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length \(jpegData.count) >>\nstream\n".utf8))
                outData.append(jpegData)
                outData.append(Data("\nendstream\nendobj\n".utf8))
            }

            offsets[1] = outData.count
            outData.append(Data("1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".utf8))

            offsets[2] = outData.count
            outData.append(Data("2 0 obj\n<< /Type /Pages /Count \(kids.count) /Kids [\(kids.joined(separator: " "))] >>\nendobj\n".utf8))

            let xrefOffset = outData.count
            outData.append(Data("xref\n0 \(offsets.count)\n0000000000 65535 f \n".utf8))
            for idx in 1..<offsets.count {
                outData.append(Data(String(format: "%010d 00000 n \n", offsets[idx]).utf8))
            }
            outData.append(Data("trailer\n<< /Size \(offsets.count) /Root 1 0 R >>\nstartxref\n\(xrefOffset)\n%%EOF\n".utf8))

            try outData.write(to: tmpUrl, options: .atomic)
            let compactedBytes = Int64(outData.count)
            let shouldReplace = compactedBytes > 0 && (originalBytes == 0 || compactedBytes < originalBytes)
            if shouldReplace {
                if fm.fileExists(atPath: outUrl.path) {
                    try fm.removeItem(at: outUrl)
                }
                try fm.moveItem(at: tmpUrl, to: outUrl)
            } else {
                try? fm.removeItem(at: tmpUrl)
            }

            return [
                "originalBytes": originalBytes,
                "compactedBytes": shouldReplace ? compactedBytes : originalBytes,
                "replaced": shouldReplace,
                "pageCount": pageCount
            ]
        } catch {
            try? fm.removeItem(at: tmpUrl)
            throw error
        }
    }
}
