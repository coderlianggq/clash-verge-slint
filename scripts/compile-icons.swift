// Build checked-in native icon resources on macOS using a single SVG source.
// Run with "swift scripts/compile-icons.swift" from the repository root.
import AppKit
import Foundation

let fm = FileManager.default
let assets = URL(fileURLWithPath: fm.currentDirectoryPath).appendingPathComponent("assets")
let svg = try String(contentsOf: assets.appendingPathComponent("verge-slint.svg"), encoding: .utf8)
let staging = fm.temporaryDirectory.appendingPathComponent("verge-\(UUID().uuidString).iconset")
try fm.createDirectory(at: staging, withIntermediateDirectories: true)
defer { try? fm.removeItem(at: staging) }

func raster(_ n: Int, inset: Bool = false) -> Data {
    // Optically enlarge the mark on the smallest tray and taskbar surfaces.
    let source = n <= 32 ? svg.replacingOccurrences(of: "scale(1.04)", with: "scale(1.19)") : svg
    let vector = NSImage(data: Data(source.utf8))!
    let bitmap = NSBitmapImageRep(bitmapDataPlanes:nil, pixelsWide:n, pixelsHigh:n, bitsPerSample:8,
        samplesPerPixel:4, hasAlpha:true, isPlanar:false, colorSpaceName:.deviceRGB, bytesPerRow:0, bitsPerPixel:0)!
    NSGraphicsContext.saveGraphicsState()
    let context = NSGraphicsContext(bitmapImageRep: bitmap)!
    NSGraphicsContext.current = context
    context.imageInterpolation = .high
    let margin = inset ? (CGFloat(n) * 0.088).rounded() : 0
    let rect = NSRect(x:0, y:0, width:n, height:n).insetBy(dx:margin, dy:margin)
    vector.draw(in: rect, from: .zero, operation: .copy, fraction: 1)
    NSGraphicsContext.restoreGraphicsState()
    return bitmap.representation(using:.png, properties:[:])!
}

for width in [16,32,128,256,512] {
    for scale in [1,2] {
        let suffix = scale == 1 ? "" : "@2x"
        let path = staging.appendingPathComponent("icon_\(width)x\(width)\(suffix).png")
        try raster(width * scale, inset:true).write(to:path)
    }
}
let tool = Process()
tool.executableURL = URL(fileURLWithPath:"/usr/bin/iconutil")
tool.arguments = ["-c","icns",staging.path,"-o",assets.appendingPathComponent("icon.icns").path]
try tool.run()
tool.waitUntilExit()
guard tool.terminationStatus == 0 else { fatalError("iconutil failed") }

// PNG-backed ICO entries, with the default 32px icon first.
let sizes = [32,16,24,48,64,128,256]
var ico = Data()
func put<T: FixedWidthInteger>(_ number: T) {
    withUnsafeBytes(of: number.littleEndian) { ico.append(contentsOf: $0) }
}
put(UInt16(0)); put(UInt16(1)); put(UInt16(sizes.count))
var images = Data()
for side in sizes {
    let bytes = raster(side)
    if side == 32 || side == 128 {
        try bytes.write(to:assets.appendingPathComponent("\(side)x\(side).png"))
    }
    let dimension = UInt8(truncatingIfNeeded:side)
    put(dimension); put(dimension); put(UInt16(0)); put(UInt16(1)); put(UInt16(32))
    put(UInt32(bytes.count)); put(UInt32(6 + sizes.count * 16 + images.count))
    images.append(bytes)
}
ico.append(images)
try ico.write(to:assets.appendingPathComponent("icon.ico"))
