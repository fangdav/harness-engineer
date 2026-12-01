// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "HarnessMenuBar",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(name: "HarnessMenuBar"),
        .testTarget(
            name: "HarnessMenuBarTests",
            dependencies: ["HarnessMenuBar"],
            resources: [.copy("Fixtures")]
        ),
    ]
)
