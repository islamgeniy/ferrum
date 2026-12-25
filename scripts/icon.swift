// Draws assets/Ferrum.icns. Run `swift scripts/icon.swift` from the repository root on macOS.
import AppKit
import SwiftUI

func rgb(_ hex: Int, _ alpha: CGFloat = 1) -> CGColor {
    let part = { (shift: Int) in CGFloat(hex >> shift & 255) / 255 }
    return CGColor(srgbRed: part(16), green: part(8), blue: part(0), alpha: alpha)
}

func rounded(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat, _ radius: CGFloat) -> CGPath {
    Path(roundedRect: CGRect(x: x, y: y, width: width, height: height),
         cornerRadius: min(radius, width / 2, height / 2), style: .continuous).cgPath
}

func fill(_ c: CGContext, _ path: CGPath, _ color: CGColor) {
    c.addPath(path)
    c.setFillColor(color)
    c.fillPath()
}

func fill(_ c: CGContext, _ path: CGPath, top: Int, bottom: Int) {
    let box = path.boundingBox
    let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
                              colors: [rgb(top), rgb(bottom)] as CFArray, locations: [0, 1])!
    c.saveGState()
    c.addPath(path)
    c.clip()
    c.drawLinearGradient(gradient, start: CGPoint(x: 0, y: box.minY), end: CGPoint(x: 0, y: box.maxY), options: [])
    c.restoreGState()
}

/// Shadows ignore the canvas transform, so scale them here.
func shadowed(_ c: CGContext, y: CGFloat, blur: CGFloat, alpha: CGFloat, scale: CGFloat, _ body: () -> Void) {
    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -y * scale), blur: blur * scale, color: rgb(0x0B0D24, alpha))
    c.beginTransparencyLayer(auxiliaryInfo: nil)
    body()
    c.endTransparencyLayer()
    c.restoreGState()
}

/// Draw on a 1024 point canvas with the origin at the top left. The tile
/// follows the macOS icon grid: 824 points, centered.
func draw(_ c: CGContext, scale: CGFloat) {
    let indigo = rgb(0x4147BF) // The app's selection color.
    shadowed(c, y: 10, blur: 24, alpha: 0.32, scale: scale) {
        fill(c, rounded(100, 100, 824, 824, 186), top: 0x666DF0, bottom: 0x343AAE)
    }
    shadowed(c, y: 14, blur: 30, alpha: 0.28, scale: scale) {
        let back = rounded(232, 296, 262, 160, 46).union(rounded(232, 350, 560, 380, 50))
        fill(c, back, top: 0xC3C7F8, bottom: 0xAEB3F0)
        fill(c, rounded(232, 412, 560, 330, 50), top: 0xFFFFFF, bottom: 0xF1F2FC)
    }
    for (row, length) in [246, 312, 189].enumerated() {
        let y = 486 + 91 * CGFloat(row)
        let selected = row == 1
        if selected { fill(c, rounded(276, y - 41, 472, 82, 28), indigo) }
        let ink = selected ? rgb(0xFFFFFF) : rgb(0xA9AEDB)
        fill(c, rounded(302, y - 16, 32, 32, 10), ink)
        fill(c, rounded(358, y - 12, CGFloat(length), 24, 12), ink)
    }
}

func png(_ pixels: Int) -> Data {
    let c = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    let scale = CGFloat(pixels) / 1024
    c.translateBy(x: 0, y: CGFloat(pixels))
    c.scaleBy(x: scale, y: -scale)
    draw(c, scale: scale)
    return NSBitmapImageRep(cgImage: c.makeImage()!).representation(using: .png, properties: [:])!
}

let set = FileManager.default.temporaryDirectory.appendingPathComponent("Ferrum-\(UUID().uuidString).iconset")
try FileManager.default.createDirectory(at: set, withIntermediateDirectories: false)
defer { try? FileManager.default.removeItem(at: set) }
// Leave out 16 and 32 pixels. macOS 27 puts icons that include them in a dark
// frame at those sizes, and scales the 64 pixel drawing down cleanly instead.
for (name, pixels) in [("32x32@2x", 64), ("128x128", 128), ("128x128@2x", 256), ("256x256", 256),
                       ("256x256@2x", 512), ("512x512", 512), ("512x512@2x", 1024)] {
    try png(pixels).write(to: set.appendingPathComponent("icon_\(name).png"))
}
let pack = try Process.run(URL(fileURLWithPath: "/usr/bin/iconutil"),
                           arguments: ["-c", "icns", set.path, "-o", "assets/Ferrum.icns"])
pack.waitUntilExit()
precondition(pack.terminationStatus == 0, "iconutil failed")
