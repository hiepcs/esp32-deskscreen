import AppKit

/// Custom button pictures: square 128 px PNGs in the bridge's images folder,
/// referenced from config.toml as `icon = "image:<file>"`.
enum ImageStore {
    static let directory = BridgeClient.supportDirectory.appendingPathComponent("images")
    static let size: CGFloat = 128

    /// Center-crops `image` to a square and saves it. Returns the `icon` value.
    static func save(_ image: NSImage) -> String? {
        guard let cg = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return nil }
        let side = min(cg.width, cg.height)
        let crop = CGRect(x: (cg.width - side) / 2, y: (cg.height - side) / 2, width: side, height: side)
        guard let square = cg.cropping(to: crop) else { return nil }
        return write { context in
            context.interpolationQuality = .high
            context.draw(square, in: CGRect(x: 0, y: 0, width: size, height: size))
        }
    }

    static func save(contentsOf url: URL) -> String? {
        NSImage(contentsOf: url).flatMap(save)
    }

    /// Renders an emoji (or any short text) in Apple's emoji font.
    static func save(emoji: String) -> String? {
        let text = emoji.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return nil }
        return write { context in
            let font = NSFont(name: "Apple Color Emoji", size: size * 0.78) ?? .systemFont(ofSize: size * 0.78)
            let string = NSAttributedString(string: text, attributes: [.font: font])
            let bounds = string.boundingRect(with: NSSize(width: size * 2, height: size * 2), options: [.usesLineFragmentOrigin])
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
            let origin = NSPoint(x: (size - bounds.width) / 2 - bounds.minX, y: (size - bounds.height) / 2 - bounds.minY)
            string.draw(at: origin)
            NSGraphicsContext.restoreGraphicsState()
        }
    }

    static func image(for file: String) -> NSImage? {
        NSImage(contentsOf: directory.appendingPathComponent(file))
    }

    private static func write(_ draw: (CGContext) -> Void) -> String? {
        let pixels = Int(size)
        guard let context = CGContext(
            data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        draw(context)
        guard let cg = context.makeImage(),
              let png = NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])
        else { return nil }
        let name = "img-\(UUID().uuidString.prefix(8).lowercased()).png"
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            try png.write(to: directory.appendingPathComponent(name))
        } catch {
            return nil
        }
        return QuickAction.imagePrefix + name
    }
}
