use std::time::Instant;

use eevee_voice::pipeline::{SpeechActivityDetector, SuppressedAudio};
use eevee_voice::{SileroVad, SileroVadConfig};

fn main() -> Result<(), String> {
    // This threshold is intentionally marked as a mechanics probe. It cannot
    // be used by the live constructor because it is not a real-room receipt.
    let config = SileroVadConfig::from_voice_bench("silero-performance-probe-only", 0.5, 4)
        .map_err(str::to_string)?;
    let mut vad = SileroVad::bundled(config, 16_000)?;
    let frame = SuppressedAudio {
        pcm_mono_i16: vec![0; 512],
        sample_rate: 16_000,
    };
    for _ in 0..20 {
        vad.detect(&frame)?;
    }
    let frames = 1_000u128;
    let started = Instant::now();
    for _ in 0..frames {
        vad.detect(&frame)?;
    }
    let elapsed = started.elapsed();
    let average_micros = elapsed.as_micros() as f64 / frames as f64;
    println!(
        "model={} frames={} total_ms={:.3} average_us={average_micros:.3}",
        SileroVad::model_version(),
        frames,
        elapsed.as_secs_f64() * 1_000.0,
    );
    Ok(())
}
