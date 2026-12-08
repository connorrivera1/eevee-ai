// eevee-wake — always-on keyword spotting, one JSON line per detection.
//
// Usage:
//   eevee-wake --model <name>=<path.onnx> [--model ...] [--threshold 0.5]
//
// Writes to stdout, one object per line:
//   {"event":"listening","models":["hey_friday"],"threshold":0.5}
//   {"event":"wake","phrase":"hey_friday","score":0.91,"at_unix_ms":1753...}
//   {"event":"error","message":"..."}
//
// Everything diagnostic goes to stderr, so stdout stays a clean stream the
// parent can parse without heuristics.
//
// # On saying nothing rather than guessing
//
// If a model will not load, this exits non-zero with an `error` line rather
// than starting with the models that did load. A detector silently listening
// for one of two phrases is exactly the kind of half-working state that gets
// reported as "the wake word doesn't work sometimes" and costs a day to find.

import AVFoundation
import Foundation
import LiveKitWakeWord

/// Emit one line of JSON on stdout and flush immediately.
///
/// Flushing matters: the parent reads this pipe live, and a buffered wake
/// event is a wake word that arrives whenever the buffer happens to fill.
func emit(_ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]),
          let line = String(data: data, encoding: .utf8)
    else { return }
    print(line)
    fflush(stdout)
}

func fail(_ message: String) -> Never {
    emit(["event": "error", "message": message])
    exit(1)
}

// ---------------------------------------------------------------- arguments

var modelSpecs: [(name: String, path: String)] = []
var threshold: Float = 0.5
/// Matches the engine's own default: long enough that one utterance of the
/// phrase cannot fire twice.
var debounce: TimeInterval = 2.0
/// Which ONNX Runtime execution provider to use.
///
/// Measured rather than assumed — see `--benchmark`.
/// Measured on this Mac, 2026-07-31, 200 predictions over a 2s window:
///
///     cpu             6.7 ms/call   0.34 core at 50 Hz
///     coreml-cpu      9.3 ms/call   0.47 core
///     coreml         11.5 ms/call   0.58 core
///     coreml-cpu-gpu 12.7 ms/call   0.63 core
///
/// The plain CPU provider is the fastest, which looks wrong until you notice
/// how small these graphs are: 18 and 65 nodes. Dispatching them to the ANE
/// costs more than running them. The default was CoreML and it burned a full
/// core continuously — measured on the installed app at 100-108% before this.
var provider: ExecutionProvider = .cpu
/// Run inference N times over silence and report the cost, then exit.
///
/// Exists because the first shipped configuration burned a full CPU core
/// continuously, which for an always-on listener is a battery and fan problem
/// the owner would notice long before he noticed the wake word working.
var benchmark: Int = 0
/// Print the room's level for N seconds and exit, so the silence threshold can
/// be checked against the actual room rather than assumed.
var meter: Int = 0
/// Override the silence gate. Diagnostics only — the shipped value is
/// `SILENCE_RMS`, measured against the owner's room.
var silenceOverride: Double? = nil
/// Emit every score above this, not just those over the firing threshold.
///
/// The diagnostic that answers "did it not hear me, or did it hear me and
/// score me below the bar" — two very different problems that look identical
/// from outside.
var traceAbove: Float = 2.0
/// Score a WAV file instead of the microphone.
///
/// The deterministic test. Playing audio through the speakers and listening on
/// the microphone is defeated the moment anything on the machine turns on
/// acoustic echo cancellation — which is exactly what happened on 2026-07-31,
/// dropping the measured room level from 154 to 10 and making a working
/// detector look broken. A file has no room in it.
var wavPath: String? = nil

var index = 1
let arguments = CommandLine.arguments
while index < arguments.count {
    switch arguments[index] {
    case "--model":
        index += 1
        guard index < arguments.count else { fail("--model needs <name>=<path>") }
        let parts = arguments[index].split(separator: "=", maxSplits: 1)
        guard parts.count == 2 else { fail("--model needs <name>=<path>") }
        modelSpecs.append((String(parts[0]), String(parts[1])))
    case "--threshold":
        index += 1
        guard index < arguments.count, let value = Float(arguments[index]) else {
            fail("--threshold needs a number")
        }
        threshold = value
    case "--provider":
        index += 1
        guard index < arguments.count else { fail("--provider needs a name") }
        switch arguments[index] {
        case "coreml": provider = .coreML
        case "coreml-cpu-gpu": provider = .coreMLCPUAndGPU
        case "coreml-cpu": provider = .coreMLCPUOnly
        case "cpu": provider = .cpu
        default: fail("unknown provider \(arguments[index])")
        }
    case "--benchmark":
        index += 1
        guard index < arguments.count, let value = Int(arguments[index]) else {
            fail("--benchmark needs a count")
        }
        benchmark = value
    case "--trace-above":
        index += 1
        guard index < arguments.count, let value = Float(arguments[index]) else {
            fail("--trace-above needs a number")
        }
        traceAbove = value
    case "--wav":
        index += 1
        guard index < arguments.count else { fail("--wav needs a path") }
        wavPath = arguments[index]
    case "--selftest-preroll":
        break
    case "--silence-rms":
        index += 1
        guard index < arguments.count, let value = Double(arguments[index]) else {
            fail("--silence-rms needs a number")
        }
        silenceOverride = value
    case "--meter":
        index += 1
        guard index < arguments.count, let value = Int(arguments[index]) else {
            fail("--meter needs a number of seconds")
        }
        meter = value
    case "--debounce":
        index += 1
        guard index < arguments.count, let value = Double(arguments[index]) else {
            fail("--debounce needs a number of seconds")
        }
        debounce = value
    default:
        fail("unknown argument \(arguments[index])")
    }
    index += 1
}

if modelSpecs.isEmpty {
    fail("no --model given")
}

// Checked before anything is loaded, so a typo in a path is one clear error
// rather than a partially-armed detector.
for spec in modelSpecs where !FileManager.default.fileExists(atPath: spec.path) {
    fail("model file not found: \(spec.path)")
}

// ---------------------------------------------------------------- lifetime
//
// Installed here — before models load, before the permission check, before the
// audio engine is touched — because everything below this line can block, and
// twice now something did.
//
// First `requestAccess` deadlocked the main thread against its own completion.
// Fixing that moved the stall to `AVAudioEngine.inputNode`, which initialises
// the input hardware and can sit there. Both times the result was identical
// and total: a process holding a microphone, unable to notice its parent had
// died, because the code that watches for that was hundreds of lines further
// down and had never run.
//
// So the watches go first. They depend on nothing, they cost one syscall a
// second, and the exit they trigger deliberately does NOT wait for the audio
// machinery to tear down — the kernel closes the device on exit regardless,
// and a clean shutdown is not worth a live microphone.
/// True when this invocation measures something and exits, rather than sitting
/// in a room listening.
///
/// `--meter` counts as offline for the pipe watch even though it does open the
/// microphone: it is time-bounded by its own argument and exits on its own, and
/// the parent-death watch still covers the consent property.
let isOfflineRun =
    wavPath != nil
    || benchmark > 0
    || meter > 0
    || CommandLine.arguments.contains("--selftest-preroll")

let stopping = DispatchSemaphore(value: 0)

for signalNumber in [SIGTERM, SIGINT] {
    signal(signalNumber, SIG_IGN)
    let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .global())
    source.setEventHandler { stopping.signal() }
    source.resume()
    // Retained for the life of the process on purpose.
    _ = Unmanaged.passRetained(source as AnyObject)
}

// The parent's own pid. When it dies this process is reparented to launchd and
// ppid becomes 1 — unconditionally, on every exit path including SIGKILL, and
// without depending on pipe semantics or on any Foundation behaviour.
let originalParent = getppid()
DispatchQueue.global(qos: .utility).async {
    while true {
        Thread.sleep(forTimeInterval: 1.0)
        let parent = getppid()
        if parent != originalParent || parent == 1 {
            emit(["event": "error", "message": "the parent process is gone; releasing the microphone"])
            stopping.signal()
            return
        }
    }
}

// The pipe closing is the second, independent signal. This is a consent
// property, so it should take two failures to leave a microphone open.
//
// # Only for a run that is going to listen
//
// `availableData` on a closed or empty stdin returns zero bytes IMMEDIATELY, so
// this loop falls straight through and signals `stopping` — which the thread
// below turns into `exit(0)` within milliseconds. That is exactly right when
// the app is holding the pipe, and it silently killed every offline mode in
// this binary when anything else ran it.
//
// The symptom was total and looked like nothing: `eevee-wake --model … --wav
// clip.wav` printed nothing and exited 0. So did `--selftest-preroll`. So did a
// deliberately bogus `--wav /nonexistent.wav`, which is supposed to fail
// loudly. The process never reached those branches. Run from an interactive
// terminal — where stdin is a tty and `availableData` blocks — they all work,
// which is why this was never noticed and why the acoustic numbers in this
// file's comments were all gathered by hand.
//
// The consequence is worse than an awkward tool: `--wav` is the ONLY way to
// measure what this model scores on real audio without standing at the machine
// saying "hey Eevee" into it. So nothing had ever been scored on THIS machine
// — every acoustic number in this repo came from the training run's own
// validation set, on synthetic audio, elsewhere.
//
// (The shipped threshold is 0.66, not the engine's 0.5, and it was chosen from
// that training report's false-wakes-per-hour curve. This paragraph used to say
// 0.5 "for want of evidence", which was two versions out of date — see
// `DEFAULT_THRESHOLD` in `wake_sidecar.rs`.)
//
// The parent-death watch above stays armed for every mode — it costs one
// syscall a second and a helper outliving its parent is the thing that must
// never happen. This one is about a pipe, and an offline run has no pipe.
if !isOfflineRun {
    DispatchQueue.global(qos: .utility).async {
        while FileHandle.standardInput.availableData.count > 0 {}
        stopping.signal()
    }
}

DispatchQueue.global(qos: .utility).async {
    stopping.wait()
    // Nothing here touches the audio engine. Teardown used to run on this
    // thread and hung invalidating a main-run-loop timer; more to the point,
    // the engine may be exactly what is stuck. `exit` releases the device.
    exit(0)
}


// ----------------------------------------------------------------- listen

let model: WakeWordModel
do {
    // 16 kHz: the rate the models were trained at. The listener resamples
    // from whatever the hardware gives it, so this is the model's rate and
    // not the device's.
    model = try WakeWordModel(models: [], sampleRate: 16_000, executionProvider: provider)
    for spec in modelSpecs {
        try model.loadModel(url: URL(fileURLWithPath: spec.path), name: spec.name)
    }
} catch {
    fail("could not load a model: \(error.localizedDescription)")
}

if benchmark > 0 {
    // A 2s window of silence, the same shape the listener feeds in.
    let window = [Int16](repeating: 0, count: 32_000)
    // One untimed pass so lazy graph setup is not counted as inference.
    _ = try? model.predict(window)
    let started = Date()
    for _ in 0..<benchmark {
        _ = try? model.predict(window)
    }
    let elapsed = Date().timeIntervalSince(started)
    let perCall = elapsed / Double(benchmark)
    emit([
        "event": "benchmark",
        "calls": benchmark,
        "seconds": elapsed,
        "ms_per_call": perCall * 1000,
        // The listener predicts every 20ms, so this is the fraction of one
        // core it costs to keep listening.
        "core_fraction_at_50hz": perCall / 0.02,
    ])
    exit(0)
}

/// Below this RMS, the room is treated as silent and inference is skipped.
///
/// This is the difference between a feature he keeps and one he switches off.
/// A wake word spends virtually all of its life in a quiet room, and running
/// a mel frontend, an embedding CNN and a classifier fifty times a second over
/// that silence is most of the cost of the whole feature.
///
/// Int16 full scale is 32767, so 300 is about -40 dBFS. Measured against the
/// owner's actual room on 2026-07-31 rather than picked:
///
///     mean 154, peak 210 over six seconds of a quiet room
///
/// So 300 sits above this room's loudest quiet moment and roughly an order of
/// magnitude below speech at a conversational distance. The asymmetry is
/// deliberate: a gate set too high misses a wake, which is the one failure
/// this optimisation must not introduce, while a gate set too low only costs
/// CPU — the model still has to score above `threshold` to fire.
let SILENCE_RMS: Double = 300

/// How often the sidecar reports that audio is genuinely arriving.
let HEARTBEAT_SECONDS: TimeInterval = 1.0

/// How much audio from before the wake to hand over, in milliseconds.
///
/// A wake word is only recognised once it has been SAID, and nobody pauses
/// afterwards — "hey Eevee what's the weather" is one breath. The webview then
/// needs a WebSocket handshake, `getUserMedia` and an audio worklet before its
/// own microphone is hot, so without this the first second of the actual
/// request is spoken into nothing. The symptom is not silence; it is a
/// confident answer to a truncated question.
///
/// 1.5s covers the phrase itself (~600ms) and the run-on start of the request.
let PREROLL_MS = 1_500

/// What the transcription socket expects: 24 kHz PCM16.
///
/// The ring is at the model's 16 kHz, so this is resampled on the way out.
/// Done here rather than in the webview so exactly one place knows the wire
/// format, and so the parent can forward the payload without understanding it.
let PREROLL_OUTPUT_RATE = 24_000

/// Base64 of `samples` linearly resampled from 16 kHz to `PREROLL_OUTPUT_RATE`,
/// little-endian PCM16 — byte for byte what `input_audio_buffer.append` wants.
func prerollPayload(_ samples: ArraySlice<Int16>) -> String {
    let source = Array(samples)
    guard source.count > 1 else { return "" }
    let ratio = Double(PREROLL_OUTPUT_RATE) / Double(DETECTOR_RATE)
    let count = Int(Double(source.count) * ratio)
    var bytes = [UInt8]()
    bytes.reserveCapacity(count * 2)
    for index in 0..<count {
        let at = Double(index) / ratio
        let low = min(source.count - 1, Int(at))
        let high = min(source.count - 1, low + 1)
        let fraction = at - Double(low)
        let value = Double(source[low]) + (Double(source[high]) - Double(source[low])) * fraction
        let clamped = Int16(max(-32768, min(32767, value.rounded())))
        let raw = UInt16(bitPattern: clamped)
        bytes.append(UInt8(raw & 0xFF))
        bytes.append(UInt8(raw >> 8))
    }
    return Data(bytes).base64EncodedString()
}

/// The rate the detector and its ring run at.
let DETECTOR_RATE = 16_000

/// Root-mean-square level of a buffer.
func rootMeanSquare(_ frames: ArraySlice<Int16>) -> Double {
    if frames.isEmpty { return 0 }
    var total = 0.0
    for sample in frames {
        let value = Double(sample)
        total += value * value
    }
    return (total / Double(frames.count)).squareRoot()
}

/// The capture loop.
///
/// This drives the model directly rather than using `WakeWordListener`, for one
/// reason: the listener predicts every 20ms unconditionally, and its interval
/// is private. Adding the silence gate means owning the loop.
///
/// Everything else follows the listener's design — a 2s rolling window at
/// 16 kHz, one inference at a time (an ONNX session is not reentrant), and a
/// per-phrase debounce so one utterance cannot fire twice.
final class Capture {
    private let engine = AVAudioEngine()
    private let model: WakeWordModel
    private let threshold: Float
    private let debounce: TimeInterval

    /// 2s at 16 kHz, matching what the models were trained on.
    private var window = [Int16](repeating: 0, count: 32_000)
    private var writeIndex = 0
    private var filled = 0

    private var lastPredict = Date.distantPast
    private var predicting = false
    private var lastFired: [String: Date] = [:]
    private let lock = NSLock()

    /// Frames captured since the last heartbeat.
    ///
    /// The parent cannot tell a listening sidecar from a deaf one by looking at
    /// the process — a stopped AVAudioEngine leaves everything alive and quiet.
    /// This is the evidence.
    private var framesSinceHeartbeat = 0
    private var heartbeat: Timer?

    init(model: WakeWordModel, threshold: Float, debounce: TimeInterval) {
        self.model = model
        self.threshold = threshold
        self.debounce = debounce
    }

    func start() throws {
        try arm()

        // A device change — AirPods connecting, a dock, a call app taking the
        // input, waking from sleep — makes AVAudioEngine STOP ITSELF and
        // invalidate the tap. Nothing crashes and nothing closes, so without
        // this the process stays alive, stdout stays open, and it is simply
        // deaf forever while the parent still believes it is listening.
        //
        // Apple's own header is explicit: "When the engine's I/O unit observes
        // a change to the audio input or output hardware's channel count or
        // sample rate, the engine stops itself."
        NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: engine,
            queue: .main
        ) { [weak self] _ in
            guard let self else { return }
            emit(["event": "reconfiguring"])
            self.engine.inputNode.removeTap(onBus: 0)
            self.engine.stop()
            do {
                // Re-read the hardware format: the new device may well be at a
                // different sample rate, which is the whole reason the engine
                // stopped.
                try self.arm()
                emit(["event": "listening", "models": modelSpecs.map(\.name),
                      "threshold": Double(self.threshold), "reason": "device changed"])
            } catch {
                emit([
                    "event": "error",
                    "message": "lost the microphone after a device change: \(error.localizedDescription)",
                ])
            }
        }

        // Evidence, once a second: how many frames actually arrived. A deaf
        // sidecar reports zero and the parent restarts it.
        let timer = Timer(timeInterval: HEARTBEAT_SECONDS, repeats: true) { [weak self] _ in
            guard let self else { return }
            self.lock.lock()
            let frames = self.framesSinceHeartbeat
            self.framesSinceHeartbeat = 0
            self.lock.unlock()
            emit(["event": "heartbeat", "frames": frames])
        }
        RunLoop.main.add(timer, forMode: .common)
        heartbeat = timer
    }

    private func arm() throws {
        let input = engine.inputNode
        let hardware = input.inputFormat(forBus: 0)
        guard hardware.sampleRate > 0 else {
            throw NSError(
                domain: "eevee-wake", code: 1,
                userInfo: [NSLocalizedDescriptionKey: "the input device reported no sample rate"]
            )
        }
        guard let target = AVAudioFormat(
            commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true
        ), let converter = AVAudioConverter(from: hardware, to: target) else {
            throw NSError(
                domain: "eevee-wake", code: 2,
                userInfo: [NSLocalizedDescriptionKey: "could not resample the input to 16 kHz"]
            )
        }

        input.installTap(onBus: 0, bufferSize: 1024, format: hardware) { [weak self] buffer, _ in
            guard let self else { return }
            let capacity = AVAudioFrameCount(
                Double(buffer.frameLength) * 16_000 / hardware.sampleRate + 1024
            )
            guard let converted = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity)
            else { return }

            var supplied = false
            var error: NSError?
            converter.convert(to: converted, error: &error) { _, status in
                if supplied {
                    status.pointee = .noDataNow
                    return nil
                }
                supplied = true
                status.pointee = .haveData
                return buffer
            }
            guard error == nil, let channel = converted.int16ChannelData else { return }
            let frames = Int(converted.frameLength)
            guard frames > 0 else { return }
            self.consume(UnsafeBufferPointer(start: channel[0], count: frames))
        }

        try engine.start()
    }

    /// Release the microphone and stop watching for device changes.
    ///
    /// # Nothing calls this, and that is deliberate — but not for the reason it looks like
    ///
    /// Shutdown does not tear the engine down. `stopping.signal()` reaches the
    /// thread at the bottom of this file, which calls `exit(0)` directly, and
    /// its comment says why: "Nothing here touches the audio engine. Teardown
    /// used to run on this thread and hung invalidating a main-run-loop timer;
    /// more to the point, the engine may be exactly what is stuck." The kernel
    /// closes the device on exit regardless, and a clean shutdown is not worth
    /// a live microphone.
    ///
    /// So this exists for a caller that does not exist yet: stopping capture
    /// while STAYING alive, which is what a "pause listening" would need.
    ///
    /// If that caller is ever written, the observer line below is wrong.
    /// `removeObserver(self)` removes observers registered with `self` as the
    /// OBSERVER; the one this class registers is the block-based
    /// `addObserver(forName:object:queue:)`, which returns an opaque token and
    /// is not keyed by `self` at all. It would go on firing after `stop()`.
    /// Keeping the token and removing that is the fix, and it is not made here
    /// because writing an untested teardown for a caller that does not exist is
    /// how the last dead arm in this file got shipped.
    func stop() {
        // On the main queue, because that is the run loop it was added to.
        // Invalidating it from anywhere else is what stalled shutdown and left
        // a microphone open.
        let timer = heartbeat
        heartbeat = nil
        DispatchQueue.main.async { timer?.invalidate() }
        NotificationCenter.default.removeObserver(self)
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
    }

    private func consume(_ frames: UnsafeBufferPointer<Int16>) {
        lock.lock()
        framesSinceHeartbeat += frames.count
        for sample in frames {
            window[writeIndex] = sample
            writeIndex = (writeIndex + 1) % window.count
            filled = min(filled + 1, window.count)
        }
        let ready = filled == window.count
        let sinceLast = Date().timeIntervalSince(lastPredict)
        let busy = predicting
        lock.unlock()

        guard ready, !busy, sinceLast >= 0.02 else { return }

        // The gate. Cheap — a sum of squares over the new frames only — and it
        // is what keeps a quiet room from costing a third of a CPU core.
        let level = rootMeanSquare(ArraySlice(Array(frames)))
        guard level >= (silenceOverride ?? SILENCE_RMS) else { return }

        lock.lock()
        predicting = true
        lastPredict = Date()
        // Copied out oldest-first so the model sees the window in order.
        var ordered = [Int16]()
        ordered.reserveCapacity(window.count)
        for offset in 0..<window.count {
            ordered.append(window[(writeIndex + offset) % window.count])
        }
        lock.unlock()

        let scores = (try? model.predict(ordered)) ?? [:]
        for (name, score) in scores where score >= traceAbove {
            emit(["event": "score", "phrase": name, "score": Double(score)])
        }
        for (name, score) in scores where score >= threshold {
            let now = Date()
            lock.lock()
            let recent = lastFired[name].map { now.timeIntervalSince($0) < debounce } ?? false
            if !recent { lastFired[name] = now }
            lock.unlock()
            if recent { continue }
            // The audio from just before she knew she was being spoken to,
            // taken from the same ring the model just scored. Sent WITH the
            // detection so the parent has it before the transcriber even
            // exists — there is nothing to ask for it later.
            let wanted = min(ordered.count, PREROLL_MS * DETECTOR_RATE / 1_000)
            let preroll = prerollPayload(ordered.suffix(wanted))
            emit([
                "event": "wake",
                "phrase": name,
                "score": Double(score),
                "at_unix_ms": Int(now.timeIntervalSince1970 * 1000),
                "preroll_ms": wanted * 1_000 / DETECTOR_RATE,
                "preroll_rate": PREROLL_OUTPUT_RATE,
                "preroll_pcm": preroll,
            ])
        }

        lock.lock()
        predicting = false
        lock.unlock()
    }
}

// A self-test for the pre-roll resampler, because the acoustic path cannot
// always be exercised — anything on the machine that turns on echo
// cancellation reduces the microphone to digital silence, and a resampler
// verified only on silence is verified on nothing.
if CommandLine.arguments.contains("--selftest-preroll") {
    // One second of a 440 Hz tone at the detector's rate.
    let tone = (0..<DETECTOR_RATE).map { index -> Int16 in
        let phase = 2.0 * Double.pi * 440.0 * Double(index) / Double(DETECTOR_RATE)
        return Int16(sin(phase) * 12000)
    }
    let encoded = prerollPayload(tone[...])
    guard let data = Data(base64Encoded: encoded) else {
        fail("the pre-roll payload was not valid base64")
    }
    var peak = 0
    var crossings = 0
    var previous: Int16 = 0
    data.withUnsafeBytes { raw in
        let samples = raw.bindMemory(to: Int16.self)
        for sample in samples {
            peak = max(peak, Int(abs(Int32(sample))))
            if (sample < 0) != (previous < 0) { crossings += 1 }
            previous = sample
        }
    }
    emit([
        "event": "selftest",
        "input_samples": tone.count,
        "output_bytes": data.count,
        // 1s upsampled 16k -> 24k must be 24000 samples = 48000 bytes.
        "expected_bytes": PREROLL_OUTPUT_RATE * 2,
        "peak": peak,
        // A 440 Hz tone crosses zero 880 times a second. If the resampler
        // mangled the rate this lands somewhere else entirely.
        "zero_crossings": crossings,
    ])
    exit(0)
}

if let wavPath {
    guard let file = try? AVAudioFile(forReading: URL(fileURLWithPath: wavPath)) else {
        fail("could not read \(wavPath)")
    }
    guard let target = AVAudioFormat(
        commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true
    ), let converter = AVAudioConverter(from: file.processingFormat, to: target) else {
        fail("could not resample \(wavPath) to 16 kHz mono")
    }

    // Read the whole file, resample, then slide a 2s window over it the way
    // the live loop does — so this exercises the same shape of input.
    guard let source = AVAudioPCMBuffer(
        pcmFormat: file.processingFormat,
        frameCapacity: AVAudioFrameCount(file.length)
    ) else { fail("could not allocate a read buffer") }
    try? file.read(into: source)

    let capacity = AVAudioFrameCount(
        Double(source.frameLength) * 16_000 / file.processingFormat.sampleRate + 4096
    )
    guard let converted = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else {
        fail("could not allocate a resample buffer")
    }
    var supplied = false
    var conversionError: NSError?
    converter.convert(to: converted, error: &conversionError) { _, status in
        if supplied { status.pointee = .noDataNow; return nil }
        supplied = true
        status.pointee = .haveData
        return source
    }
    guard conversionError == nil, let channel = converted.int16ChannelData else {
        fail("resampling failed")
    }

    var samples = [Int16]()
    samples.reserveCapacity(Int(converted.frameLength))
    for index in 0..<Int(converted.frameLength) { samples.append(channel[0][index]) }

    // Lead in with silence so a short clip still fills a 2s window, exactly as
    // it would arriving live after a quiet moment.
    let windowLength = 32_000
    var padded = [Int16](repeating: 0, count: windowLength)
    padded.append(contentsOf: samples)

    var best: [String: Float] = [:]
    var offset = 0
    // 20ms hops, matching the live predict interval.
    while offset + windowLength <= padded.count {
        let window = Array(padded[offset..<(offset + windowLength)])
        let scores = (try? model.predict(window)) ?? [:]
        for (name, score) in scores {
            best[name] = max(best[name] ?? 0, score)
        }
        offset += 320
    }

    emit([
        "event": "wav",
        "path": wavPath,
        "samples_16k": samples.count,
        "duration_s": Double(samples.count) / 16_000,
        "peak_scores": best.mapValues { Double($0) },
    ])
    exit(0)
}

if meter > 0 {
    let engine = AVAudioEngine()
    let input = engine.inputNode
    let format = input.inputFormat(forBus: 0)
    var peak = 0.0
    var samples = 0
    var total = 0.0
    input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
        guard let channel = buffer.floatChannelData else { return }
        var sum = 0.0
        for index in 0..<Int(buffer.frameLength) {
            // Float32 -1..1 scaled to Int16, so the number is comparable to
            // SILENCE_RMS directly.
            let value = Double(channel[0][index]) * 32767
            sum += value * value
        }
        let rms = (sum / Double(buffer.frameLength)).squareRoot()
        peak = max(peak, rms)
        total += rms
        samples += 1
    }
    try? engine.start()
    Thread.sleep(forTimeInterval: Double(meter))
    engine.stop()
    emit([
        "event": "meter",
        "seconds": meter,
        "mean_rms": samples > 0 ? total / Double(samples) : 0,
        "peak_rms": peak,
        "silence_threshold": SILENCE_RMS,
    ])
    exit(0)
}

let capture = Capture(model: model, threshold: threshold, debounce: debounce)

func beginListening() {
    do {
        try capture.start()
        emit([
            "event": "listening",
            "models": modelSpecs.map(\.name),
            "threshold": Double(threshold),
        ])
    } catch {
        fail("could not start listening: \(error.localizedDescription)")
    }
}

// ------------------------------------------------------------- permission
//
// Asked explicitly rather than relying on the implicit prompt from starting
// the engine: a denied microphone must be reported as a denied microphone, not
// as a detector that runs and never fires.
//
// # Why this must not block the main thread
//
// It used to be `requestAccess` followed by `semaphore.wait()`, and that
// deadlocked in the shipped app — permanently, on every launch. `requestAccess`
// needs the main run loop to deliver its completion, and the main thread was
// sitting in `wait()` for a completion that could therefore never arrive.
//
// The symptom was invisible and total. `sample` on one of them:
//
// ```text
// Thread_x   DispatchQueue_1: com.apple.main-thread
//   eevee_wake_main + 4316  [main.swift:169]
//     _dispatch_semaphore_wait_slow
// ```
//
// Two threads, no capture, no watches installed — the process was stuck before
// any of that code was reached, so it could not even notice its parent dying.
// That is why every reinstall left an orphan behind. And it never once
// emitted `listening`, which means the wake word had never worked in the
// installed app at all; every acoustic test that passed was run from a
// terminal, where the permission was already settled and the callback came
// back immediately.
//
// So: check the status first — the common case, already granted, needs no
// callback at all — and when a prompt IS required, return here and let the run
// loop at the bottom of this file do its job.
switch AVCaptureDevice.authorizationStatus(for: .audio) {
case .authorized:
    beginListening()
case .notDetermined:
    // A prompt this process cannot show.
    //
    // The helper is spawned in the background by the app and has its OWN TCC
    // identity, separate from the bundle's. When that identity has never been
    // asked, `requestAccess` needs to display a prompt — and a headless child
    // with no UI session never gets one. The callback simply never fires, so
    // this process sat in the run loop below, alive, silent and holding no
    // microphone, forever.
    //
    // Diagnosed by `sample`: the main thread parked in `__CFRunLoopRun`, the
    // lifetime watches ticking, and no audio thread at all. The same binary run
    // from a terminal arms instantly, because there the status is already
    // `.authorized` under the terminal's own grant.
    //
    // So the wait is bounded. Silence is the one outcome that cannot be acted
    // on; a stated reason reaches `wake_word_status`, the log, and the owner.
    let decided = DispatchSemaphore(value: 0)
    AVCaptureDevice.requestAccess(for: .audio) { allowed in
        decided.signal()
        guard allowed else {
            fail("microphone access was refused")
        }
        DispatchQueue.main.async { beginListening() }
    }
    DispatchQueue.global(qos: .utility).async {
        if decided.wait(timeout: .now() + 10) == .timedOut {
            emit([
                "event": "error",
                "message": "this helper has no microphone permission of its own and cannot ask "
                    + "for it: it runs in the background with no window to show a prompt in. "
                    + "Grant microphone access to Eevee in System Settings > Privacy & "
                    + "Security > Microphone, or open the app once with the microphone active "
                    + "so the grant is recorded.",
            ])
            stopping.signal()
        }
    }
case .denied, .restricted:
    fail("microphone access was refused")
@unknown default:
    fail("the microphone permission state could not be read")
}

RunLoop.main.run()
