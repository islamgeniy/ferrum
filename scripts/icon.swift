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

func fill(_ c: CGContext, _ path: CGPath, _ top: Int, _ bottom: Int, from: CGPoint, to: CGPoint) {
    let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
                              colors: [rgb(top), rgb(bottom)] as CFArray, locations: [0, 1])!
    c.saveGState()
    c.addPath(path)
    c.clip()
    c.drawLinearGradient(gradient, start: from, end: to, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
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

/// A steel F, seen from above and cut so that its face still glows. The unit is
/// the thickness of a beam, y points up and depth away from the viewer.
let unit: CGFloat = 84, width: CGFloat = 3.6, arm: CGFloat = 2.9, depth: CGFloat = 1.3
let slant = cos(CGFloat.pi / 6)

func point(_ x: CGFloat, _ y: CGFloat, _ away: CGFloat = 0) -> CGPoint {
    CGPoint(x: 512 + unit * slant * (x + away - (width + depth) / 2),
            y: 512 + unit * (2.575 - y + (x - away) / 2))
}

func shape(_ points: [CGPoint]) -> CGPath {
    let path = CGMutablePath()
    path.addLines(between: points)
    path.closeSubpath()
    return path
}

func right(_ x: CGFloat, _ y: CGFloat) -> CGPath {
    shape([point(x, y), point(x, y + 1), point(x, y + 1, depth), point(x, y, depth)])
}

func top(_ y: CGFloat, _ from: CGFloat, _ to: CGFloat) -> CGPath {
    shape([point(from, y), point(to, y), point(to, y, depth), point(from, y, depth)])
}

/// Draw on a 1024 point canvas with the origin at the top left. The tile
/// follows the macOS icon grid: 824 points, centered.
func draw(_ c: CGContext, scale: CGFloat) {
    let tile = rounded(100, 100, 824, 824, 186)
    shadowed(c, y: 10, blur: 24, alpha: 0.32, scale: scale) {
        fill(c, tile, 0x34363F, 0x17181C, from: CGPoint(x: 0, y: 100), to: CGPoint(x: 0, y: 924))
    }
    // A thin rim keeps the tile visible on a dark Dock.
    c.saveGState()
    c.addPath(tile)
    c.clip()
    c.addPath(tile)
    c.setStrokeColor(rgb(0xFFFFFF, 0.2))
    c.setLineWidth(16)
    c.strokePath()
    c.restoreGState()

    let side = rgb(0x565B6B), light = rgb(0xA3A9BA)
    // From the back to the front, so that near faces cover far ones.
    fill(c, shape([point(1, 0), point(1, 2), point(1, 2, depth), point(1, 0, depth)]), side)
    fill(c, right(arm, 2), side)
    fill(c, top(3, 1, arm), light)
    fill(c, right(1, 3), side)
    fill(c, right(width, 4), side)
    fill(c, top(5, 0, width), light)
    let front = shape([point(0, 0), point(1, 0), point(1, 2), point(arm, 2), point(arm, 3), point(1, 3),
                       point(1, 4), point(width, 4), point(width, 5), point(0, 5)])
    fill(c, front, 0xFFC25C, 0xE8470F, from: CGPoint(x: 400, y: 280), to: CGPoint(x: 470, y: 760))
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
