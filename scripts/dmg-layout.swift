// Draw the Finder installer layout at both display scales with native macOS fonts.
import AppKit
import Foundation

let size = NSSize(width: 640, height: 340)
let bounds = NSRect(origin: .zero, size: size)
let image = NSImage(size: size)

func color(_ rgb: UInt32) -> NSColor {
    return NSColor(srgbRed: CGFloat((rgb >> 16) & 255) / 255,
                   green: CGFloat((rgb >> 8) & 255) / 255,
                   blue: CGFloat(rgb & 255) / 255, alpha: 1)
}

func label(_ text: String, _ y: CGFloat, _ weight: NSFont.Weight, _ fontSize: CGFloat, _ rgb: UInt32) {
    let line = NSAttributedString(string: text, attributes: [
        .font: NSFont.systemFont(ofSize: fontSize, weight: weight),
        .foregroundColor: color(rgb)
    ])
    let textSize = line.size()
    line.draw(at: NSPoint(x: ((size.width - textSize.width) / 2).rounded(),
                          y: (size.height - y - textSize.height / 2).rounded()))
}

for scale in [1, 2] {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 640 * scale,
        pixelsHigh: 340 * scale, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)!
    NSGradient(colors: [color(0xE7FAF8), color(0xFCFEFF), color(0xEBF2FF)])!
        .draw(in: bounds, angle: -60)
    label("安装 Clash Verge Slint", 48, .semibold, 23, 0x142D49)
    label("将左侧的应用图标拖到右侧的「应用程序」文件夹", 290, .regular, 15, 0x405A70)
    let arrow = NSBezierPath()
    arrow.lineWidth = 5
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.move(to: NSPoint(x: 282, y: 182))
    arrow.line(to: NSPoint(x: 358, y: 182))
    arrow.move(to: NSPoint(x: 341, y: 199))
    arrow.line(to: NSPoint(x: 358, y: 182))
    arrow.line(to: NSPoint(x: 341, y: 165))
    color(0x078BBE).setStroke()
    arrow.stroke()
    NSGraphicsContext.restoreGraphicsState()
    image.addRepresentation(rep)
}
try image.tiffRepresentation!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
