// swift-tools-version:5.10
// Deskscreen.app — configures the deskscreen panel through deskscreen-bridge.
// Build and install with ./build.sh (no Xcode needed).
import PackageDescription

let package = Package(
    name: "Deskscreen",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "Deskscreen", path: "Sources/Deskscreen"),
        .testTarget(name: "DeskscreenTests", dependencies: ["Deskscreen"], path: "Tests/DeskscreenTests"),
    ]
)
