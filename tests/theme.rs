#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod events;
mod palette;

use std::sync::Arc;

use clap::Parser;
use crossterm::event::KeyCode;
use hearth::app::App;
use hearth::cli::Cli;
use hearth::config::Config;
use hearth::corpus::Corpus;
use hearth::scene::{ALL, SceneKind};
use hearth::theme::{self, Palette};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::fs;

use palette::colours;

use events::send_keys;

const AREA: Rect = Rect::new(0, 0, 100, 30);

fn frame(app: &mut App, ticks: usize) -> Buffer {
    for _ in 0..ticks {
        app.tick(AREA);
    }
    let mut buffer = Buffer::empty(AREA);
    app.render(AREA, &mut buffer);
    buffer
}

/// The colours of `before` that `after` does not have.
fn left_behind(before: &Palette, after: &Palette) -> Vec<Color> {
    let kept = colours(after);
    colours(before)
        .into_iter()
        .filter(|colour| !kept.contains(colour))
        .collect()
}

fn assert_none_of(buffer: &Buffer, foreign: &[Color], what: &str) {
    for position in buffer.area.positions() {
        let cell = &buffer[position];
        assert!(
            !foreign.contains(&cell.fg) && !foreign.contains(&cell.bg),
            "{what}: {:?} on {:?} at {position:?}",
            cell.fg,
            cell.bg
        );
    }
}

fn row(buffer: &Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol())
        .collect()
}

/// Given: fire beside life in two panes, on the default theme.
/// When: `t` is pressed once for each theme, with a frame after each.
/// Then: each frame shows no colour of the theme before it that the new
/// theme does not have, in either pane or the rule between them.
///
/// Why it matters: a pane that keeps the old palette shows two themes on
/// one screen, and on a light theme it reads as a dark hole.
#[test]
fn t_moves_every_pane_to_the_next_theme() {
    // Given:
    let mut app = App::new(SceneKind::Fire, 7, Arc::new(Corpus::embedded()));
    send_keys(&mut app, &[KeyCode::Char('v'), KeyCode::Enter]);
    frame(&mut app, 5);

    for pair in theme::THEMES
        .iter()
        .cycle()
        .take(theme::THEMES.len() + 1)
        .collect::<Vec<_>>()
        .windows(2)
    {
        let ((before, from), (after, to)) = (pair[0], pair[1]);

        // When:
        send_keys(&mut app, &[KeyCode::Char('t')]);

        // Then:
        let shown = frame(&mut app, 10);
        assert_none_of(
            &shown,
            &left_behind(from, to),
            &format!("{before} to {after}"),
        );
    }
}

/// Given: two fire scenes from one seed.
/// When: `t` is pressed in one once for each theme, so it wraps to the
/// default, and both run twenty ticks, past the notice.
/// Then: the two frames are the same.
///
/// Why it matters: the key cycles, so the last theme leads back to the
/// first and not to an end.
#[test]
fn t_wraps_from_the_last_theme_to_the_first() {
    // Given:
    let corpus = Arc::new(Corpus::embedded());
    let mut cycled = App::new(SceneKind::Fire, 7, Arc::clone(&corpus));
    let mut still = App::new(SceneKind::Fire, 7, corpus);

    // When:
    let presses = vec![KeyCode::Char('t'); theme::THEMES.len()];
    send_keys(&mut cycled, &presses);

    // Then:
    assert_eq!(frame(&mut cycled, 20), frame(&mut still, 20));
}

/// Given: the picker on the default theme, marking fire, which draws in
/// base and overlay, two colours the next theme changes.
/// When: `t` is pressed.
/// Then: the picker stays open, and no cell, the preview included, shows
/// a default colour that the next theme does not have.
///
/// Why it matters: the picker is where a user compares themes, so the
/// list and the scene beside it must change together.
#[test]
fn t_in_the_picker_moves_the_list_and_the_preview_to_the_next_theme() {
    // Given:
    let mut app = App::picker(7, Arc::new(Corpus::embedded()));
    send_keys(&mut app, &[KeyCode::Char('j'), KeyCode::Char('j')]);
    frame(&mut app, 5);

    // When:
    send_keys(&mut app, &[KeyCode::Char('t')]);

    // Then:
    assert!(app.is_picking());
    let (_, next) = theme::THEMES[1];
    assert_none_of(
        &frame(&mut app, 10),
        &left_behind(&theme::ROSE_PINE, next),
        "picker",
    );
}

fn shows(buffer: &Buffer, text: &str) -> bool {
    (0..buffer.area.height).any(|y| row(buffer, y).contains(text))
}

/// A theme change repaints the hourglass and keeps its timer.
/// Given: the hourglass on the default theme, moved on to the first break
/// and paused.
/// When: `t` is pressed.
/// Then: the frame still shows the first break with 5:00 left and paused,
/// and no default colour that the next theme does not have.
///
/// Why it matters: a timer that starts again at the first work round on a
/// colour change loses the round the user is in.
#[test]
fn t_keeps_the_hourglass_phase_and_pause() {
    // Given:
    let mut app = App::new(SceneKind::Hourglass, 7, Arc::new(Corpus::embedded()));
    frame(&mut app, 1);
    send_keys(&mut app, &[KeyCode::Char('n'), KeyCode::Char(' ')]);
    let status = "break 1/4 · 5:00 left · paused";
    assert!(shows(&frame(&mut app, 1), status));

    // When:
    send_keys(&mut app, &[KeyCode::Char('t')]);

    // Then:
    let shown = frame(&mut app, 10);
    assert!(shows(&shown, status), "{status:?} is gone");
    let (_, next) = theme::THEMES[1];
    assert_none_of(&shown, &left_behind(&theme::ROSE_PINE, next), "hourglass");
}

/// Given: fire on the default theme.
/// When: `t` is pressed.
/// Then: the top row of the frame names the next theme.
///
/// Why it matters: two dark themes can look alike at a glance, and the
/// name says which one the key chose.
#[test]
fn t_names_the_new_theme_in_the_notice() {
    // Given:
    let mut app = App::new(SceneKind::Fire, 7, Arc::new(Corpus::embedded()));

    // When:
    send_keys(&mut app, &[KeyCode::Char('t')]);

    // Then:
    let (name, _) = theme::THEMES[1];
    let top = row(&frame(&mut app, 1), 0);
    assert!(top.contains(name), "{top:?}");
}

/// Every scene and the picker use the configured palette.
/// Given: a file naming each non-default theme.
/// When: the picker and every scene render under that theme.
/// Then: the frames have no foreign palette or missing foreground or background.
/// Why it matters: a retained dark surface can hide text on a light theme.
#[test]
fn a_theme_in_the_file_colours_every_scene_and_the_picker() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("config.toml");
    let corpus = Arc::new(Corpus::embedded());
    for &(name, palette) in &theme::THEMES[1..] {
        // Given:
        fs::write(&path, format!("theme = \"{name}\"\n")).unwrap();
        let config = Config::load(&path).unwrap();
        let foreign = left_behind(&theme::ROSE_PINE, palette);
        for scene in std::iter::once(None).chain(ALL.iter().copied().map(Some)) {
            // When:
            let cli = Cli::parse_from(
                ["hearth", "--seed", "7"]
                    .into_iter()
                    .chain(scene.map(SceneKind::name)),
            );
            let mut app = cli.app(&config, Arc::clone(&corpus));
            let shown = frame(&mut app, 40);

            // Then:
            let case = format!("{name} {scene:?}");
            assert_none_of(&shown, &foreign, &case);
            for position in AREA.positions() {
                let cell = &shown[position];
                assert_ne!(cell.bg, Color::Reset, "terminal bg {case} at {position:?}");
                if !cell.symbol().trim().is_empty() {
                    assert_ne!(cell.fg, Color::Reset, "terminal fg {case} at {position:?}");
                }
            }
        }
    }
}
