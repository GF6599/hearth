#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use hearth::scene::{Rng, Scene};
use hearth::scenes::aquarium::Aquarium;
use hearth::sound::Cue;
use hearth::theme;
use rand::SeedableRng;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// Stocks fish that fit in one row of water.
/// Given: a pane with a surface and one underwater row.
/// When: the aquarium stocks and moves fish.
/// Then: a single-row fish appears and no taller sprite is clipped.
/// Why it matters: choosing a tall fish in shallow water leaves no valid spawn depth.
#[test]
fn shallow_water_stocks_only_single_row_fish() {
    // Given:
    let area = Rect::new(0, 0, 20, 2);
    // When:
    for seed in 0..16 {
        let mut tank = Aquarium::new(Rng::seed_from_u64(seed), &theme::ROSE_PINE);
        let mut saw_fish = false;
        for _ in 0..100 {
            tank.tick(area);
            let mut buf = Buffer::empty(area);
            tank.render(area, &mut buf);
            // Then:
            for cell in buf.content() {
                if cell.fg == theme::ROSE_PINE.pine {
                    continue;
                }
                assert!(!matches!(cell.symbol(), "(" | ")" | "/" | "\\" | "^" | "_"));
                saw_fish |= matches!(cell.symbol(), "<" | ">");
            }
        }
        assert!(saw_fish, "seed {seed} never stocked the shallow tank");
    }
}

fn cues_of_one_tick(scene: &mut Aquarium, area: Rect) -> Vec<Cue> {
    scene.tick(area);
    let mut cues = Vec::new();
    scene.drain_cues(&mut cues);
    cues
}

/// The aquarium sends its cue on each tick while it has cells to draw in.
/// Given: a new aquarium.
/// When: it ticks in a pane, then in a pane with no cells.
/// Then: each tick in the pane sends one aquarium cue, and a tick with no
/// cells sends none.
///
/// Why it matters: the recording holds only a moment past its last cue, so
/// a tick with no cue is heard as a gap, and a tank that nobody can see must
/// not be heard.
#[test]
fn an_aquarium_in_a_pane_sends_one_cue_each_tick() {
    // Given:
    let mut scene = Aquarium::new(Rng::seed_from_u64(7), &theme::ROSE_PINE);

    for _ in 0..3 {
        // When:
        let cues = cues_of_one_tick(&mut scene, Rect::new(0, 0, 20, 10));

        // Then:
        assert_eq!(cues, [Cue::Aquarium]);
    }

    // When:
    let cues = cues_of_one_tick(&mut scene, Rect::new(0, 0, 0, 10));

    // Then:
    assert_eq!(cues, []);
}
