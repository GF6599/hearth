#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod pixels;

use std::collections::HashSet;

use hearth::scene::{FRAMES_PER_TICK, Rng, Scene};
use hearth::scenes::matrix::{self, Matrix};
use hearth::theme::{self, Palette};
use rand::SeedableRng;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;
use unicode_width::UnicodeWidthChar;

const WIDE: Rect = Rect::new(0, 0, 60, 24);

fn scene_in(seed: u64, palette: &'static Palette) -> Matrix {
    Matrix::new(Rng::seed_from_u64(seed), palette)
}

fn scene(seed: u64) -> Matrix {
    scene_in(seed, &theme::ROSE_PINE)
}

/// Moves the scene one frame on, as a pane at 1× does. `frame` counts from 0.
fn frame(scene: &mut Matrix, area: Rect, frame: u32) {
    let quarter = frame % FRAMES_PER_TICK;
    if quarter == 0 {
        scene.tick(area);
    }
    scene.set_progress(f64::from(quarter) / f64::from(FRAMES_PER_TICK));
}

/// Whether a colour leans to iris. Pine, foam and text have no more red
/// than green, and iris has.
fn is_violet(colour: Color) -> bool {
    matches!(colour, Color::Rgb(red, green, _) if red > green.saturating_add(12))
}

fn ticked(seed: u64, area: Rect, ticks: usize) -> Matrix {
    let mut scene = scene(seed);
    for _ in 0..ticks {
        scene.tick(area);
    }
    scene
}

fn render(scene: &Matrix, area: Rect, canvas: Rect) -> Buffer {
    let mut buffer = Buffer::empty(canvas);
    scene.render(area, &mut buffer);
    buffer
}

fn cells(buffer: &Buffer) -> impl Iterator<Item = (Position, &ratatui::buffer::Cell)> {
    buffer
        .area
        .positions()
        .map(|position| (position, &buffer[position]))
}

/// The row of the near head in each column, or none where no head shows.
/// Only a near head takes the text colour.
fn heads(buffer: &Buffer) -> Vec<Option<u16>> {
    (0..buffer.area.width)
        .map(|x| {
            let rows: Vec<u16> = (0..buffer.area.height)
                .filter(|&y| buffer[(x, y)].fg == theme::ROSE_PINE.text)
                .collect();
            assert!(rows.len() <= 1, "column {x} shows {} heads", rows.len());
            rows.first().copied()
        })
        .collect()
}

/// Given: the glyph table.
/// When: each glyph is measured.
/// Then: every one is one cell wide.
///
/// Why it matters: a two-cell glyph pushes the rest of its row one cell
/// right, which tears every column to its right.
#[test]
fn every_glyph_in_the_table_is_one_cell_wide() {
    for glyph in matrix::glyphs() {
        assert_eq!(glyph.width(), Some(1), "{glyph:?} is not one cell");
    }
}

/// Given: a scene ticked forty times on a small area.
/// When: it renders.
/// Then: it drew something, and every drawn cell is a glyph from the table.
///
/// Why it matters: the width test above covers the render only when the
/// render draws from the table it measured.
#[test]
fn every_drawn_cell_comes_from_the_glyph_table() {
    // Given, when:
    let area = Rect::new(0, 0, 12, 10);
    let buffer = render(&ticked(7, area, 40), area, area);
    let table: Vec<char> = matrix::glyphs().collect();

    // Then:
    let drawn: Vec<char> = cells(&buffer)
        .filter(|(_, cell)| cell.symbol() != " ")
        .map(|(_, cell)| cell.symbol().chars().next().unwrap())
        .collect();
    assert!(!drawn.is_empty());
    for glyph in drawn {
        assert!(table.contains(&glyph), "{glyph:?} is not in the table");
    }
}

/// Given: a scene on a sixty by twenty-four area.
/// When: it runs 240 frames, with a render after each.
/// Then: between two frames that both show a column's near head, the head
/// stays or falls one row, and every head that shows falls.
///
/// Why it matters: a head that skips a row between two frames reads as a
/// jump and not as rain.
#[test]
fn a_head_falls_one_row_at_a_time() {
    // Given:
    let mut scene = scene(7);
    frame(&mut scene, WIDE, 0);
    let mut previous = heads(&render(&scene, WIDE, WIDE));
    let mut shown = vec![false; usize::from(WIDE.width)];
    let mut fell = shown.clone();

    // When:
    for each in 1..240 {
        frame(&mut scene, WIDE, each);
        let current = heads(&render(&scene, WIDE, WIDE));

        // Then:
        for (x, (before, after)) in previous.iter().zip(&current).enumerate() {
            if let (Some(before), Some(after)) = (before, after) {
                assert!(
                    *after == *before || *after == before + 1,
                    "column {x} head went from row {before} to row {after}"
                );
                shown[x] = true;
                fell[x] |= after > before;
            }
        }
        previous = current;
    }
    assert!(shown.contains(&true), "no near head shows");
    assert_eq!(fell, shown);
}

/// Given: a scene between two ticks.
/// When: its progress moves a quarter of a tick, and then stays.
/// Then: the first change draws a new picture, and the second asks for none.
///
/// Why it matters: rain that moves only on a tick steps sixteen times a
/// second, which the eye sees as a stutter.
#[test]
fn the_rain_glides_between_two_ticks() {
    // Given:
    let mut scene = ticked(7, WIDE, 40);
    let before = render(&scene, WIDE, WIDE);

    // When:
    let moved = scene.set_progress(0.25);
    let after = render(&scene, WIDE, WIDE);

    // Then:
    assert!(moved);
    assert_ne!(before, after);
    assert!(!scene.set_progress(0.25));
}

/// Given: a wide scene after forty ticks.
/// When: it renders.
/// Then: its glyphs take at least thirty shades, from the text colour of a
/// near head down to under half the brightness of pine.
///
/// Why it matters: depth and a smooth tail are both only shades here,
/// because a terminal draws each glyph at one size.
#[test]
fn the_rain_fades_through_many_shades() {
    // Given, when:
    let buffer = render(&ticked(7, WIDE, 40), WIDE, WIDE);

    // Then:
    let shades: HashSet<Color> = cells(&buffer)
        .filter(|(_, cell)| cell.symbol() != " ")
        .map(|(_, cell)| cell.fg)
        .collect();
    assert!(shades.len() >= 30, "{} shades", shades.len());
    assert!(shades.contains(&theme::ROSE_PINE.text), "no near head");
    let dimmest = shades.iter().map(|&each| theme::luma(each)).min().unwrap();
    assert!(dimmest < theme::luma(theme::ROSE_PINE.pine) / 2);
}

/// Given: a wide scene, run for forty ticks.
/// When: it renders.
/// Then: every near head lies on a lit background, and most of the pane
/// keeps the background it had.
///
/// Why it matters: the light is what sets a near drop in front of the rest,
/// and a light over the whole pane would set nothing apart.
#[test]
fn a_light_falls_round_each_near_head() {
    // Given, when:
    let buffer = render(&ticked(7, WIDE, 40), WIDE, WIDE);

    // Then:
    let heads: Vec<_> = cells(&buffer)
        .filter(|(_, cell)| cell.fg == theme::ROSE_PINE.text && cell.symbol() != " ")
        .collect();
    assert!(!heads.is_empty());
    for (position, head) in heads {
        assert_ne!(head.bg, Color::Reset, "the head at {position} is unlit");
    }
    let lit = cells(&buffer)
        .filter(|(_, cell)| cell.bg != Color::Reset)
        .count();
    assert!(lit * 2 < buffer.content.len(), "{lit} cells are lit");
}

/// Given: each flat theme, whose base is the terminal's own background.
/// When: the scene runs forty ticks and renders.
/// Then: no cell has a background of its own.
///
/// Why it matters: a tint over a see-through background is an opaque patch
/// that hides the user's wallpaper.
#[test]
fn a_flat_theme_gets_no_light() {
    for palette in &theme::FLAT_THEMES {
        // Given:
        let mut scene = scene_in(7, palette);

        // When:
        for _ in 0..40 {
            scene.tick(WIDE);
        }
        let buffer = render(&scene, WIDE, WIDE);

        // Then:
        assert!(cells(&buffer).any(|(_, cell)| cell.symbol() != " "));
        for (position, cell) in cells(&buffer) {
            assert_eq!(cell.bg, Color::Reset, "{position} is tinted");
        }
    }
}

/// Given: a wide scene.
/// When: it runs 600 ticks.
/// Then: some frames show a violet drop, and violet never takes more than a
/// tenth of the glyphs.
///
/// Why it matters: the violet drop is a surprise, and a common surprise is
/// only a second colour.
#[test]
fn a_violet_drop_falls_now_and_then() {
    // Given:
    let mut scene = scene(7);
    let mut seen = false;

    // When:
    for tick in 0..600 {
        scene.tick(WIDE);
        let buffer = render(&scene, WIDE, WIDE);
        let drawn = cells(&buffer).filter(|(_, cell)| cell.symbol() != " ");
        let (violet, all) = drawn.fold((0, 0), |(violet, all), (_, cell)| {
            (violet + usize::from(is_violet(cell.fg)), all + 1)
        });

        // Then:
        assert!(violet * 10 <= all, "tick {tick}: {violet} of {all}");
        seen |= violet > 0;
    }
    assert!(seen, "no violet drop fell");
}

/// Given: areas of one column, one row, one cell and no cells, inside a
/// larger canvas.
/// When: the scene ticks and renders fifty times on each.
/// Then: no cell outside the area is touched, and each non-empty area
/// gets at least one glyph.
#[test]
fn nothing_is_written_outside_a_narrow_area() {
    let canvas = Rect::new(0, 0, 10, 10);
    for area in [
        Rect::new(3, 3, 1, 6),
        Rect::new(3, 3, 6, 1),
        Rect::new(3, 3, 1, 1),
        Rect::new(3, 3, 0, 0),
    ] {
        // Given:
        let mut scene = scene(7);
        let mut drew = false;

        // When:
        for _ in 0..50 {
            scene.tick(area);
            let buffer = render(&scene, area, canvas);

            // Then:
            for (position, cell) in cells(&buffer) {
                if area.contains(position) {
                    drew |= cell.symbol() != " ";
                }
            }
            pixels::assert_blank_outside(&buffer, area);
        }
        assert_eq!(drew, area.area() > 0, "drew={drew} on {area:?}");
    }
}
