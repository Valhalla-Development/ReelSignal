import AppKit

let width = 600
let height = 340
let scale = Int(CommandLine.arguments[2]) ?? 1
let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width * scale, pixelsHigh: height * scale,
                             bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                             colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
let context = NSGraphicsContext(bitmapImageRep: bitmap)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = context
context.cgContext.scaleBy(x: CGFloat(scale), y: CGFloat(scale))

let canvas = NSRect(x: 0, y: 0, width: width, height: height)
let pale = NSColor(srgbRed: 0.94, green: 0.95, blue: 1, alpha: 1)
let soft = NSColor(srgbRed: 0.83, green: 0.84, blue: 0.98, alpha: 1)
NSGradient(starting: pale, ending: soft)!.draw(in: canvas, angle: -62)
let ink = NSColor(srgbRed: 0.13, green: 0.12, blue: 0.28, alpha: 1)
let purple = NSColor(srgbRed: 0.33, green: 0.28, blue: 0.70, alpha: 1)

func drawCentered(_ content: String, font: NSFont, color: NSColor, y: CGFloat) {
    let text = NSAttributedString(string: content, attributes: [.font: font, .foregroundColor: color])
    text.draw(at: NSPoint(x: (CGFloat(width) - text.size().width) / 2, y: y))
}

drawCentered("ReelSignal", font: .systemFont(ofSize: 32, weight: .semibold), color: ink, y: 255)

let arrow = NSBezierPath()
arrow.move(to: NSPoint(x: 268, y: 150))
arrow.line(to: NSPoint(x: 332, y: 150))
arrow.move(to: NSPoint(x: 319, y: 163))
arrow.line(to: NSPoint(x: 332, y: 150))
arrow.line(to: NSPoint(x: 319, y: 137))
arrow.lineWidth = 3
arrow.lineCapStyle = .round
arrow.lineJoinStyle = .round
purple.setStroke()
arrow.stroke()

drawCentered(CommandLine.arguments[3], font: .systemFont(ofSize: 11, weight: .medium),
             color: ink.withAlphaComponent(0.72), y: 32)
NSGraphicsContext.restoreGraphicsState()
try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
