# Phase 8: real audio visualizer (set aside)

Decided 2026-12-09: the notch keeps the simulated bars. The real visualizer worked, but GNOME shows its microphone-in-use indicator for as long as it captures, because GNOME counts any audio capture, including the speakers' output, as recording (`status/volume.js`, `_maybeShowInput`: any source output except GNOME's volume control and pavucontrol). The microphone is never used. Revisit if this becomes acceptable or GNOME changes.

## What was built and measured

- Capture: PipeWire's `pw-record --raw --format f32 --rate 48000 --channels 1 --latency 20ms -P '{ stream.capture.sink = true, ... }' -` as a child process of notchd, only while the notch is open and media is playing; killed otherwise. No build dependencies; the `pipewire` crate would need `libpipewire-0.3-dev` and a C toolchain step.
- Analysis: 2048-sample frames (about 23 per second), Hann window, `rustfft`, five bands (40-150, 150-400, 400-1000, 1000-2500, 2500-8000 Hz), each band's peak in dBFS mapped from -60..-10 to 0..1, fast attack and a 0.85-per-frame release.
- Signal: `Media.LevelsChanged(s json)`, a five-number array, or `[]` when capture stops.
- Silent live test (test tones into a PipeWire null sink): 80 Hz gave levels [0.61, 0.01, 0, 0, 0]; 700 Hz [0.02, 0, 0.63, 0, 0]; 5 kHz [0, 0, 0.03, 0, 0.62]; about 24 updates a second; `pw-record` gone after closing.
- Not measured before setting it aside: the extension bars driven by the levels, and the extra CPU (the plan's limit is 2%).

To test without sound, create a silent sink with
`pw-cli create-node adapter '{ factory.name = support.null-audio-sink node.name = notch_test media.class = Audio/Sink audio.position = [ MONO ] object.linger = true }'`
and check it exists with `wpctl status` before playing into it (`pactl` is not installed; `pw-play --target` falls back to the speakers if the target is missing).

## The module (crates/notchd/src/audio.rs)

It was wired in with a `watch::Sender<bool>` "playing" flag published by the media loop, `rustfft = "6"`, and tokio's `io-util` and `process` features.

```rust
//! The audio visualizer: band levels of what is playing, while the notch is open.
//!
//! PipeWire's `pw-record` captures the default output; nothing is stored or sent anywhere,
//! only five levels reach the extension.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use notch_core::OBJECT_PATH;
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, watch};
use zbus::Connection;
use zbus::object_server::SignalEmitter;

use crate::media::MediaIface;

pub const BANDS: usize = 5;
const RATE: usize = 48_000;
/// 2048 samples at 48 kHz: about 23 updates a second.
const FRAME: usize = 2048;
const EDGES_HZ: [f32; BANDS + 1] = [40.0, 150.0, 400.0, 1_000.0, 2_500.0, 8_000.0];
/// Band peaks from this level (dBFS) up to the ceiling map to 0..1.
const FLOOR_DB: f32 = -60.0;
const CEILING_DB: f32 = -10.0;
/// Each frame a level may fall to this share of the last one, so bars drop smoothly.
const RELEASE: f32 = 0.85;
/// After `pw-record` fails, wait this long before starting it again.
const RETRY_AFTER: Duration = Duration::from_secs(5);

pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// Turns an FFT magnitude into the amplitude of the sine that made it.
    scale: f32,
    levels: [f32; BANDS],
}

impl Analyzer {
    pub fn new() -> Self {
        let window: Vec<f32> = (0..FRAME)
            .map(|i| {
                let phase = 2.0 * std::f32::consts::PI * i as f32 / FRAME as f32;
                0.5 - 0.5 * phase.cos()
            })
            .collect();
        let scale = 2.0 / window.iter().sum::<f32>();
        Analyzer {
            fft: FftPlanner::new().plan_fft_forward(FRAME),
            window,
            scale,
            levels: [0.0; BANDS],
        }
    }

    /// Levels 0..1 for one frame of `FRAME` mono samples. A band's level is its loudest
    /// component; levels rise at once and fall gradually.
    pub fn process(&mut self, samples: &[f32]) -> [f32; BANDS] {
        let mut spectrum: Vec<Complex<f32>> = samples
            .iter()
            .zip(&self.window)
            .map(|(s, w)| Complex::new(s * w, 0.0))
            .collect();
        self.fft.process(&mut spectrum);

        for (band, level) in self.levels.iter_mut().enumerate() {
            let bin = |hz: f32| (hz * FRAME as f32 / RATE as f32) as usize;
            let peak = spectrum[bin(EDGES_HZ[band])..bin(EDGES_HZ[band + 1])]
                .iter()
                .map(|c| c.norm() * self.scale)
                .fold(0.0, f32::max);
            let db = 20.0 * (peak + 1e-9).log10();
            let now = ((db - FLOOR_DB) / (CEILING_DB - FLOOR_DB)).clamp(0.0, 1.0);
            *level = now.max(*level * RELEASE);
        }
        self.levels
    }
}

/// Captures only while the panel is open and media is playing.
pub async fn run(
    service: Connection,
    mut panel_open: watch::Receiver<bool>,
    mut playing: watch::Receiver<bool>,
) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&service, OBJECT_PATH)?;
    loop {
        while !(*panel_open.borrow_and_update() && *playing.borrow_and_update()) {
            tokio::select! {
                changed = panel_open.changed() => if changed.is_err() { return Ok(()) },
                changed = playing.changed() => if changed.is_err() { return Ok(()) },
            }
        }

        let (child, mut frames) = match capture() {
            Ok(capture) => capture,
            Err(e) => {
                eprintln!("notchd: audio visualizer unavailable: cannot start pw-record: {e}");
                tokio::time::sleep(RETRY_AFTER).await;
                continue;
            }
        };
        let mut analyzer = Analyzer::new();
        let ended_by_itself = loop {
            tokio::select! {
                frame = frames.recv() => match frame {
                    Some(samples) => {
                        let levels = analyzer.process(&samples).map(|l| (l * 100.0).round() / 100.0);
                        let json = serde_json::to_string(&levels).expect("levels always serialize");
                        MediaIface::levels_changed(&emitter, &json).await?;
                    }
                    None => break true,
                },
                _ = panel_open.changed() => if !*panel_open.borrow() { break false },
                _ = playing.changed() => if !*playing.borrow() { break false },
            }
        };
        drop(child);
        MediaIface::levels_changed(&emitter, "[]").await?;
        if ended_by_itself {
            eprintln!("notchd: audio visualizer: pw-record stopped; trying again soon");
            tokio::time::sleep(RETRY_AFTER).await;
        }
    }
}

/// Starts `pw-record` on the default output (or `NOTCHD_AUDIO_TARGET`, for tests) and
/// returns it with a channel of whole frames. Dropping the child stops the capture.
fn capture() -> std::io::Result<(Child, mpsc::Receiver<Vec<f32>>)> {
    let mut command = Command::new("pw-record");
    command.args(["--raw", "--format", "f32", "--channels", "1", "--latency", "20ms"]);
    command.args(["--rate", &RATE.to_string()]);
    command.args([
        "-P",
        r#"{ stream.capture.sink = true, node.name = "notchd-visualizer", media.name = "Notch visualizer" }"#,
    ]);
    if let Some(target) = std::env::var_os("NOTCHD_AUDIO_TARGET") {
        command.arg("--target").arg(target);
    }
    command.arg("-");
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;

    // Reading whole frames in their own task keeps them aligned when the loop stops waiting.
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let (frames_tx, frames_rx) = mpsc::channel(4);
    tokio::spawn(async move {
        let mut bytes = vec![0u8; FRAME * 4];
        while stdout.read_exact(&mut bytes).await.is_ok() {
            let samples = bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            if frames_tx.send(samples).await.is_err() {
                break;
            }
        }
    });
    Ok((child, frames_rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, amplitude: f32) -> Vec<f32> {
        (0..FRAME)
            .map(|i| amplitude * (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32).sin())
            .collect()
    }

    fn loudest(levels: [f32; BANDS]) -> usize {
        (0..BANDS)
            .max_by(|&a, &b| levels[a].total_cmp(&levels[b]))
            .unwrap()
    }

    #[test]
    fn each_tone_lights_its_own_band() {
        for (hz, band) in [(80.0, 0), (250.0, 1), (700.0, 2), (1_600.0, 3), (5_000.0, 4)] {
            let levels = Analyzer::new().process(&sine(hz, 0.3));
            assert_eq!(loudest(levels), band, "{hz} Hz gave {levels:?}");
            assert!(levels[band] > 0.9, "{hz} Hz gave {levels:?}");
            let others = levels.iter().enumerate().filter(|(b, _)| *b != band);
            assert!(others.clone().all(|(_, l)| *l < 0.5), "{hz} Hz leaked: {levels:?}");
        }
    }

    #[test]
    fn quieter_is_lower_and_silence_is_zero() {
        let loud = Analyzer::new().process(&sine(250.0, 0.3))[1];
        let quiet = Analyzer::new().process(&sine(250.0, 0.003))[1];
        assert!(quiet < loud && quiet > 0.0, "loud {loud} quiet {quiet}");
        assert_eq!(Analyzer::new().process(&[0.0; FRAME]), [0.0; BANDS]);
    }

    #[test]
    fn levels_fall_gradually() {
        let mut analyzer = Analyzer::new();
        let loud = analyzer.process(&sine(250.0, 0.3))[1];
        let after = analyzer.process(&[0.0; FRAME])[1];
        assert!((after - loud * RELEASE).abs() < 1e-6, "loud {loud} after {after}");
    }
}
```
