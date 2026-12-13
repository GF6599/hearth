#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::thread;
use std::time::{Duration, Instant};

use hearth::sound::{self, Cue, Mixer};

const RATE: u32 = 48_000;
const CUES: [Cue; 4] = [Cue::Typing, Cue::Fire, Cue::River, Cue::Tide { swell: 1.0 }];

/// Waits until `cue` is decoded, for half a minute at the most.
fn wait_for(cue: Cue) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !sound::decoded(cue) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
}

fn decoded() -> Vec<Cue> {
    CUES.into_iter()
        .filter(|cue| sound::decoded(*cue))
        .collect()
}

/// Loads requested clips and releases them after playback.
/// Given: an idle mixer and a prepared river recording.
/// When: fire plays and fades out, then a storm is prepared.
/// Then: fire is audible and releases its samples, and thunder is ready with the storm.
/// Why it matters: scene changes must preserve sound without retaining every visited clip.
#[test]
fn a_recording_decodes_when_its_cue_first_comes() {
    // Given:
    let mut mixer = Mixer::new(RATE);
    assert_eq!(decoded(), [], "decoded by a new mixer");

    // When:
    sound::prepare(Cue::River);

    // Then:
    wait_for(Cue::River);
    assert_eq!(decoded(), [Cue::River]);

    // And when:
    let mut frames = vec![0.0; RATE as usize / 5];
    mixer.play(Cue::Fire);
    mixer.render(&mut frames);

    // Then:
    let loudest = frames.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
    assert!(loudest >= 1e-3, "the fire plays at {loudest} at the most");
    assert_eq!(decoded(), [Cue::Fire, Cue::River]);

    // And: finished clips release their decoded samples.
    frames.resize(RATE as usize * 2, 0.0);
    mixer.render(&mut frames);
    assert!(!sound::decoded(Cue::Fire), "silent fire kept its recording");

    // And when:
    sound::prepare(Cue::Storm);
    wait_for(Cue::Storm);

    // Then:
    assert!(sound::decoded(Cue::Storm), "the storm is not decoded");
    assert!(sound::decoded(Cue::Thunder), "the thunder is not decoded");
}
