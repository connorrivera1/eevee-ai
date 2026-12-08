// swift-tools-version:5.9
//
// The wake-word sidecar.
//
// A separate executable rather than a library linked into the Tauri binary,
// for three reasons:
//
//   1. The engine's correct feature extraction lives in its Swift package.
//      Reimplementing the melspectrogram and embedding stages in Rust would
//      risk a detector that runs and is quietly less accurate — the worst
//      failure shape for something that sits in a room all day.
//   2. A process boundary means a crash in ONNX Runtime cannot take Eevee
//      down with it. The parent notices the pipe close and reports honestly
//      that it is no longer listening.
//   3. The microphone-contention spike (2026-07-31) showed macOS shares the
//      input device across processes with no frame loss, so a second process
//      capturing audio costs nothing.
//
// It speaks one JSON object per line on stdout and nothing else, so the Rust
// side needs no parser beyond serde.
import PackageDescription

let package = Package(
    name: "eevee-wake",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(path: "../../vendor/livekit-wakeword-swift"),
    ],
    targets: [
        .executableTarget(
            name: "eevee-wake",
            dependencies: [
                .product(name: "LiveKitWakeWord", package: "livekit-wakeword-swift"),
            ]
        )
    ]
)
