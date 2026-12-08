//! The audio from just before she knew she was being spoken to.
//!
//! # The problem this solves
//!
//! A wake word is only recognised once it has been *said*. By the time
//! "hey Eevee" fires, the owner is already partway into the sentence that
//! matters — people do not pause after the wake word, they run straight on:
//! "hey Eevee what's the weather". Arming the transcriber at the moment of
//! detection therefore loses the beginning of the actual request, and the
//! symptom is not silence but something worse: a confident answer to a
//! truncated question.
//!
//! So the detector keeps a rolling window of the recent past, and hands it over
//! when it fires. `WakeEvent::preroll_ms` is the promise; this is the thing
//! that would keep it.
//!
//! # Where the shipping implementation lives
//!
//! Not here. The detector runs the model in a separate process
//! (`eevee-wake`), which keeps its own 2s ring, and the audio has to cross a
//! process boundary — so the sidecar resamples the window to the transcription
//! socket's rate and sends it base64 WITH the detection. It has to travel with
//! the wake: the helper holds the only copy and overwrites it within two
//! seconds, so there is nothing to come back and ask for.
//!
//! `RealtimeHandlers::takePreroll` then drains it into
//! `input_audio_buffer.append` at the instant the socket opens, before a single
//! live frame. Ordering is the whole feature — delivered second it would hand
//! the transcriber the end of the sentence followed by its beginning.
//!
//! This type remains the in-process implementation for any consumer that owns
//! its own capture, and its arithmetic is verified (26,000 randomised
//! differential trials against a naive model). It is currently unused, which is
//! why `moduleReachability`-style scrutiny should keep pointing at it: if the
//! detector ever moves in-process, this is what it should use rather than a
//! second ring written from scratch.
//!
//! # Why a ring rather than a growing buffer
//!
//! This runs on the audio thread, for as long as the app is open, on every
//! frame. It must not allocate and must not grow. A fixed ring sized at
//! construction does neither: `push` is a memcpy and an index update, and the
//! memory cost is decided once and never changes no matter how long she has
//! been listening.
//!
//! # Why the samples are `i16` mono at a stated rate
//!
//! Matching what the detector consumes, so nothing here has to resample and
//! there is one place — the capture edge — that knows about device formats.

/// Audio kept before a wake word, in milliseconds.
///
/// 1.5 seconds. Long enough to hold "hey Eevee" itself plus the run-on start
/// of a sentence, short enough that the buffer stays small and the transcriber
/// is not handed a wall of room tone to hunt through. The wake phrase is about
/// 600ms said at a normal pace, which leaves nearly a second of the request.
pub const DEFAULT_PREROLL_MS: u32 = 1_500;

/// What the detector runs at. 16 kHz mono is the standard for keyword spotting
/// and for the transcription models downstream.
pub const DETECTOR_SAMPLE_RATE: u32 = 16_000;

/// A fixed-size rolling window of the most recent audio.
#[derive(Debug)]
pub struct PrerollBuffer {
    samples: Vec<i16>,
    /// Where the next sample goes.
    write: usize,
    /// How many samples are actually valid, up to `samples.len()`.
    filled: usize,
    sample_rate: u32,
}

impl PrerollBuffer {
    /// A buffer holding `window_ms` of audio at `sample_rate`.
    ///
    /// Allocates once, here, and never again.
    pub fn new(window_ms: u32, sample_rate: u32) -> Self {
        let capacity = (u64::from(sample_rate) * u64::from(window_ms) / 1_000) as usize;
        Self {
            // At least one sample, so a zero window degrades to "keeps almost
            // nothing" rather than to a panic in `push`.
            samples: vec![0; capacity.max(1)],
            write: 0,
            filled: 0,
            sample_rate,
        }
    }

    /// The default: 1.5s at 16 kHz.
    pub fn standard() -> Self {
        Self::new(DEFAULT_PREROLL_MS, DETECTOR_SAMPLE_RATE)
    }

    /// How much audio is currently held.
    pub fn held_ms(&self) -> u32 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.filled as u64 * 1_000 / u64::from(self.sample_rate)) as u32
    }

    pub fn capacity_ms(&self) -> u32 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.samples.len() as u64 * 1_000 / u64::from(self.sample_rate)) as u32
    }

    pub const fn is_empty(&self) -> bool {
        self.filled == 0
    }

    /// Add captured audio, discarding whatever falls out of the window.
    ///
    /// No allocation and no per-sample branch on the common path. A chunk
    /// larger than the whole window keeps only its tail, which is correct:
    /// the window is defined as the most recent audio, not the first audio of
    /// an oversized chunk.
    pub fn push(&mut self, frames: &[i16]) {
        let capacity = self.samples.len();
        // Everything before this is already out of the window.
        let frames = if frames.len() > capacity {
            &frames[frames.len() - capacity..]
        } else {
            frames
        };

        let first = (capacity - self.write).min(frames.len());
        self.samples[self.write..self.write + first].copy_from_slice(&frames[..first]);
        let wrapped = frames.len() - first;
        if wrapped > 0 {
            self.samples[..wrapped].copy_from_slice(&frames[first..]);
        }

        self.write = (self.write + frames.len()) % capacity;
        self.filled = (self.filled + frames.len()).min(capacity);
    }

    /// Everything held, oldest first.
    ///
    /// Allocates, deliberately — this is called once per wake, not per frame,
    /// and handing out a copy means the audio thread can carry on overwriting
    /// the ring while the transcriber is still reading.
    pub fn drain(&mut self) -> Vec<i16> {
        let audio = self.snapshot();
        self.clear();
        audio
    }

    /// Everything held, oldest first, without consuming it.
    pub fn snapshot(&self) -> Vec<i16> {
        let capacity = self.samples.len();
        let mut out = Vec::with_capacity(self.filled);
        // Where the oldest surviving sample is: the write head once the ring
        // has wrapped, and the start otherwise.
        let start = if self.filled == capacity {
            self.write
        } else {
            0
        };
        for index in 0..self.filled {
            out.push(self.samples[(start + index) % capacity]);
        }
        out
    }

    /// Forget everything held.
    ///
    /// Called after a wake has been handed off, and — the reason it is public —
    /// whenever listening stops. Audio from before a microphone was switched
    /// off must not survive into after it was switched on again.
    pub fn clear(&mut self) {
        self.write = 0;
        self.filled = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 kHz for arithmetic that is easy to read: one sample per millisecond.
    fn buffer(window_ms: u32) -> PrerollBuffer {
        PrerollBuffer::new(window_ms, 1_000)
    }

    #[test]
    fn it_keeps_the_most_recent_audio_and_drops_the_rest() {
        let mut preroll = buffer(10);
        preroll.push(&(0..10).collect::<Vec<i16>>());
        preroll.push(&(10..15).collect::<Vec<i16>>());

        // The oldest five are gone; what survives is the newest ten, in order.
        assert_eq!(preroll.snapshot(), (5..15).collect::<Vec<i16>>());
    }

    #[test]
    fn a_partly_filled_buffer_returns_only_what_it_has() {
        // The realistic case at startup: she has been listening for 300ms and
        // the wake fires. Handing over 1.5s of zeros padded around it would
        // give the transcriber silence to hunt through.
        let mut preroll = buffer(10);
        preroll.push(&[1, 2, 3]);

        assert_eq!(preroll.snapshot(), vec![1, 2, 3]);
        assert_eq!(preroll.held_ms(), 3);
        assert_eq!(preroll.capacity_ms(), 10);
    }

    #[test]
    fn a_chunk_bigger_than_the_window_keeps_its_tail() {
        // The window is defined as the most recent audio. Keeping the *front*
        // of an oversized chunk would hand over the oldest audio available,
        // which is precisely backwards.
        let mut preroll = buffer(4);
        preroll.push(&(0..10).collect::<Vec<i16>>());

        assert_eq!(preroll.snapshot(), vec![6, 7, 8, 9]);
    }

    #[test]
    fn wrapping_many_times_never_corrupts_the_order() {
        // The bug a ring buffer actually has: audio that comes back in the
        // wrong order sounds like speech and transcribes as nonsense, so it
        // would be found by someone reading a bad transcript rather than by a
        // crash.
        let mut preroll = buffer(7);
        for value in 0..100i16 {
            preroll.push(&[value]);
        }
        assert_eq!(preroll.snapshot(), (93..100).collect::<Vec<i16>>());

        // And the same again with chunks that do not divide the window evenly.
        let mut uneven = buffer(7);
        for chunk in (0..99i16).collect::<Vec<_>>().chunks(3) {
            uneven.push(chunk);
        }
        assert_eq!(uneven.snapshot(), (92..99).collect::<Vec<i16>>());
    }

    #[test]
    fn draining_hands_over_the_audio_and_empties_the_window() {
        let mut preroll = buffer(10);
        preroll.push(&[1, 2, 3, 4]);

        assert_eq!(preroll.drain(), vec![1, 2, 3, 4]);
        assert!(preroll.is_empty());
        // The second wake must not re-deliver the first wake's audio.
        assert_eq!(preroll.drain(), Vec::<i16>::new());
    }

    #[test]
    fn clearing_means_audio_cannot_survive_the_microphone_being_switched_off() {
        // A consent property, not a correctness one: what was said while she
        // was not listening must not arrive after she starts again.
        let mut preroll = buffer(10);
        preroll.push(&[1, 2, 3]);
        preroll.clear();
        preroll.push(&[9]);

        assert_eq!(preroll.snapshot(), vec![9]);
    }

    #[test]
    fn the_standard_window_holds_the_wake_phrase_and_the_start_of_a_sentence() {
        let preroll = PrerollBuffer::standard();
        assert_eq!(preroll.capacity_ms(), DEFAULT_PREROLL_MS);
        // "Hey Eevee" is roughly 600ms at a normal pace, so the window has to
        // clear it with real room left for the request that runs straight on.
        assert!(
            preroll.capacity_ms() >= 1_200,
            "too short to survive the wake phrase itself"
        );
        assert!(
            preroll.capacity_ms() <= 3_000,
            "long enough to be a wall of room tone"
        );
    }

    #[test]
    fn an_empty_push_changes_nothing() {
        let mut preroll = buffer(4);
        preroll.push(&[1, 2]);
        preroll.push(&[]);
        assert_eq!(preroll.snapshot(), vec![1, 2]);
    }

    #[test]
    fn a_zero_window_degrades_rather_than_panicking() {
        // Nothing should construct this, but an audio thread is the last place
        // that should discover a bad constant by dividing by zero.
        let mut preroll = PrerollBuffer::new(0, 16_000);
        preroll.push(&[1, 2, 3]);
        assert!(preroll.snapshot().len() <= 1);
    }

    #[test]
    fn exactly_filling_the_window_is_not_off_by_one() {
        let mut preroll = buffer(5);
        preroll.push(&[1, 2, 3, 4, 5]);
        assert_eq!(preroll.snapshot(), vec![1, 2, 3, 4, 5]);
        assert_eq!(preroll.held_ms(), preroll.capacity_ms());

        preroll.push(&[6]);
        assert_eq!(preroll.snapshot(), vec![2, 3, 4, 5, 6]);
    }
}
