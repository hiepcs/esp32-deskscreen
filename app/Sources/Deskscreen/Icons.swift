import CoreText
import Foundation
import SwiftUI

/// The Material Symbols subset shared with the firmware (assets/icons).
enum Icons {
    struct Icon: Identifiable, Hashable {
        let name: String
        let glyph: String
        var id: String { name }
    }

    static let all: [Icon] = {
        guard let url = Bundle.main.url(forResource: "icons", withExtension: "tsv"),
              let text = try? String(contentsOf: url, encoding: .utf8)
        else { return [] }
        return parse(text)
    }()

    static func parse(_ tsv: String) -> [Icon] {
        tsv.split(separator: "\n").compactMap { line in
            let parts = line.split(separator: "\t")
            guard parts.count == 2, let code = UInt32(parts[1], radix: 16),
                  let scalar = Unicode.Scalar(code)
            else { return nil }
            return Icon(name: String(parts[0]), glyph: String(Character(scalar)))
        }
    }

    static func glyph(_ name: String) -> String {
        all.first { $0.name == name }?.glyph ?? "?"
    }

    private static var fontName = "MaterialSymbolsRounded-Regular"

    static func registerFont() {
        guard let url = Bundle.main.url(forResource: "MaterialSymbolsSubset", withExtension: "ttf")
        else { return }
        CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        if let descriptors = CTFontManagerCreateFontDescriptorsFromURL(url as CFURL) as? [CTFontDescriptor],
           let first = descriptors.first,
           let name = CTFontDescriptorCopyAttribute(first, kCTFontNameAttribute) as? String {
            fontName = name
        }
    }

    static func font(size: CGFloat) -> Font {
        .custom(fontName, fixedSize: size)
    }
}

extension Color {
    init(rgb: UInt32) {
        self.init(
            red: Double((rgb >> 16) & 0xFF) / 255,
            green: Double((rgb >> 8) & 0xFF) / 255,
            blue: Double(rgb & 0xFF) / 255)
    }
}

/// View-local state without `@State`, whose macro plugin ships only with Xcode
/// (this app builds with the Command Line Tools).
final class Local<Value>: ObservableObject {
    @Published var value: Value
    init(_ value: Value) { self.value = value }
}
