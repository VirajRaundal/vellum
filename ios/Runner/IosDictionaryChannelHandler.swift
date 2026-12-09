import Flutter
import UIKit

final class IosDictionaryChannelHandler: NSObject {
    func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        switch call.method {
        case "hasDefinition":
            guard let args = call.arguments as? [String: Any],
                  let term = args["term"] as? String else {
                result(false)
                return
            }
            result(UIReferenceLibraryViewController.dictionaryHasDefinition(forTerm: term))

        case "openSystemDictionary":
            guard let args = call.arguments as? [String: Any],
                  let term = args["term"] as? String else {
                result(FlutterError(code: "INVALID_ARGS", message: "Missing term", details: nil))
                return
            }
            DispatchQueue.main.async {
                guard let rootVc = Self.topViewController() else {
                    result(false)
                    return
                }
                let dictVc = UIReferenceLibraryViewController(term: term)
                rootVc.present(dictVc, animated: true) {
                    result(true)
                }
            }

        default:
            result(FlutterMethodNotImplemented)
        }
    }

    private static func topViewController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let keyWindow = scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? scenes.first?.windows.first
        var top = keyWindow?.rootViewController
        while let presented = top?.presentedViewController {
            top = presented
        }
        return top
    }
}
