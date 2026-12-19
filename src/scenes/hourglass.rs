use std::collections::BTreeSet;
use std::fmt;
use std::ops::{Range, RangeInclusive};
use std::time::Duration;

use rand::RngExt;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;

use crate::clock::Clock;
use crate::octant::{self, CELL_HEIGHT, CELL_WIDTH, Canvas};
use crate::scene::{Control, Rng, Scene};
use crate::sound::Cue;
use crate::theme::Palette;

/// How long each phase of the cycle runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lengths {
    pub work: Duration,
    pub r#break: Duration,
    pub long_break: Duration,
}

impl Lengths {
    /// The lengths of the Pomodoro Technique.
    pub const DEFAULT: Lengths = Lengths {
        work: Duration::from_secs(25 * 60),
        r#break: Duration::from_secs(5 * 60),
        long_break: Duration::from_secs(15 * 60),
    };
    /// The range a length in the file can take, in whole minutes. Three
    /// hours is far past any useful round, so more is likely a slip.
    const MINUTES: RangeInclusive<u64> = 1..=180;

    /// A length in whole minutes, or the reason it is refused.
    pub fn minutes(value: i64) -> Result<Duration, String> {
        u64::try_from(value)
            .ok()
            .filter(|minutes| Self::MINUTES.contains(minutes))
            .map(|minutes| Duration::from_secs(minutes * 60))
            .ok_or_else(Self::range_message)
    }

    pub fn range_message() -> String {
        format!(
            "must be a whole number of minutes from {} to {}",
            Self::MINUTES.start(),
            Self::MINUTES.end()
        )
    }
}

impl Default for Lengths {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl fmt::Display for Lengths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let minutes = |length: Duration| length.as_secs() / 60;
        write!(
            f,
            "{}/{}/{} min",
            minutes(self.work),
            minutes(self.r#break),
            minutes(self.long_break)
        )
    }
}

/// Work rounds before the long break.
const ROUNDS: u32 = 4;
/// The share of a bulb that the sand fills. Under half, so the pile in the
/// bottom stays clear of the neck.
const FILL: f32 = 0.45;
/// Rows of cells kept free above and below the frame.
const MARGIN: i32 = 1;
/// Cells from the glass's widest wall out to a post of the frame.
const POST: i32 = 2;
/// Cells from the right post out to the round marks.
const MARKS: i32 = 2;
/// The timer's keys, most needed first, because a narrow pane drops them
/// from the end. `r` builds the scene again on a new clock, so the cycle
/// starts again at the first work round.
const HINT: [(&str, &str); 5] = [
    ("space", " pause"),
    ("n", " next"),
    ("+/-", " 1 min"),
    ("e", " lengths"),
    ("r", " restart"),
];
const MINUTE: Duration = Duration::from_secs(60);
const HINT_GAP: &str = "   ";
const DOT: &str = " · ";
const WIDTH: i32 = CELL_WIDTH as i32;
const HEIGHT: i32 = CELL_HEIGHT as i32;

/// The glass in cells. Its walls and its inside are whole cells, so a wall
/// and the sand never share a cell. A cell holds two colours, and the
/// empty glass takes one wherever the sand does not fill the cell.
#[derive(Debug, Clone, Copy)]
struct Glass {
    /// The column of the neck, the middle of the glass.
    centre: i32,
    /// The row of the neck.
    neck: i32,
    bulb: i32,
    /// The half width of a bulb at its widest row. As many cells as the
    /// bulb has rows makes it round, because a cell holds two pixels across
    /// and four down.
    reach: i32,
}

impl Glass {
    /// The largest glass that fits the pane in its frame with its neck on
    /// the middle row, or `None` when not even one row a bulb fits. A cap
    /// and a plate lie past each end of the glass.
    fn fit(width: u16, height: u16) -> Option<Glass> {
        let (width, height) = (i32::from(width), i32::from(height));
        let (centre, neck) = (width / 2, height / 2);
        let bulb = (neck - 2 - MARGIN).min(height - neck - 3 - MARGIN);
        let reach = bulb
            .min(centre - POST - 1)
            .min(width - centre - POST - MARKS - 2);
        (bulb >= 1 && reach >= 1).then_some(Glass {
            centre,
            neck,
            bulb,
            reach,
        })
    }

    fn caps(&self) -> (i32, i32) {
        (
            (self.neck - self.bulb) * HEIGHT - 1,
            (self.neck + self.bulb + 1) * HEIGHT,
        )
    }

    /// The share of a bulb's widest row that the inside spans at a row of
    /// pixels between the caps: none in the neck, then out along the
    /// profile of a bulb.
    fn share_at(&self, y: i32) -> Option<f32> {
        let (top, bottom) = self.caps();
        if y <= top || y >= bottom {
            return None;
        }
        let gate = self.gate();
        let from_neck = if y < gate {
            gate - y
        } else {
            y - (gate + HEIGHT - 1)
        };
        Some(profile(
            from_neck.max(0) as f32 / (self.bulb * HEIGHT) as f32,
        ))
    }

    /// The pixels of the inside on each side of the middle at a row of pixels
    /// between the caps: one in the neck, then out along the profile of a
    /// bulb. Each row takes its own width, so the outline curves at the
    /// size of a pixel and not of a cell.
    fn half_width(&self, y: i32) -> Option<i32> {
        let widest = self.reach * WIDTH + 1;
        self.share_at(y)
            .map(|share| 1 + ((widest - 1) as f32 * share).round() as i32)
    }

    /// The half width of the inside at a row of pixels before it rounds to
    /// a whole pixel, from the middle of the neck's two pixels to the
    /// middle of the wall. The outline draws along it, so it curves where
    /// the wall's pixels step.
    fn reach_at(&self, y: i32) -> Option<f32> {
        let widest = (self.reach * WIDTH) as f32;
        self.share_at(y).map(|share| 1.5 + widest * share)
    }

    fn wall(&self, y: i32) -> Option<i32> {
        self.half_width(y).map(|half| self.centre * WIDTH - half)
    }

    /// The columns and rows of pixels that the inside can span.
    fn span(&self) -> (Range<i32>, Range<i32>) {
        let widest = self.reach * WIDTH + 1;
        let (top, bottom) = self.caps();
        (
            self.centre * WIDTH - widest + 1..self.centre * WIDTH + widest + 1,
            top + 1..bottom,
        )
    }

    /// The pixels of the left wall and the caps, as far as the middle. Where
    /// the wall moves more than a pixel from one row to the next, a run on
    /// the narrower row joins the two, outside its inside, so the outline
    /// has no break.
    fn walls(&self) -> Vec<(i32, i32)> {
        let (top, bottom) = self.caps();
        let mut pixels = Vec::new();
        for y in top + 1..bottom {
            let Some(x) = self.wall(y) else {
                continue;
            };
            pixels.push((x, y));
            if let Some(next) = self.wall(y + 1) {
                let (row, run) = if next > x {
                    (y + 1, x + 1..next)
                } else {
                    (y, next + 1..x)
                };
                pixels.extend(run.map(|x| (x, row)));
            }
        }
        for (cap, beside) in [(top, top + 1), (bottom, bottom - 1)] {
            let from = self.wall(beside).unwrap_or(self.centre * WIDTH - 1);
            pixels.extend((from..=self.centre * WIDTH).map(|x| (x, cap)));
        }
        pixels
    }

    /// The pixel at the same height on the other side of the middle.
    fn mirror(&self, x: i32) -> i32 {
        2 * self.centre * WIDTH + 1 - x
    }

    /// The first row of pixels in the neck. A grain above it is in the top.
    fn gate(&self) -> i32 {
        self.neck * HEIGHT
    }
}

/// The width of a bulb at a share of its height out from the neck, as a
/// share of its widest. It swells from the neck along a quarter sine to the
/// widest row a little past the middle, then rounds over along a quarter
/// ellipse to the cap, which stays wide enough to sit on the plate.
fn profile(along: f32) -> f32 {
    const WIDEST_AT: f32 = 0.55;
    const CAP: f32 = 0.62;
    if along <= WIDEST_AT {
        (std::f32::consts::FRAC_PI_2 * along / WIDEST_AT)
            .sin()
            .powf(0.7)
    } else {
        let over = (along - WIDEST_AT) / (1.0 - WIDEST_AT);
        CAP + (1.0 - CAP) * (1.0 - over * over).max(0.0).sqrt()
    }
}

/// The width of the outline's curve in pixels. The wall's own pixels stay
/// whole under it, and the curve softens the steps between them.
const OUTLINE: f32 = 1.5;

/// The shades of the sand from its lit top to its shadowed depths, and the
/// share of the light and of the shadow in the two ends. Past these shares
/// the shadow of the break sand reads as the glass.
const SAND_SHADES: usize = 12;
const SAND_LIGHT: f32 = 0.4;
const SAND_SHADOW: f32 = 0.3;
/// The grains under the top of the sand at which its shade reaches the
/// shadow, and the share of the shade that the distance from the middle
/// adds, so the sand reads as a rounded pile.
const SAND_DEPTH: f32 = 14.0;
const SAND_ROUND: f32 = 0.35;
/// The share of the sand's colour that a falling grain spills into each
/// empty pixel beside it, so it falls as a soft point.
const SPILL: f32 = 0.25;

/// The shades of one colour of sand, from the lit top to the shadow. The
/// light end mixes in the theme's text, or its overlay on a light theme
/// where text is dark, and the shadow end mixes in `shadow`. The base is
/// never a stop, so a see-through base keeps the sand opaque.
fn sand_shades(palette: &Palette, sand: Color, shadow: Color) -> Vec<Color> {
    let light = if palette.is_light() {
        palette.overlay
    } else {
        palette.text
    };
    let stops = [
        octant::mix(sand, light, SAND_LIGHT),
        sand,
        octant::mix(sand, shadow, SAND_SHADOW),
    ];
    (0..SAND_SHADES)
        .map(|step| octant::ramp(&stops, step as f32 / (SAND_SHADES - 1) as f32))
        .collect()
}

fn shades_of(palette: &Palette, colours: Colours) -> [Vec<Color>; 2] {
    [
        sand_shades(palette, colours.work, colours.work_shadow),
        sand_shades(palette, colours.rest, colours.rest_shadow),
    ]
}

#[derive(Debug, Clone, Copy)]
struct Colours {
    frame: Color,
    glass: Color,
    work: Color,
    rest: Color,
    /// The colours the depths of each sand shade toward.
    work_shadow: Color,
    rest_shadow: Color,
    done: Color,
    to_do: Color,
    key: Color,
    words: Color,
}

impl Colours {
    fn of(palette: &Palette) -> Self {
        Self {
            frame: palette.pine,
            glass: palette.subtle,
            work: palette.gold,
            rest: palette.foam,
            work_shadow: palette.love,
            rest_shadow: palette.pine,
            done: palette.iris,
            to_do: palette.muted,
            key: palette.foam,
            words: palette.subtle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Work,
    Break,
}

/// One phase of the cycle, placed in time.
#[derive(Debug, Clone, Copy)]
struct Phase {
    kind: Kind,
    /// The place of the phase in the cycle, from 0 for the first work round.
    place: u32,
    start: Duration,
    length: Duration,
    /// The work rounds finished in the cycle.
    done: u32,
}

impl Phase {
    /// The phase at `place` in the cycle, from `start`. A cycle is a work
    /// round and a break `ROUNDS` times, the long break after the last, and
    /// then it starts again.
    fn nth(place: u32, start: Duration, lengths: Lengths) -> Phase {
        let place = place % (2 * ROUNDS);
        let round = place / 2 + 1;
        let (kind, length, done) = if place.is_multiple_of(2) {
            (Kind::Work, lengths.work, round - 1)
        } else if round == ROUNDS {
            (Kind::Break, lengths.long_break, round)
        } else {
            (Kind::Break, lengths.r#break, round)
        };
        Phase {
            kind,
            place,
            start,
            length,
            done,
        }
    }

    fn end(&self) -> Duration {
        self.start + self.length
    }

    /// The phase after this one, from `start`, at its length in `lengths`.
    fn next(&self, start: Duration, lengths: Lengths) -> Phase {
        Self::nth(self.place + 1, start, lengths)
    }

    /// The share of the phase still to run at `elapsed`.
    fn left(&self, elapsed: Duration) -> f64 {
        let run = elapsed.saturating_sub(self.start).as_secs_f64() / self.length.as_secs_f64();
        1.0 - run.min(1.0)
    }
}

#[derive(Debug)]
pub struct Hourglass {
    cues: Vec<Cue>,
    palette: &'static Palette,
    colours: Colours,
    rng: Rng,
    clock: Clock,
    /// The clock's reading when the timer paused, while it is paused.
    paused_at: Option<Duration>,
    /// The time the timer spent paused before the pause that runs now.
    stopped: Duration,
    lengths: Lengths,
    width: u16,
    height: u16,
    glass: Option<Glass>,
    /// The phase the sand shows. The glass turns when the clock moves on
    /// to the next. `+` and `-` change its length, so the cycle follows
    /// from it and not from the clock alone.
    phase: Phase,
    /// Whether each pixel of the pane holds a grain, row by row.
    sand: Vec<bool>,
    /// Whether each pixel of the pane is inside the glass, row by row: inside
    /// the outline, in a cell that holds no pixel of a wall.
    inside: Vec<bool>,
    total: usize,
    /// The grains above the neck.
    top: usize,
    /// The grains that may move on the next tick, by row and column. A
    /// grain at rest stays at rest until a pixel below it empties, so the
    /// rest of the pile needs no look.
    moving: BTreeSet<(i32, i32)>,
    /// Each pixel the outline draws and its colour, laid out with the glass
    /// so that a frame does not draw the curve again.
    outline: Vec<(usize, usize, Color)>,
    /// The shades of the work sand and of the break sand.
    shades: [Vec<Color>; 2],
}

impl Hourglass {
    pub fn new(rng: Rng, palette: &'static Palette, clock: Clock, lengths: Lengths) -> Self {
        let colours = Colours::of(palette);
        Self {
            cues: Vec::new(),
            palette,
            colours,
            rng,
            clock,
            paused_at: None,
            stopped: Duration::ZERO,
            lengths,
            width: 0,
            height: 0,
            glass: None,
            phase: Phase::nth(0, Duration::ZERO, lengths),
            sand: Vec::new(),
            inside: Vec::new(),
            total: 0,
            top: 0,
            moving: BTreeSet::new(),
            outline: Vec::new(),
            shades: shades_of(palette, colours),
        }
    }

    /// The time the timer has run: the clock's time less the time spent
    /// paused.
    fn elapsed(&self) -> Duration {
        self.paused_at
            .unwrap_or_else(|| self.clock.elapsed())
            .saturating_sub(self.stopped)
    }

    /// The phase that runs now: the one the sand shows, or one after it
    /// when the timer has run past its end since the last tick.
    fn running(&self) -> Phase {
        let elapsed = self.elapsed();
        let mut phase = self.phase;
        while elapsed >= phase.end() {
            phase = phase.next(phase.end(), self.lengths);
        }
        phase
    }

    /// The grains the top holds at this time: all of them at the start of
    /// the phase and none at its end.
    fn due(&self) -> usize {
        (self.total as f64 * self.phase.left(self.elapsed())).ceil() as usize
    }

    fn holds(&self, x: i32, y: i32) -> bool {
        self.place(x, y).is_some_and(|index| self.inside[index])
    }

    /// The pixels of the inside between two rows of cells, from `first` on
    /// toward `last`, and in each row from the middle out, the order in
    /// which sand poured in settles.
    fn room(&self, glass: Glass, first: i32, last: i32) -> Vec<(i32, i32)> {
        let rows: Vec<i32> = if first <= last {
            (first * HEIGHT..(last + 1) * HEIGHT).collect()
        } else {
            (last * HEIGHT..(first + 1) * HEIGHT).rev().collect()
        };
        let middle = 2 * glass.centre * WIDTH + 1;
        rows.into_iter()
            .flat_map(|y| {
                let mut row: Vec<(i32, i32)> = glass
                    .span()
                    .0
                    .filter(|&x| self.holds(x, y))
                    .map(|x| (x, y))
                    .collect();
                row.sort_by_key(|&(x, _)| (2 * x - middle).abs());
                row
            })
            .collect()
    }

    fn fill_inside(&mut self, glass: Glass) {
        let cells: BTreeSet<(i32, i32)> = glass
            .walls()
            .into_iter()
            .flat_map(|(x, y)| [(x, y), (glass.mirror(x), y)])
            .map(|(x, y)| (x.div_euclid(WIDTH), y.div_euclid(HEIGHT)))
            .collect();
        self.inside = vec![false; self.sand.len()];
        let (columns, rows) = glass.span();
        for y in rows {
            let Some(half) = glass.half_width(y) else {
                continue;
            };
            for x in columns.clone() {
                let from_middle = (2 * x - (2 * glass.centre * WIDTH + 1)).abs();
                let free = !cells.contains(&(x.div_euclid(WIDTH), y.div_euclid(HEIGHT)));
                if from_middle < 2 * half
                    && free
                    && let Some(index) = self.place(x, y)
                {
                    self.inside[index] = true;
                }
            }
        }
    }

    /// The pixels of the outline: the wall's pixels in the glass, and a
    /// curve along the profile that softens their steps in the cells beside
    /// them. No pixel lies in a cell of the inside, so the sand never shares
    /// a cell with the outline.
    fn draw_outline(&self, glass: Glass) -> Vec<(usize, usize, Color)> {
        let colour = self.colours.glass;
        let mut canvas = Canvas::new(self.width, self.height, self.palette);
        let (top, bottom) = glass.caps();
        let middle = (glass.centre * WIDTH) as f32 + 0.5;
        let wall: Vec<(f32, f32)> = (top + 1..bottom)
            .filter_map(|y| Some((middle - glass.reach_at(y)?, y as f32)))
            .collect();
        let (Some(&(first, _)), Some(&(last, _))) = (wall.first(), wall.last()) else {
            return Vec::new();
        };
        let mut curve = vec![(middle, top as f32), (first, top as f32)];
        curve.extend(wall);
        curve.extend([(last, bottom as f32), (middle, bottom as f32)]);
        for side in [1.0, -1.0] {
            for pair in curve.windows(2) {
                let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
                canvas.line(
                    (middle + side * (x0 - middle), y0),
                    (middle + side * (x1 - middle), y1),
                    OUTLINE,
                    colour,
                );
            }
        }
        let walls: BTreeSet<(usize, usize)> = glass
            .walls()
            .into_iter()
            .flat_map(|(x, y)| [(x, y), (glass.mirror(x), y)])
            .filter_map(|(x, y)| Some((usize::try_from(x).ok()?, usize::try_from(y).ok()?)))
            .collect();
        let base = self.palette.base;
        let (across, down) = (canvas.width(), canvas.height());
        let mut pixels = Vec::new();
        for top in (0..down).step_by(CELL_HEIGHT) {
            for left in (0..across).step_by(CELL_WIDTH) {
                let cell: Vec<(usize, usize)> = (top..top + CELL_HEIGHT)
                    .flat_map(|y| (left..left + CELL_WIDTH).map(move |x| (x, y)))
                    .collect();
                let inside = cell
                    .iter()
                    .any(|&(x, y)| self.inside.get(y * across + x).copied().unwrap_or(false));
                if inside {
                    continue;
                }
                // A cell shows two colours. A cell that holds the wall draws
                // its pixels in the glass on the base, and only a cell beside
                // it shows the soft edge of the curve, so no cell turns its
                // base into a mix.
                if cell.iter().any(|pixel| walls.contains(pixel)) {
                    pixels.extend(
                        cell.into_iter()
                            .filter(|pixel| walls.contains(pixel))
                            .map(|(x, y)| (x, y, colour)),
                    );
                } else {
                    pixels.extend(
                        cell.into_iter()
                            .filter_map(|(x, y)| Some((x, y, canvas.get(x, y)?)))
                            .filter(|&(_, _, drawn)| drawn != base),
                    );
                }
            }
        }
        pixels
    }

    /// Whether the grain at (x, y) is in the air: the pixel below it is
    /// inside and empty, and it is not held above the gate.
    fn falling(&self, glass: Glass, x: i32, y: i32) -> bool {
        let gate = glass.gate();
        !(y < gate && y + 1 >= gate) && self.holds(x, y + 1) && !self.grain(x, y + 1)
    }

    /// Draws the sand. A grain takes the shade of its depth under the top
    /// of the sand in its column and of its distance from the middle, so
    /// the top of a pile is lit and its depths and sides are in shadow. A
    /// grain in the air spills a little of its colour into the empty
    /// pixels beside it.
    fn draw_sand(&self, glass: Glass, canvas: &mut Canvas) {
        let (shades, sand) = match self.phase.kind {
            Kind::Work => (&self.shades[0], self.colours.work),
            Kind::Break => (&self.shades[1], self.colours.rest),
        };
        let (columns, rows) = glass.span();
        let middle = (glass.centre * WIDTH) as f32 + 0.5;
        let last = (shades.len() - 1) as f32;
        let mut falling = Vec::new();
        for x in columns {
            let mut depth = 0.0;
            for y in rows.clone() {
                if !self.grain(x, y) {
                    depth = 0.0;
                    continue;
                }
                let side = glass
                    .reach_at(y)
                    .map_or(0.0, |reach| ((x as f32 - middle).abs() / reach).powi(2));
                if self.falling(glass, x, y) {
                    falling.push((x, y));
                }
                let shade = (depth / SAND_DEPTH).min(1.0) * (1.0 - SAND_ROUND) + side * SAND_ROUND;
                let colour = shades[(shade.min(1.0) * last).round() as usize];
                plot(canvas, x, y, colour);
                depth += 1.0;
            }
        }
        for (x, y) in falling {
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if self.holds(nx, ny)
                    && !self.grain(nx, ny)
                    && let (Ok(nx), Ok(ny)) = (usize::try_from(nx), usize::try_from(ny))
                {
                    canvas.blend(nx, ny, sand, SPILL);
                }
            }
        }
    }

    fn grain(&self, x: i32, y: i32) -> bool {
        self.place(x, y).is_some_and(|index| self.sand[index])
    }

    fn set(&mut self, x: i32, y: i32, grain: bool) {
        if let Some(index) = self.place(x, y) {
            self.sand[index] = grain;
        }
    }

    fn place(&self, x: i32, y: i32) -> Option<usize> {
        let across = i32::from(self.width) * WIDTH;
        let down = i32::from(self.height) * HEIGHT;
        ((0..across).contains(&x) && (0..down).contains(&y))
            .then(|| usize::try_from(y * across + x).ok())
            .flatten()
    }

    fn lay_out(&mut self) {
        let pixels = usize::from(self.width) * CELL_WIDTH * usize::from(self.height) * CELL_HEIGHT;
        self.sand = vec![false; pixels];
        self.moving.clear();
        self.phase = self.running();
        self.glass = Glass::fit(self.width, self.height);
        let Some(glass) = self.glass else {
            self.inside = Vec::new();
            self.outline = Vec::new();
            self.total = 0;
            self.top = 0;
            return;
        };
        self.fill_inside(glass);
        self.outline = self.draw_outline(glass);
        self.pour(glass);
    }

    /// Pours the sand in again, with the share in the top that the time
    /// left gives.
    fn pour(&mut self, glass: Glass) {
        self.sand.fill(false);
        self.moving.clear();
        let top = self.room(glass, glass.neck - 1, glass.neck - glass.bulb);
        self.total = (top.len() as f32 * FILL) as usize;
        let due = self.due();
        let bottom = self.room(glass, glass.neck + glass.bulb, glass.neck + 1);
        for (x, y) in top
            .into_iter()
            .take(due)
            .chain(bottom.into_iter().take(self.total - due))
        {
            self.set(x, y, true);
            self.moving.insert((y, x));
        }
        self.top = due;
    }

    /// Turns the glass over: each grain moves to the same place on the
    /// other side of the neck, and then falls toward the neck.
    fn turn(&mut self, glass: Glass) {
        let across = usize::from(self.width) * CELL_WIDTH;
        let grains: Vec<(i32, i32)> = self
            .sand
            .iter()
            .enumerate()
            .filter(|(_, grain)| **grain)
            .filter_map(|(index, _)| {
                Some((
                    i32::try_from(index % across).ok()?,
                    i32::try_from(index / across).ok()?,
                ))
            })
            .collect();
        self.sand.fill(false);
        self.moving.clear();
        let gate = glass.gate();
        self.top = 0;
        for (x, y) in grains {
            let y = 2 * gate + HEIGHT - 1 - y;
            self.set(x, y, true);
            self.moving.insert((y, x));
            if y < gate {
                self.top += 1;
            }
        }
    }

    /// Lets grains into the neck until the top holds what is due, at most
    /// one for each pixel across the neck in a tick. The grain that goes is
    /// the lowest in the top, nearest the middle.
    fn release(&mut self, glass: Glass) {
        let gate = glass.gate();
        let due = self.due();
        for entry in [glass.centre * WIDTH, glass.centre * WIDTH + 1] {
            if self.top <= due {
                break;
            }
            if self.grain(entry, gate) {
                continue;
            }
            let Some((x, y)) = self.lowest(glass) else {
                break;
            };
            self.set(x, y, false);
            self.wake_above(x, y);
            self.set(entry, gate, true);
            self.moving.insert((gate, entry));
            self.top -= 1;
        }
    }

    /// Marks the grains over a pixel that just emptied as free to move.
    fn wake_above(&mut self, x: i32, y: i32) {
        for over in x - 1..=x + 1 {
            if self.grain(over, y - 1) {
                self.moving.insert((y - 1, over));
            }
        }
    }

    fn lowest(&self, glass: Glass) -> Option<(i32, i32)> {
        let middle = 2 * glass.centre * WIDTH + 1;
        (0..glass.gate()).rev().find_map(|y| {
            glass
                .span()
                .0
                .filter(|&x| self.grain(x, y))
                .min_by_key(|&x| (2 * x - middle).abs())
                .map(|x| (x, y))
        })
    }

    /// Moves each grain one pixel down, or down to one side when the pixel
    /// below is full, so the sand settles at its natural slope. A grain in
    /// the top cannot pass the gate by itself.
    fn fall(&mut self, glass: Glass) {
        let gate = glass.gate();
        for (y, x) in std::mem::take(&mut self.moving).into_iter().rev() {
            let below = y + 1;
            if !self.grain(x, y) || (y < gate && below >= gate) {
                continue;
            }
            let open = |s: &Self, to: i32| s.holds(to, below) && !s.grain(to, below);
            let to = if open(self, x) {
                Some(x)
            } else {
                match (open(self, x - 1), open(self, x + 1)) {
                    (true, true) if self.rng.random_bool(0.5) => Some(x - 1),
                    (true, true) | (false, true) => Some(x + 1),
                    (true, false) => Some(x - 1),
                    (false, false) => None,
                }
            };
            if let Some(to) = to {
                self.set(x, y, false);
                self.set(to, below, true);
                self.moving.insert((below, to));
                self.wake_above(x, y);
            }
        }
    }

    /// Makes `phase` the running phase, and pours the sand for its time
    /// left.
    fn start(&mut self, phase: Phase) {
        self.phase = phase;
        if let Some(glass) = self.glass {
            self.pour(glass);
        }
    }

    /// The first of `lines` that fits the pane with a cell to spare on
    /// each side, centred on the glass on `row`, or nothing when none fits.
    fn centred(
        &self,
        glass: Glass,
        row: i32,
        lines: Vec<Vec<(String, Color)>>,
    ) -> Vec<((i32, i32), char, Color)> {
        let length = |line: &[(String, Color)]| -> i32 {
            line.iter()
                .map(|(text, _)| i32::try_from(text.chars().count()).unwrap_or(i32::MAX))
                .fold(0, i32::saturating_add)
        };
        let Some(line) = lines
            .into_iter()
            .find(|line| length(line).saturating_add(2) <= i32::from(self.width))
        else {
            return Vec::new();
        };
        let mut column = glass.centre - length(&line) / 2;
        let mut glyphs = Vec::new();
        for (text, colour) in line {
            for glyph in text.chars() {
                glyphs.push(((column, row), glyph, colour));
                column += 1;
            }
        }
        glyphs
    }

    fn hint(&self, glass: Glass, row: i32) -> Vec<((i32, i32), char, Color)> {
        let lines = (1..=HINT.len())
            .rev()
            .map(|count| {
                let mut line = Vec::new();
                for (index, (key, words)) in HINT[..count].iter().enumerate() {
                    if index > 0 {
                        line.push((HINT_GAP.to_string(), self.colours.words));
                    }
                    line.push(((*key).to_string(), self.colours.key));
                    line.push(((*words).to_string(), self.colours.words));
                }
                line
            })
            .collect();
        self.centred(glass, row, lines)
    }

    fn status(&self, glass: Glass, row: i32) -> Vec<((i32, i32), char, Color)> {
        let lines = self
            .statuses()
            .into_iter()
            .map(|text| vec![(text, self.colours.words)])
            .collect();
        self.centred(glass, row, lines)
    }

    /// The status in full, such as "work 2/4 · 18:32 left", then the time
    /// alone, such as "18:32", each with " · paused" while the timer is
    /// paused.
    fn statuses(&self) -> [String; 2] {
        let (name, time) = self.phase_and_time();
        let paused = if self.paused_at.is_some() {
            format!("{DOT}paused")
        } else {
            String::new()
        };
        [
            format!("{name}{DOT}{time} left{paused}"),
            format!("{time}{paused}"),
        ]
    }

    /// The phase with its round, such as "work 2/4", and the time left in
    /// it rounded up to the second, such as "18:32".
    fn phase_and_time(&self) -> (String, String) {
        let phase = self.running();
        let left = phase.end().saturating_sub(self.elapsed());
        let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
        let name = match phase.kind {
            Kind::Work => format!("work {}/{ROUNDS}", phase.done + 1),
            Kind::Break if phase.done == ROUNDS => "long break".to_string(),
            Kind::Break => format!("break {}/{ROUNDS}", phase.done),
        };
        (name, format!("{}:{:02}", seconds / 60, seconds % 60))
    }
}

/// Paints the pixel at (x, y), and drops one left of or above the pane.
fn plot(canvas: &mut Canvas, x: i32, y: i32, colour: Color) {
    if let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) {
        canvas.set(x, y, colour);
    }
}

/// Paints `rows` of the pixels of a cell. A plate is half a cell thick, on
/// the side of its cell that faces the glass. A finished round fills its
/// cell, and a round to come the middle two rows of its cell.
fn fill(canvas: &mut Canvas, (column, row): (i32, i32), rows: Range<i32>, colour: Color) {
    for y in rows {
        for x in 0..WIDTH {
            plot(canvas, column * WIDTH + x, row * HEIGHT + y, colour);
        }
    }
}

impl Scene for Hourglass {
    fn tick(&mut self, area: Rect) {
        if !area.is_empty() {
            self.cues.push(Cue::Hourglass);
        }
        if (area.width, area.height) != (self.width, self.height) {
            self.width = area.width;
            self.height = area.height;
            self.lay_out();
        }
        let Some(glass) = self.glass else {
            return;
        };
        // A paused glass holds each grain where it is, the falling ones too,
        // so the resume goes on from the same picture.
        if self.paused_at.is_some() {
            return;
        }
        let phase = self.running();
        if phase.start != self.phase.start {
            self.phase = phase;
            self.turn(glass);
        }
        self.release(glass);
        self.fall(glass);
    }

    fn drain_cues(&mut self, out: &mut Vec<Cue>) {
        out.append(&mut self.cues);
    }

    fn set_lengths(&mut self, lengths: Lengths) {
        // A hidden pane can cross a phase boundary between ticks.
        let active = self.running();
        if active.start != self.phase.start {
            self.start(active);
        }
        self.lengths = lengths;
    }

    fn control(&mut self, control: Control) -> bool {
        let elapsed = self.elapsed();
        let phase = self.running();
        match control {
            Control::Pause => match self.paused_at.take() {
                Some(at) => self.stopped += self.clock.elapsed().saturating_sub(at),
                None => self.paused_at = Some(self.clock.elapsed()),
            },
            Control::Longer => self.start(Phase {
                length: phase.length + MINUTE,
                ..phase
            }),
            // With a minute or less left, a minute less ends the phase.
            Control::Shorter if phase.end() <= elapsed + MINUTE => {
                self.start(phase.next(elapsed, self.lengths));
            }
            Control::Shorter => self.start(Phase {
                length: phase.length - MINUTE,
                ..phase
            }),
            Control::Next => self.start(phase.next(elapsed, self.lengths)),
        }
        true
    }

    fn repaint(&mut self, palette: &'static Palette) -> bool {
        self.palette = palette;
        self.colours = Colours::of(palette);
        self.shades = shades_of(palette, self.colours);
        if let Some(glass) = self.glass {
            self.outline = self.draw_outline(glass);
        }
        true
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let Some(glass) = self.glass else {
            return;
        };
        let mut canvas = Canvas::new(area.width, area.height, self.palette);
        for &(x, y, colour) in &self.outline {
            canvas.set(x, y, colour);
        }
        self.draw_sand(glass, &mut canvas);
        let (left, right) = (
            glass.centre - glass.reach - POST - 1,
            glass.centre + glass.reach + POST + 1,
        );
        let (top, bottom) = (glass.neck - glass.bulb - 1, glass.neck + glass.bulb + 1);
        let frame = self.colours.frame;
        for column in left..=right {
            fill(&mut canvas, (column, top - 1), HEIGHT / 2..HEIGHT, frame);
            fill(&mut canvas, (column, bottom + 1), 0..HEIGHT / 2, frame);
        }
        for round in 0..ROUNDS {
            let row = glass.neck - 3 + 2 * i32::try_from(round).unwrap_or(0);
            let (rows, colour) = if round < self.phase.done {
                (0..HEIGHT, self.colours.done)
            } else {
                (HEIGHT / 4..HEIGHT * 3 / 4, self.colours.to_do)
            };
            fill(&mut canvas, (right + MARKS, row), rows, colour);
        }
        canvas.render(area, buf);

        let mut glyphs: Vec<((i32, i32), char, Color)> = Vec::new();
        for row in top..=bottom {
            glyphs.push(((left, row), '┃', self.colours.frame));
            glyphs.push(((right, row), '┃', self.colours.frame));
        }
        glyphs.extend(self.status(glass, top - 2));
        glyphs.extend(self.hint(glass, bottom + 2));

        for ((column, row), glyph, colour) in glyphs {
            let (Ok(column), Ok(row)) = (u16::try_from(column), u16::try_from(row)) else {
                continue;
            };
            if column >= area.width || row >= area.height {
                continue;
            }
            buf[Position::new(area.x + column, area.y + row)]
                .set_char(glyph)
                .set_fg(colour);
        }
    }
}
