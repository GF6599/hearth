#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod pixels;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use hearth::clock::Clock;
use hearth::octant::{CELL_HEIGHT, CELL_WIDTH};
use hearth::scene::{Control, Rng, Scene, TICK_RATE};
use hearth::scenes::hourglass::{Hourglass, Lengths};
use hearth::theme::{self, Palette};
use rand::SeedableRng;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

const AREA: Rect = Rect::new(0, 0, 100, 30);
const PALETTE: &Palette = &theme::ROSE_PINE;
const GLASS: Color = PALETTE.subtle;
const FRAME: Color = PALETTE.pine;
const WORK_SAND: Color = PALETTE.gold;
const BREAK_SAND: Color = PALETTE.foam;
const DONE: Color = PALETTE.iris;
const TO_DO: Color = PALETTE.muted;
const WORK: Duration = Lengths::DEFAULT.work;
const BREAK: Duration = Lengths::DEFAULT.r#break;
const LONG_BREAK: Duration = Lengths::DEFAULT.long_break;
/// Ticks with the clock held still, enough for the last grain to fall the
/// height of the glass and settle.
const SETTLE: u32 = 300;

/// A scene on a clock that the test moves by hand.
fn hourglass(seed: u64) -> (Hourglass, Rc<Cell<Duration>>) {
    hourglass_with(seed, Lengths::DEFAULT)
}

fn hourglass_with(seed: u64, lengths: Lengths) -> (Hourglass, Rc<Cell<Duration>>) {
    hourglass_on(seed, PALETTE, lengths)
}

fn hourglass_on(
    seed: u64,
    palette: &'static Palette,
    lengths: Lengths,
) -> (Hourglass, Rc<Cell<Duration>>) {
    let now = Rc::new(Cell::new(Duration::ZERO));
    let hand = Rc::clone(&now);
    let clock = Clock::new(move || hand.get());
    (
        Hourglass::new(Rng::seed_from_u64(seed), palette, clock, lengths),
        now,
    )
}

/// The colour of each part of the hourglass on the base.
const PARTS: [Color; 7] = [
    PALETTE.base,
    GLASS,
    FRAME,
    WORK_SAND,
    BREAK_SAND,
    DONE,
    TO_DO,
];

/// The part a pixel shows: the part whose colour lies nearest its own. The
/// sand is shaded, so its pixels are mixes near the sand's colour, and
/// each must still read as that sand and as no other part.
fn part(colour: Color) -> Color {
    PARTS
        .into_iter()
        .min_by(|one, other| {
            pixels::distance(colour, *one).total_cmp(&pixels::distance(colour, *other))
        })
        .unwrap()
}

fn render(scene: &Hourglass, area: Rect, canvas: Rect) -> Buffer {
    let mut buffer = Buffer::empty(canvas);
    scene.render(area, &mut buffer);
    buffer
}

/// The lit pixels of a render, those in any colour but the base, in pixels
/// from the top left of the area, each with its colour.
fn lit_pixels(buffer: &Buffer, area: Rect) -> Vec<((usize, usize), Color)> {
    pixels::showing(buffer, area, |colour| colour != PALETTE.base)
}

/// Whether a cell draws a pixel in `colour`.
fn shows(buffer: &Buffer, position: (u16, u16), colour: Color) -> bool {
    pixels::shown(&buffer[position]).is_some_and(|shown| shown.contains(&colour))
}

/// The work sand above the neck and below it.
fn sand(buffer: &Buffer, area: Rect) -> (usize, usize) {
    sand_in(buffer, area, WORK_SAND)
}

/// Ticks the scene with the clock moving at the tick rate, until the clock
/// reads `until`.
fn run(scene: &mut Hourglass, now: &Cell<Duration>, until: Duration, area: Rect) {
    while now.get() < until {
        now.set((now.get() + TICK_RATE).min(until));
        scene.tick(area);
    }
}

/// The sand leaves the top as the work phase runs, and piles in the bottom.
/// Given: a full glass at a hundred by thirty, on a clock the test moves.
/// When: the clock runs at the tick rate to half the work phase, then to
/// one tick before its end, when the glass turns, and the sand settles.
/// Then: half the grains have left the top at half the phase. Before the
/// end one grain is left in the top, the rest is in the bottom, and each
/// grain there rests on sand or glass below it and on both sides below it.
/// No grain is lost, and every grain lies between the walls of the glass.
///
/// Why it matters: a timer whose sand runs out early or late tells the
/// wrong time, and a grain that hangs in the air reads as a fault.
#[test]
fn the_sand_leaves_the_top_as_the_work_phase_runs() {
    // Given:
    let (mut scene, now) = hourglass(7);
    scene.tick(AREA);
    let (total, below) = sand(&render(&scene, AREA, AREA), AREA);
    assert!(total > 100, "{total} grains");
    assert_eq!(below, 0, "sand below the neck at the start");

    // When:
    let mut step = Duration::ZERO;
    while step < WORK / 2 {
        step += WORK / 40;
        run(&mut scene, &now, step, AREA);
        let buffer = render(&scene, AREA, AREA);
        let (top, bottom) = sand(&buffer, AREA);
        assert_eq!(top + bottom, total, "grains at {step:?}");
        for ((x, y), colour) in lit_pixels(&buffer, AREA) {
            if part(colour) != WORK_SAND {
                continue;
            }
            let row = u16::try_from(y / CELL_HEIGHT).unwrap();
            let column = u16::try_from(x / CELL_WIDTH).unwrap();
            let wall = |other: u16| shows(&buffer, (other, row), GLASS);
            assert!(
                (0..column).any(wall) && (column + 1..AREA.width).any(wall),
                "a grain at {:?} outside the glass at {step:?}",
                (x, y)
            );
        }
    }

    // Then:
    let (top, _) = sand(&render(&scene, AREA, AREA), AREA);
    assert!(
        top.abs_diff(total / 2) <= 2,
        "{top} of {total} grains in the top at half the phase"
    );

    // When:
    run(&mut scene, &now, WORK - TICK_RATE, AREA);
    for _ in 0..SETTLE {
        scene.tick(AREA);
    }

    // Then:
    let buffer = render(&scene, AREA, AREA);
    assert_eq!(sand(&buffer, AREA), (1, total - 1), "before the end");
    let neck = usize::from(AREA.height / 2) * CELL_HEIGHT;
    let lit = lit_pixels(&buffer, AREA);
    let held = |x: usize, y: usize| {
        let row = u16::try_from(y / CELL_HEIGHT).unwrap();
        let column = u16::try_from(x / CELL_WIDTH).unwrap();
        shows(&buffer, (column, row), GLASS)
            || lit
                .iter()
                .any(|(pixel, colour)| *pixel == (x, y) && part(*colour) == WORK_SAND)
    };
    for ((x, y), colour) in &lit {
        if part(*colour) == WORK_SAND && *y >= neck {
            assert!(
                held(*x, y + 1) && held(x - 1, y + 1) && held(x + 1, y + 1),
                "a grain at {:?} does not rest",
                (x, y)
            );
        }
    }
}

/// A resize keeps the share of sand in the top.
/// Given: a glass a quarter through the work phase at a hundred by thirty.
/// When: the pane shrinks to sixty by twenty.
/// Then: the glass holds fewer grains, and the share in the top stays the
/// same to within a fiftieth.
///
/// Why it matters: a resize that refills or empties the glass would tell
/// the wrong time.
#[test]
fn a_resize_keeps_the_share_of_sand() {
    // Given:
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK / 4, AREA);
    for _ in 0..SETTLE {
        scene.tick(AREA);
    }
    let (top, bottom) = sand(&render(&scene, AREA, AREA), AREA);
    let share = top as f32 / (top + bottom) as f32;

    // When:
    let small = Rect::new(0, 0, 60, 20);
    scene.tick(small);

    // Then:
    let (small_top, small_bottom) = sand(&render(&scene, small, small), small);
    assert!(small_top + small_bottom < top + bottom);
    let small_share = small_top as f32 / (small_top + small_bottom) as f32;
    assert!(
        (small_share - share).abs() < 0.02,
        "{small_share} in the top after the resize, {share} before"
    );
}

/// Given: a glass that ticked on a hundred by thirty area.
/// When: it renders on a twenty by six area inside a larger canvas before
/// it ticks there, then ticks and renders on that area, on one cell, on a
/// row of no height, and on none.
/// Then: it draws without a panic, and no cell outside the area is touched.
#[test]
fn a_smaller_area_draws_only_inside_it() {
    // Given:
    let canvas = Rect::new(0, 0, 40, 12);
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK / 3, AREA);
    let inside_only = |buffer: &Buffer, area: Rect| {
        for position in canvas.positions() {
            if !area.contains(position) {
                assert_eq!(buffer[position].symbol(), " ", "glyph outside {area:?}");
                assert_eq!(buffer[position].fg, Color::Reset, "colour outside {area:?}");
            }
        }
    };

    // When, then:
    let first = Rect::new(3, 2, 20, 6);
    inside_only(&render(&scene, first, canvas), first);
    for area in [
        first,
        Rect::new(3, 2, 1, 1),
        Rect::new(3, 2, 5, 0),
        Rect::new(3, 2, 0, 0),
    ] {
        scene.tick(area);
        inside_only(&render(&scene, area, canvas), area);
    }
}

/// The glass has round bulbs and stands in a frame.
/// Given: a glass at a hundred by thirty.
/// When: it renders.
/// Then: the glass is narrowest on the middle row. Each bulb is widest on a
/// row between its end and the neck, so it curves in at both ends. A frame
/// plate lies across the rows above and below the glass, wider than the
/// glass, and a frame post stands either side of every row of the glass.
///
/// Why it matters: two straight cones read as a diagram, not as an
/// hourglass.
#[test]
fn the_glass_has_round_bulbs_in_a_frame() {
    // Given:
    let (mut scene, _) = hourglass(7);
    scene.tick(AREA);

    // When:
    let buffer = render(&scene, AREA, AREA);

    // Then:
    // The hint's words can share the glass colour, and only the pixels of
    // the canvas draw the glass. The posts are glyphs and not pixels.
    let cells = |row: u16, colour: Color| -> Vec<u16> {
        (0..AREA.width)
            .filter(|&column| {
                let cell = &buffer[(column, row)];
                match pixels::shown(cell) {
                    Some(shown) => shown.contains(&colour),
                    None => cell.fg == colour && colour != GLASS,
                }
            })
            .collect()
    };
    let glass: Vec<(u16, u16, u16)> = (0..AREA.height)
        .filter_map(|row| {
            let walls = cells(row, GLASS);
            Some((row, *walls.first()?, *walls.last()?))
        })
        .collect();
    let (first, last) = (glass.first().unwrap().0, glass.last().unwrap().0);
    let width = |row: u16| {
        glass
            .iter()
            .find(|(at, _, _)| *at == row)
            .map(|(_, left, right)| right - left)
            .unwrap()
    };
    let neck = AREA.height / 2;
    assert!(
        glass.iter().all(|(row, _, _)| width(*row) >= width(neck)),
        "the neck is not the narrowest row: {glass:?}"
    );
    for bulb in [first..neck, neck + 1..last + 1] {
        let widest = bulb.clone().map(width).max().unwrap();
        let ends = [bulb.start, bulb.end - 1];
        for end in ends {
            assert!(
                width(end) < widest,
                "row {end} is as wide as the bulb's widest row: {glass:?}"
            );
        }
    }
    let (outer_left, outer_right) = (
        glass.iter().map(|(_, left, _)| *left).min().unwrap(),
        glass.iter().map(|(_, _, right)| *right).max().unwrap(),
    );
    for plate in [first - 1, last + 1] {
        let frame = cells(plate, FRAME);
        assert!(
            frame.first().is_some_and(|left| *left < outer_left)
                && frame.last().is_some_and(|right| *right > outer_right),
            "no plate across row {plate}"
        );
    }
    for (row, left, right) in &glass {
        let frame = cells(*row, FRAME);
        assert!(
            frame.iter().any(|post| post < left) && frame.iter().any(|post| post > right),
            "no post beside row {row}"
        );
    }
}

/// The grains of one colour above the neck and below it: the pixels that
/// read as that sand. The neck is the middle row of the pane.
fn sand_in(buffer: &Buffer, area: Rect, colour: Color) -> (usize, usize) {
    let neck = usize::from(area.height / 2) * CELL_HEIGHT;
    lit_pixels(buffer, area)
        .into_iter()
        .filter(|(_, lit)| part(*lit) == colour)
        .fold((0, 0), |(top, bottom), ((_, y), _)| {
            if y < neck {
                (top + 1, bottom)
            } else {
                (top, bottom + 1)
            }
        })
}

/// The finished rounds the marks beside the glass show: cells solid in the
/// colour of a finished round.
fn rounds_done(buffer: &Buffer, area: Rect) -> usize {
    area.positions()
        .filter(|position| pixels::shown(&buffer[*position]) == Some([DONE; 8]))
        .count()
}

/// The rounds to come that the marks show: cells whose middle two rows of
/// pixels are in the colour of a round to come, with the base above and
/// below.
fn rounds_to_do(buffer: &Buffer, area: Rect) -> usize {
    let (base, mark) = (PALETTE.base, TO_DO);
    area.positions()
        .filter(|position| {
            pixels::shown(&buffer[*position])
                == Some([base, base, mark, mark, mark, mark, base, base])
        })
        .count()
}

/// The glass turns over at the end of the work phase and fills with break
/// sand.
/// Given: a glass at a hundred by thirty near the end of the work phase.
/// When: the clock runs three seconds past the end.
/// Then: before the end the sand is in the work colour, and after it every
/// grain is in the break colour, and nearly all of it is back in the top.
///
/// Why it matters: a glass that does not turn stops keeping time, and sand
/// in the work colour during a break shows the wrong phase.
#[test]
fn the_glass_turns_at_the_end_of_a_phase_to_break_sand() {
    // Given:
    let (mut scene, now) = hourglass(7);
    scene.tick(AREA);
    let (total, _) = sand(&render(&scene, AREA, AREA), AREA);
    run(&mut scene, &now, WORK - Duration::from_secs(1), AREA);
    let (_, bottom) = sand(&render(&scene, AREA, AREA), AREA);
    assert!(
        bottom > total * 9 / 10,
        "{bottom} of {total} below before the end"
    );

    // When:
    run(&mut scene, &now, WORK + Duration::from_secs(3), AREA);

    // Then:
    let buffer = render(&scene, AREA, AREA);
    assert_eq!(
        sand_in(&buffer, AREA, WORK_SAND),
        (0, 0),
        "work sand after the turn"
    );
    let (top, bottom) = sand_in(&buffer, AREA, BREAK_SAND);
    assert_eq!(top + bottom, total, "break sand after the turn");
    assert!(
        top > total * 95 / 100,
        "{top} of {total} in the top after the turn"
    );
}

/// The marks count the rounds, and the long break follows the fourth.
/// Given: a glass at a hundred by thirty.
/// When: the clock runs through four work rounds, their breaks, the long
/// break and into the next round, and the glass is read halfway through
/// several phases.
/// Then: the marks show the work rounds finished in the cycle as solid
/// cells and the rest of the four as smaller blocks, and the sand is in the
/// work colour in work and the break colour in a break, also ten seconds
/// after a short break after the fourth round would have ended.
///
/// Why it matters: the long break is the point of counting rounds, and
/// marks that count wrong lose the cycle.
#[test]
fn the_marks_count_the_rounds_and_the_long_break_follows_the_fourth() {
    // Given:
    let (mut scene, now) = hourglass(7);
    let long_break = WORK * 4 + BREAK * 3;
    let checks = [
        (WORK / 2, 0, WORK_SAND),
        (WORK + BREAK / 2, 1, BREAK_SAND),
        (WORK + BREAK + WORK / 2, 1, WORK_SAND),
        (WORK * 3 + BREAK * 3 + WORK / 2, 3, WORK_SAND),
        (long_break + BREAK + Duration::from_secs(10), 4, BREAK_SAND),
        (long_break + LONG_BREAK + WORK / 2, 0, WORK_SAND),
    ];

    for (at, done, colour) in checks {
        // When:
        run(&mut scene, &now, at, AREA);

        // Then:
        let buffer = render(&scene, AREA, AREA);
        assert_eq!(rounds_done(&buffer, AREA), done, "rounds done at {at:?}");
        assert_eq!(
            rounds_to_do(&buffer, AREA),
            4 - done,
            "rounds to come at {at:?}"
        );
        let (top, bottom) = sand_in(&buffer, AREA, colour);
        assert!(top + bottom > 100, "no sand in its colour at {at:?}");
    }
}

/// The long break runs its own length.
/// Given: a glass at a hundred by thirty, run to just past the time a short
/// break after the fourth round would end.
/// When: it renders.
/// Then: the share of sand in the top is the share of the long break left.
///
/// Why it matters: a long break that drains at the pace of a short one
/// ends ten minutes early.
#[test]
fn the_long_break_drains_over_its_own_length() {
    // Given:
    let (mut scene, now) = hourglass(7);
    let into = BREAK + Duration::from_secs(10);
    run(&mut scene, &now, WORK * 4 + BREAK * 3 + into, AREA);

    // When:
    let buffer = render(&scene, AREA, AREA);

    // Then:
    let (top, bottom) = sand_in(&buffer, AREA, BREAK_SAND);
    let share = top as f32 / (top + bottom) as f32;
    let left = 1.0 - into.as_secs_f32() / LONG_BREAK.as_secs_f32();
    assert!(
        (share - left).abs() < 0.02,
        "{share} of the sand in the top, {left} of the long break left"
    );
}

/// The lengths set how long each phase runs.
/// Given: a glass whose work round lasts two minutes, its break one and its
/// long break three.
/// When: the clock runs three seconds past the end of the first round, and
/// three seconds past the end of the first break.
/// Then: the first time the sand is in the break colour, and the second
/// time it is in the work colour again, with the first round marked both times.
///
/// Why it matters: lengths set in the file that the glass ignores are a
/// setting the user saved for nothing.
#[test]
fn the_lengths_set_how_long_each_phase_runs() {
    // Given:
    let minute = Duration::from_secs(60);
    let lengths = Lengths {
        work: minute * 2,
        r#break: minute,
        long_break: minute * 3,
    };
    let (mut scene, now) = hourglass_with(7, lengths);
    let past = Duration::from_secs(3);

    for (at, colour, done) in [
        (lengths.work + past, BREAK_SAND, 1),
        (lengths.work + lengths.r#break + past, WORK_SAND, 1),
    ] {
        // When:
        run(&mut scene, &now, at, AREA);

        // Then:
        let buffer = render(&scene, AREA, AREA);
        let (top, _) = sand_in(&buffer, AREA, colour);
        assert!(
            top > 100,
            "the top is not full of sand in its colour at {at:?}"
        );
        assert_eq!(rounds_done(&buffer, AREA), done, "rounds done at {at:?}");
    }
}

/// The time left names the phase, the round and the minutes and seconds.
/// Given: a glass on the default lengths.
/// When: the clock reads the start, half a second and a second and a half
/// into the first work round, halfway through the first break, and the
/// start of the long break.
/// Then: the line above the glass reads "work 1/4 · 25:00 left" twice,
/// "work 1/4 · 24:59 left", "break 1/4 · 2:30 left" and "long break ·
/// 15:00 left".
///
/// Why it matters: a count that rounds down shows a second less than is
/// left.
#[test]
fn the_time_left_names_the_phase_and_the_round() {
    // Given:
    let (mut scene, now) = hourglass(7);
    let checks = [
        (Duration::ZERO, "work 1/4 · 25:00 left"),
        (Duration::from_millis(500), "work 1/4 · 25:00 left"),
        (Duration::from_millis(1_500), "work 1/4 · 24:59 left"),
        (WORK + BREAK / 2, "break 1/4 · 2:30 left"),
        (WORK * 4 + BREAK * 3, "long break · 15:00 left"),
    ];

    for (at, expected) in checks {
        // When:
        run(&mut scene, &now, at, AREA);
        scene.tick(AREA);

        // Then:
        assert_eq!(status_of(&scene, AREA), expected, "at {at:?}");
    }
}

fn colour_of(buffer: &Buffer, area: Rect, glyph: &str) -> Color {
    area.positions()
        .find(|position| buffer[*position].symbol() == glyph)
        .map(|position| buffer[position].fg)
        .unwrap_or_else(|| panic!("no {glyph} drawn"))
}

/// The colour of the glass's walls and of its sand. On each row between
/// the two posts the outermost cell with a lit pixel is wall. Near a cap or
/// the neck the wall spans more cells of a row, so the sand is the colour
/// most cells between the walls show apart from the wall's, or the wall's
/// when no other shows.
fn glass_and_sand(buffer: &Buffer, area: Rect) -> (Color, Color) {
    let lit = |position: (u16, u16)| -> Vec<Color> {
        let mut colours: Vec<Color> = pixels::shown(&buffer[position])
            .into_iter()
            .flatten()
            .filter(|colour| *colour != PALETTE.base)
            .collect();
        colours.dedup();
        colours
    };
    let mut glass = None;
    let mut inner: Vec<Color> = Vec::new();
    for row in area.top()..area.bottom() {
        let posts: Vec<u16> = (area.left()..area.right())
            .filter(|&column| buffer[(column, row)].symbol() == "\u{2503}")
            .collect();
        let [left, right] = posts[..] else {
            continue;
        };
        let inside: Vec<u16> = (left + 1..right)
            .filter(|&column| !lit((column, row)).is_empty())
            .collect();
        let (Some(first), Some(last)) = (inside.first(), inside.last()) else {
            continue;
        };
        glass.get_or_insert_with(|| lit((*first, row))[0]);
        inner.extend(
            inside
                .iter()
                .filter(|column| *column != first && *column != last)
                .flat_map(|column| lit((*column, row))),
        );
    }
    let glass = glass.expect("no glass");
    let sand = inner
        .iter()
        .filter(|colour| **colour != glass)
        .max_by_key(|colour| inner.iter().filter(|other| other == colour).count())
        .copied()
        .unwrap_or(glass);
    (glass, sand)
}

/// Each part of the hourglass reads in its own colour, and the glass is not
/// a dim grey.
/// Given: a glass at a hundred by thirty, halfway through the first work
/// round, then halfway through the first break.
/// When: it renders.
/// Then: the walls are in none of the theme's dim greys (base, surface,
/// overlay or muted). The frame, the walls, the work sand and the
/// break sand take four colours that differ from each other.
///
/// Why it matters: dim grey walls fade into the background, so the glass reads
/// as a few loose pixels, and two parts in one colour run together.
#[test]
fn each_part_reads_in_its_own_colour_and_the_glass_is_not_dim() {
    // Given:
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK / 2, AREA);

    // When:
    let work = render(&scene, AREA, AREA);
    run(&mut scene, &now, WORK + BREAK / 2, AREA);
    let rest = render(&scene, AREA, AREA);

    // Then:
    let frame = colour_of(&work, AREA, "\u{2503}");
    let (glass, work_sand) = glass_and_sand(&work, AREA);
    let (_, break_sand) = glass_and_sand(&rest, AREA);
    let greys = [
        PALETTE.base,
        PALETTE.surface,
        PALETTE.overlay,
        PALETTE.muted,
    ];
    assert!(
        !greys.contains(&glass),
        "the glass is a dim grey: {glass:?}"
    );
    let parts = [frame, glass, work_sand, break_sand];
    for (index, part) in parts.iter().enumerate() {
        assert!(
            !parts[index + 1..].contains(part),
            "two parts share a colour: frame, glass, work sand, break sand {parts:?}"
        );
    }
}

fn text_of(buffer: &Buffer, area: Rect, row: u16) -> String {
    (area.left()..area.right())
        .map(|column| buffer[(column, area.y + row)].symbol())
        .collect()
}

fn status_of(scene: &Hourglass, area: Rect) -> String {
    let shown = render(scene, area, area);
    let plate = plate_of(&shown, area, 0..area.height, '\u{2584}');
    text_of(&shown, area, plate - 1).trim().to_string()
}

fn plate_of(buffer: &Buffer, area: Rect, mut rows: impl Iterator<Item = u16>, plate: char) -> u16 {
    rows.find(|&row| text_of(buffer, area, row).contains(plate))
        .unwrap_or_else(|| panic!("no plate {plate:?}"))
}

fn frame_middle(buffer: &Buffer, area: Rect, row: u16, plate: &str) -> f32 {
    let frame: Vec<u16> = (0..area.width)
        .filter(|&column| buffer[(area.x + column, area.y + row)].symbol() == plate)
        .collect();
    f32::from(frame[0] + frame[frame.len() - 1]) / 2.0
}

fn text_middle(text: &str) -> f32 {
    let first = text.len() - text.trim_start().len();
    let last = text.trim_end().chars().count() - 1;
    (first + last) as f32 / 2.0
}

fn words_of(buffer: &Buffer, area: Rect, row: u16) -> String {
    text_of(buffer, area, row)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The keys under the glass name each control, and a narrow pane drops
/// keys from the end until the line fits.
/// Given: a glass at a hundred by thirty, then the same glass on a pane
/// twenty cells wide.
/// When: each ticks and renders.
/// Then: on the wide pane the row under the frame's lower plate reads
/// "space pause", "n next", "+/- 1 min", "e lengths" and "r restart", in
/// that order, centred under the frame to within two cells. The narrow pane
/// keeps "space pause" and drops the rest, and the frame still stands.
///
/// Why it matters: with nothing on screen to name the keys, a user cannot
/// find them, and a line wider than its pane is cut through a word.
#[test]
fn the_keys_under_the_glass_name_each_control() {
    // Given:
    let (mut scene, _) = hourglass(7);
    let narrow = Rect::new(0, 0, 20, 30);

    // When:
    scene.tick(AREA);
    let wide = render(&scene, AREA, AREA);

    // Then:
    let plate = plate_of(&wide, AREA, (0..AREA.height).rev(), '\u{2580}');
    let middle = frame_middle(&wide, AREA, plate, "\u{2580}");
    let text = text_of(&wide, AREA, plate + 1);
    let words = words_of(&wide, AREA, plate + 1);
    let places: Vec<usize> = [
        "space pause",
        "n next",
        "+/- 1 min",
        "e lengths",
        "r restart",
    ]
    .iter()
    .map(|key| {
        words
            .find(key)
            .unwrap_or_else(|| panic!("no {key} in {words:?}"))
    })
    .collect();
    assert!(places.is_sorted(), "the keys read {words:?}");
    assert!(
        (text_middle(&text) - middle).abs() <= 2.0,
        "the keys are centred on {}, the frame on {middle}",
        text_middle(&text)
    );

    // When:
    scene.tick(narrow);
    let small = render(&scene, narrow, narrow);

    // Then:
    let plate = plate_of(&small, narrow, (0..narrow.height).rev(), '\u{2580}');
    let words = words_of(&small, narrow, plate + 1);
    assert_eq!(words, "space pause", "the keys on a narrow pane");
    assert_eq!(colour_of(&small, narrow, "\u{2503}"), FRAME);
}

/// The line above the glass names the phase and the time left, and says
/// when the timer is paused.
/// Given: a glass at a hundred by thirty a minute and a half into the
/// first work round, then the same glass on a pane twenty cells wide.
/// When: each renders, running and then paused.
/// Then: on the wide pane the row over the frame's upper plate reads "work
/// 1/4 · 23:30 left", centred over the frame to within two cells, and
/// paused it reads "work 1/4 · 23:30 left · paused". The narrow pane has no
/// room for the phase, so it reads "23:30", and paused "23:30 · paused".
///
/// Why it matters: a timer that hides its time left until a key is
/// pressed, or that does not say it stopped, sends a user to work or to a
/// break at the wrong time.
#[test]
fn the_line_above_the_glass_names_the_phase_and_the_time_left() {
    // Given:
    let (mut scene, now) = hourglass(7);
    let narrow = Rect::new(0, 0, 20, 30);
    run(&mut scene, &now, Duration::from_secs(90), AREA);

    for (area, running, paused) in [
        (
            AREA,
            "work 1/4 · 23:30 left",
            "work 1/4 · 23:30 left · paused",
        ),
        (narrow, "23:30", "23:30 · paused"),
    ] {
        // When:
        scene.tick(area);
        let shown = render(&scene, area, area);

        // Then:
        let plate = plate_of(&shown, area, 0..area.height, '\u{2584}');
        assert_eq!(text_of(&shown, area, plate - 1).trim(), running);
        let middle = frame_middle(&shown, area, plate, "\u{2584}");
        let text = text_of(&shown, area, plate - 1);
        assert!(
            (text_middle(&text) - middle).abs() <= 2.0,
            "the line is centred on {}, the frame on {middle}",
            text_middle(&text)
        );

        // When:
        scene.control(Control::Pause);
        let shown = render(&scene, area, area);

        // Then:
        assert_eq!(text_of(&shown, area, plate - 1).trim(), paused);
        scene.control(Control::Pause);
    }
}

/// A pause holds the time left and the sand, and a resume goes on from
/// there.
/// Given: a glass a quarter through the first work round, with grains
/// still falling through the neck.
/// When: the timer pauses and the clock runs on five minutes, then it
/// resumes and the clock runs on one minute more.
/// Then: paused, the time left and every cell of the glass stay as they
/// were, the falling grains too. Resumed, the time left is one minute less
/// than at the pause, and the sand moves on.
///
/// Why it matters: a pause that lets the time run on, or that drops the
/// sand to where the clock would have it, loses the user's place in the
/// round.
#[test]
fn a_pause_holds_the_time_and_the_sand() {
    // Given:
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK / 4, AREA);
    let before = render(&scene, AREA, AREA);
    let left = status_of(&scene, AREA);

    // When:
    scene.control(Control::Pause);
    run(&mut scene, &now, WORK / 4 + Duration::from_secs(300), AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA).replace(" · paused", ""), left);
    let held = render(&scene, AREA, AREA);
    let status = plate_of(&before, AREA, 0..AREA.height, '\u{2584}') - 1;
    let changed = AREA
        .positions()
        .filter(|position| position.y != status)
        .filter(|position| held[*position] != before[*position])
        .count();
    assert_eq!(changed, 0, "cells of the glass changed while paused");

    // When:
    scene.control(Control::Pause);
    run(&mut scene, &now, WORK / 4 + Duration::from_secs(360), AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "work 1/4 · 17:45 left");
    assert_ne!(sand(&render(&scene, AREA, AREA), AREA), sand(&before, AREA));
}

fn outline(buffer: &Buffer, area: Rect) -> Vec<(usize, usize)> {
    lit_pixels(buffer, area)
        .into_iter()
        .filter(|(_, colour)| *colour == GLASS)
        .map(|(pixel, _)| pixel)
        .collect()
}

fn rises_then_falls(values: &[usize]) -> bool {
    let peak = values
        .iter()
        .enumerate()
        .max_by_key(|(index, value)| (**value, usize::MAX - index))
        .map_or(0, |(index, _)| index);
    values[..=peak].windows(2).all(|pair| pair[0] <= pair[1])
        && values[peak..].windows(2).all(|pair| pair[0] >= pair[1])
}

/// The glass is one smooth outline with a clear neck.
/// Given: a glass at a hundred by thirty.
/// When: it renders.
/// Then: every row of pixels from the top cap to the bottom cap holds a wall
/// on both sides of the middle, and the pixels of the outline touch each
/// other, diagonals included, as one line. From the neck out to each cap
/// the outline only widens and then only narrows. The neck is at most a
/// fifth as wide as the widest row, and no wall comes within a pixel of the
/// middle between the caps, so the neck stays open.
///
/// Why it matters: an outline drawn on every other row, or one that steps
/// at each cell, reads as loose pixels and not as glass, and a neck with no
/// clear channel reads as a gap in the glass.
#[test]
fn the_glass_is_one_smooth_outline_with_a_clear_neck() {
    // Given:
    let (mut scene, _) = hourglass(7);
    scene.tick(AREA);

    // When:
    let glass = outline(&render(&scene, AREA, AREA), AREA);

    // Then:
    let (top, bottom) = (
        glass.iter().map(|(_, y)| *y).min().unwrap(),
        glass.iter().map(|(_, y)| *y).max().unwrap(),
    );
    let (left, right) = (
        glass.iter().map(|(x, _)| *x).min().unwrap(),
        glass.iter().map(|(x, _)| *x).max().unwrap(),
    );
    let middle = (left + right) as f32 / 2.0;
    let width = |y: usize| {
        let row: Vec<usize> = glass
            .iter()
            .filter(|(_, at)| *at == y)
            .map(|(x, _)| *x)
            .collect();
        let (Some(first), Some(last)) = (row.iter().min(), row.iter().max()) else {
            panic!("no wall on row {y}");
        };
        assert!(
            (*first as f32) < middle && (*last as f32) > middle,
            "row {y} has a wall on one side only"
        );
        last - first
    };
    let widths: Vec<usize> = (top..=bottom).map(width).collect();

    let mut open = vec![glass[0]];
    let mut seen = vec![glass[0]];
    while let Some((x, y)) = open.pop() {
        for &(other_x, other_y) in &glass {
            if x.abs_diff(other_x) <= 1
                && y.abs_diff(other_y) <= 1
                && !seen.contains(&(other_x, other_y))
            {
                seen.push((other_x, other_y));
                open.push((other_x, other_y));
            }
        }
    }
    assert_eq!(seen.len(), glass.len(), "the outline breaks into pieces");

    let inner = &widths[1..widths.len() - 1];
    let neck = 1 + inner
        .iter()
        .enumerate()
        .min_by_key(|(_, width)| **width)
        .map(|(index, _)| index)
        .unwrap();
    let up: Vec<usize> = widths[..=neck].iter().rev().copied().collect();
    let down = &widths[neck..];
    assert!(
        rises_then_falls(&up) && rises_then_falls(down),
        "the outline does not widen and then narrow from the neck: {widths:?}"
    );
    let widest = *widths.iter().max().unwrap();
    assert!(
        widths[neck] * 5 <= widest,
        "the neck is {} pixels wide and the widest row {widest}",
        widths[neck]
    );
    for &(x, y) in &glass {
        assert!(
            y == top || y == bottom || (x as f32 - middle).abs() > 1.0,
            "a wall at {:?} closes the neck",
            (x, y)
        );
    }
}

/// The sand is lit on its top and shaded below.
/// Given: a glass at a hundred by thirty, a quarter through the work phase,
/// with its sand settled.
/// When: it renders.
/// Then: in the top bulb, the pixels on the top of the sand are lighter on
/// average than the pixels of sand eight rows under them, and every pixel
/// of sand reads as the work sand.
///
/// Why it matters: sand in one flat colour reads as a cut-out shape, and a
/// lit top over a shaded body reads as a heap of grains.
#[test]
fn the_sand_is_lit_on_top_and_shaded_below() {
    // Given:
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK / 4, AREA);
    for _ in 0..SETTLE {
        scene.tick(AREA);
    }

    // When:
    let buffer = render(&scene, AREA, AREA);

    // Then:
    let neck = usize::from(AREA.height / 2) * CELL_HEIGHT;
    let sand: Vec<((usize, usize), Color)> = lit_pixels(&buffer, AREA)
        .into_iter()
        .filter(|((_, y), colour)| *y < neck && part(*colour) == WORK_SAND)
        .collect();
    let at = |x: usize, y: usize| {
        sand.iter()
            .find(|(pixel, _)| *pixel == (x, y))
            .map(|(_, colour)| *colour)
    };
    let (mut tops, mut depths) = (Vec::new(), Vec::new());
    for &((x, y), colour) in &sand {
        let on_top = y == 0 || at(x, y - 1).is_none();
        if let (true, Some(deep)) = (on_top, at(x, y + 8)) {
            tops.push(theme::luma(colour));
            depths.push(theme::luma(deep));
        }
    }
    assert!(!tops.is_empty(), "no column of sand eight rows deep");
    let mean = |values: &[u32]| values.iter().sum::<u32>() / values.len() as u32;
    assert!(
        mean(&tops) > mean(&depths),
        "the top of the sand has a mean luma of {} and its depths {}",
        mean(&tops),
        mean(&depths)
    );
}

/// The outline is soft at its edge.
/// Given: a glass at a hundred by thirty.
/// When: it renders.
/// Then: some pixel within two pixels of a pixel of the glass is a mix of
/// the glass and the base.
///
/// Why it matters: an outline in whole pixels of one colour steps at each
/// pixel, and a mix at its edge lets it follow the curve between them.
#[test]
fn the_outline_has_mixes_of_the_glass_and_the_base_at_its_edge() {
    // Given:
    let (mut scene, _) = hourglass(7);
    scene.tick(AREA);

    // When:
    let lit = lit_pixels(&render(&scene, AREA, AREA), AREA);

    // Then:
    let glass: Vec<(usize, usize)> = lit
        .iter()
        .filter(|(_, colour)| *colour == GLASS)
        .map(|(pixel, _)| *pixel)
        .collect();
    let soft = lit.iter().any(|((x, y), colour)| {
        pixels::between(*colour, PALETTE.base, GLASS)
            && glass
                .iter()
                .any(|(gx, gy)| gx.abs_diff(*x) <= 2 && gy.abs_diff(*y) <= 2)
    });
    assert!(soft, "no mix of the glass and the base by the outline");
}

/// Over the terminal's background the outline stays hard.
/// Given: a glass at a hundred by thirty on Rose Pine with the terminal's
/// background, where the base is see-through.
/// When: it runs a quarter of the work phase and renders, and runs into
/// half the break and renders.
/// Then: no pixel but a role of the theme is a mix of the base with a
/// colour the hourglass draws: the glass's subtle, the work sand's gold,
/// the break sand's foam, the frame's pine or the finished round's iris.
/// The muted rounds to come lie on the line from the base to the glass,
/// and they are a role and no mix. A shade of the sand, toward the text or
/// toward its love or pine shadow, lies close to the line from the base to
/// its sand, and it is a mix of the sand and no mix with the base.
///
/// Why it matters: a mix with the base is an opaque colour over the
/// terminal's own background, and shows as a smudge over a transparent
/// terminal.
#[test]
fn over_the_terminal_background_no_pixel_mixes_with_the_base() {
    // Given:
    let palette = &theme::FLAT_THEMES[theme::position("rose-pine").unwrap()];
    let (mut scene, now) = hourglass_on(7, palette, Lengths::DEFAULT);
    let roles = [
        palette.base,
        palette.overlay,
        palette.muted,
        palette.subtle,
        palette.text,
        palette.love,
        palette.gold,
        palette.rose,
        palette.pine,
        palette.foam,
        palette.iris,
    ];
    let drawn = [
        palette.subtle,
        palette.gold,
        palette.foam,
        palette.pine,
        palette.iris,
    ];

    for until in [WORK / 4, WORK + BREAK / 2] {
        // When:
        run(&mut scene, &now, until, AREA);
        let buffer = render(&scene, AREA, AREA);

        // Then:
        let shade = |colour: Color| {
            [(palette.gold, palette.love), (palette.foam, palette.pine)]
                .into_iter()
                .any(|(sand, shadow)| {
                    pixels::between(colour, sand, shadow)
                        || pixels::between(colour, sand, palette.text)
                })
        };
        let drawn_on_purpose = |colour: Color| roles.contains(&colour) || shade(colour);
        for ((x, y), colour) in pixels::showing(&buffer, AREA, |colour| !drawn_on_purpose(colour)) {
            for other in drawn {
                assert!(
                    !pixels::between(colour, palette.base, other),
                    "{colour:?} at {:?} at {until:?} mixes the base and {other:?}",
                    (x, y)
                );
            }
        }
    }
}

/// A falling grain is a soft point.
/// Given: a glass at a hundred by thirty, a quarter through the work phase.
/// When: it runs a few seconds more, with a frame after each tick.
/// Then: some frame shows a pixel below the neck in a mix of the base and
/// the work sand.
///
/// Why it matters: a grain that falls as one hard pixel reads as a fault
/// in the glass, and a soft edge reads as a grain in the light.
#[test]
fn a_falling_grain_is_a_soft_point() {
    // Given:
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK / 4, AREA);
    let neck = usize::from(AREA.height / 2) * CELL_HEIGHT;
    let mut soft = false;

    // When:
    for _ in 0..100 {
        now.set(now.get() + TICK_RATE);
        scene.tick(AREA);
        let lit = lit_pixels(&render(&scene, AREA, AREA), AREA);

        // Then:
        soft |= lit
            .iter()
            .any(|((_, y), colour)| *y > neck && pixels::between(*colour, PALETTE.base, WORK_SAND));
        if soft {
            break;
        }
    }
    assert!(soft, "no grain fell with a soft edge");
}

/// `n` turns the glass over to the next phase with all its time left.
/// Given: a glass ten minutes into the first work round.
/// When: the timer goes to the next phase, the glass ticks, and then the
/// clock runs the five minutes of the break.
/// Then: the line reads "break 1/4 · 5:00 left", the marks show one round
/// done, and all the sand is in the top in the break colour. After the
/// break the line reads "work 2/4 · 25:00 left".
///
/// Why it matters: a skip that keeps the old sand, or that does not count
/// the round, shows a break with the wrong time or loses the long break.
#[test]
fn next_turns_the_glass_to_the_next_phase() {
    // Given:
    let (mut scene, now) = hourglass(7);
    let ten = Duration::from_secs(600);
    run(&mut scene, &now, ten, AREA);
    let (top, bottom) = sand(&render(&scene, AREA, AREA), AREA);
    let total = top + bottom;

    // When:
    assert!(scene.control(Control::Next));
    scene.tick(AREA);

    // Then:
    let shown = render(&scene, AREA, AREA);
    assert_eq!(status_of(&scene, AREA), "break 1/4 · 5:00 left");
    assert_eq!(rounds_done(&shown, AREA), 1);
    assert_eq!(sand_in(&shown, AREA, BREAK_SAND), (total, 0));

    // When:
    run(&mut scene, &now, ten + BREAK, AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "work 2/4 · 25:00 left");
}

/// `+` and `-` add or take a minute from the running phase alone.
/// Given: a glass ten minutes into the first work round, its sand settled.
/// When: the timer takes a minute more, then two minutes less, and then
/// the clock runs to the end of the round and through the break.
/// Then: the line reads 16:00 left after the minute more, and the top holds
/// more sand than before. It reads 14:00 left after the two minutes less.
/// The round ends fourteen minutes on, and the next round has its full 25
/// minutes.
///
/// Why it matters: a minute that changes the lengths in the file, or the
/// next round, breaks the cycle the user set.
#[test]
fn plus_and_minus_change_the_running_phase_by_a_minute() {
    // Given:
    let (mut scene, now) = hourglass(7);
    let ten = Duration::from_secs(600);
    run(&mut scene, &now, ten, AREA);
    for _ in 0..SETTLE {
        scene.tick(AREA);
    }
    let (top, _) = sand(&render(&scene, AREA, AREA), AREA);

    // When:
    assert!(scene.control(Control::Longer));
    scene.tick(AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "work 1/4 · 16:00 left");
    let (longer, _) = sand(&render(&scene, AREA, AREA), AREA);
    assert!(longer > top, "{longer} grains in the top, {top} before");

    // When:
    scene.control(Control::Shorter);
    scene.control(Control::Shorter);
    scene.tick(AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "work 1/4 · 14:00 left");

    // When:
    let end = ten + Duration::from_secs(14 * 60);
    run(&mut scene, &now, end - Duration::from_secs(1), AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "work 1/4 · 0:01 left");

    // When:
    run(&mut scene, &now, end + BREAK, AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "work 2/4 · 25:00 left");
}

/// `-` with less than a minute left goes to the next phase.
/// Given: a glass thirty seconds before the end of the first work round.
/// When: the timer takes a minute less, and the glass ticks.
/// Then: the line reads "break 1/4 · 5:00 left", and all the sand is in the
/// top in the break colour.
///
/// Why it matters: a phase with less than a minute left has no minute to
/// give, and a `-` that ends it must still turn the glass to the next phase
/// with all its time.
#[test]
fn minus_with_under_a_minute_left_goes_to_the_next_phase() {
    // Given:
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK - Duration::from_secs(30), AREA);
    let (top, bottom) = sand(&render(&scene, AREA, AREA), AREA);

    // When:
    scene.control(Control::Shorter);
    scene.tick(AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "break 1/4 · 5:00 left");
    assert_eq!(
        sand_in(&render(&scene, AREA, AREA), AREA, BREAK_SAND),
        (top + bottom, 0)
    );
}

/// `-` just after a phase ended, before the glass turned, still turns it.
/// Given: a glass one second before the end of the first work round, its
/// sand in the bottom, and then the clock ten seconds past the end with no
/// tick between.
/// When: the timer takes a minute less, and the glass ticks.
/// Then: the line reads "break 1/4 · 3:50 left", and most of the sand is in
/// the top in the break colour.
///
/// Why it matters: a key pressed between the end of a phase and the next
/// tick would run the new phase with the old phase's sand in the bottom, so
/// the glass shows no time left.
#[test]
fn minus_between_a_phase_end_and_the_next_tick_turns_the_glass() {
    // Given:
    let (mut scene, now) = hourglass(7);
    run(&mut scene, &now, WORK - Duration::from_secs(1), AREA);
    let (top, bottom) = sand(&render(&scene, AREA, AREA), AREA);
    let total = top + bottom;
    now.set(WORK + Duration::from_secs(10));

    // When:
    scene.control(Control::Shorter);
    scene.tick(AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "break 1/4 · 3:50 left");
    let (top, _) = sand_in(&render(&scene, AREA, AREA), AREA, BREAK_SAND);
    assert!(top > total * 9 / 10, "{top} of {total} in the top");
}

/// A small pane keeps the active break.
/// Given: thirty seconds have passed in a five-minute break.
/// When: future breaks become ten minutes and the pane grows.
/// Then: the current break has four and a half minutes left.
/// Why it matters: a resize must not extend the running break.
#[test]
fn small_pane_preserves_the_current_break() {
    // Given:
    let (mut scene, now) = hourglass(7);
    let small = Rect::new(0, 0, 6, 3);
    scene.tick(small);
    now.set(WORK + Duration::from_secs(30));
    scene.tick(small);

    // When:
    scene.set_lengths(Lengths {
        r#break: Duration::from_secs(600),
        ..Lengths::DEFAULT
    });
    scene.tick(AREA);

    // Then:
    assert_eq!(status_of(&scene, AREA), "break 1/4 · 4:30 left");
}
