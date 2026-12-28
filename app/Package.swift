// swift-tools-version:6.0
import PackageDescription
import Foundation

// The Rust core (crates/anycu-ffi) is built first by scripts/build-app.sh,
// which passes its folder in ANYCU_RUST_LIB.
let rustLib = Context.environment["ANYCU_RUST_LIB"] ?? "../target/release"

let package = Package(
    name: "AnyCU",
    platforms: [.macOS("26.0")],
    products: [.executable(name: "AnyCU", targets: ["AnyCU"])],
    targets: [
        .target(name: "CAnyCU", path: "Sources/CAnyCU"),
        .executableTarget(
            name: "AnyCU",
            dependencies: ["CAnyCU"],
            path: "Sources/AnyCU",
            swiftSettings: [.swiftLanguageMode(.v5)],
            linkerSettings: [
                .unsafeFlags(["-L", rustLib]),
                .linkedLibrary("anycu_ffi"),
                .linkedFramework("AppKit"),
                .linkedFramework("ApplicationServices"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("ImageIO"),
                .linkedFramework("ScreenCaptureKit"),
                .linkedFramework("CoreMedia"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("ServiceManagement"),
                .linkedFramework("LocalAuthentication"),
                .linkedFramework("Carbon"),
                .linkedLibrary("objc"),
                .linkedLibrary("iconv"),
            ]
        ),
    ]
)
