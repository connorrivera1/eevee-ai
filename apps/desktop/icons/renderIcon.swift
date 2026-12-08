// Renders icon.source.html to a transparent 1024×1024 PNG via WKWebView,
// then writes every size the bundle needs plus icon.icns.
//
// Run from apps/desktop/icons:  swift renderIcon.swift
//
// WKWebView is used rather than a drawing library so the icon is generated
// from the same CSS the app's ring is built with — the mark cannot drift
// from the product's own resting face.
import AppKit
import WebKit

let dir = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let wantsSmall = CommandLine.arguments.contains("--small")
let source = dir.appendingPathComponent("icon.source.html")
let master = dir.appendingPathComponent(wantsSmall ? "icon.small.png" : "icon.png")

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

let config = WKWebViewConfiguration()
let webView = WKWebView(frame: NSRect(x: 0, y: 0, width: 1024, height: 1024), configuration: config)
webView.setValue(false, forKey: "drawsBackground")

// On-screen: an offscreen WKWebView starves rendering (see HUD-STATE H-D14).
let window = NSWindow(
    contentRect: NSRect(x: 40, y: 40, width: 1024, height: 1024),
    styleMask: [.borderless], backing: .buffered, defer: false
)
window.backgroundColor = .clear
window.isOpaque = false
window.contentView = webView
window.orderFrontRegardless()

func fail(_ message: String) -> Never {
    FileHandle.standardError.write("render failed: \(message)\n".data(using: .utf8)!)
    exit(1)
}

final class Delegate: NSObject, WKNavigationDelegate {
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { capture(webView) }
    }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        fail("navigation: \(error)")
    }
}

func capture(_ webView: WKWebView) {
    let snapConfig = WKSnapshotConfiguration()
    snapConfig.afterScreenUpdates = true
    webView.takeSnapshot(with: snapConfig) { image, error in
        guard let image, let tiff = image.tiffRepresentation,
              let rep = NSBitmapImageRep(data: tiff) else {
            fail("snapshot: \(String(describing: error))")
        }
        // The backing store is Retina; resample to exactly 1024.
        let target = NSImage(size: NSSize(width: 1024, height: 1024))
        target.lockFocus()
        NSGraphicsContext.current?.imageInterpolation = .high
        rep.draw(in: NSRect(x: 0, y: 0, width: 1024, height: 1024))
        target.unlockFocus()
        guard let outTiff = target.tiffRepresentation,
              let outRep = NSBitmapImageRep(data: outTiff),
              let png = outRep.representation(using: .png, properties: [:]) else {
            fail("encode")
        }
        do { try png.write(to: master) } catch { fail("write: \(error)") }
        print("wrote \(master.lastPathComponent) at 1024×1024")
        exit(0)
    }
}

let delegate = Delegate()
webView.navigationDelegate = delegate
let url = wantsSmall
    ? URL(string: source.absoluteString + "?small")!
    : source
webView.loadFileURL(url, allowingReadAccessTo: dir)
DispatchQueue.main.asyncAfter(deadline: .now() + 45) { fail("timeout") }
app.run()
