// Draws an SVG file to a PNG of a given pixel width. Usage: swift render.swift in.svg out.png width
import AppKit

let args = CommandLine.arguments
guard args.count == 4, let image = NSImage(contentsOf: URL(fileURLWithPath: args[1])), let width = Double(args[3]) else {
    print("usage: render.swift in.svg out.png width"); exit(2)
}
let height = width * Double(image.size.height / image.size.width)
guard let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: Int(width), pixelsHigh: Int(height.rounded()), bitsPerSample: 8,
    samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
else { exit(3) }
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
image.draw(in: NSRect(x: 0, y: 0, width: width, height: height.rounded()))
NSGraphicsContext.restoreGraphicsState()
try rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: args[2]))
