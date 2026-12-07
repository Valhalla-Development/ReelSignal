// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "ReelSignal",
    dependencies: [
        .package(url: "https://github.com/apple/swift-crypto.git", exact: "3.12.3")
    ],
    targets: [
        .executableTarget(
            name: "reelsignal-engine",
            dependencies: [.product(name: "Crypto", package: "swift-crypto")],
            path: "ReelSignal",
            exclude: ["Assets.xcassets", "Info.plist", "ReelSignalApp.swift", "ReelSignalSettings.swift"]
        )
    ]
)
