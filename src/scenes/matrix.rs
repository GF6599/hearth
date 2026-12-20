use rand::RngExt;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use crate::octant;
use crate::scene::{Rng, Scene};
use crate::sound::Cue;
use crate::splitmix;
use crate::theme::Palette;

/// Half-width katakana, then digits and capitals. Full-width katakana are
/// two cells wide and tear every column to their right, so they stay out.
pub fn glyphs() -> impl Iterator<Item = char> {
    (0xFF66..=0xFF9D)
        .filter_map(char::from_u32)
        .chain('0'..='9')
        .chain('A'..='Z')
}

/// One depth of rain. A terminal draws each glyph at one size, so pace and
/// strength alone set a sheet near or far.
#[derive(Debug)]
struct Sheet {
    /// The share of columns that carry a drop of this sheet.
    share: f64,
    /// The slowest and the fastest drop, in rows a tick.
    pace: (f64, f64),
    /// How bright a head is, where 1 is the text colour.
    strength: f32,
    /// Glyphs a cell changes to in a tick, at most.
    churn: f64,
    near: bool,
}

/// From far to near. The far sheet fills every column, so no pane is too
/// narrow for rain.
const SHEETS: [Sheet; 3] = [
    Sheet {
        share: 1.0,
        pace: (0.18, 0.36),
        strength: 0.40,
        churn: 0.04,
        near: false,
    },
    Sheet {
        share: 0.60,
        pace: (0.48, 0.78),
        strength: 0.74,
        churn: 0.07,
        near: false,
    },
    Sheet {
        share: 0.26,
        pace: (1.0, 1.7),
        strength: 1.0,
        churn: 0.12,
        near: true,
    },
];

/// The shortest and the longest tail, as shares of the pane's rows.
const TAIL: (f64, f64) = (0.5, 1.0);

/// Fewest rows a tail can be, so a short pane still shows a streak.
const SHORTEST_TAIL: f64 = 2.0;

/// The longest wait between two drops of a column, as a share of the rows.
const GAP: f64 = 0.6;

/// How bright the row behind a head is against the head. Under 1, so only
/// a head takes the text colour.
const TAIL_STRENGTH: f32 = 0.94;

/// How fast a tail fades. Over 1, so it thins out at its end.
const FADE: f32 = 1.3;

const DIMMEST: f32 = 0.03;

/// One near drop in this many is violet.
const RARE: u64 = 7;

/// The cells that the light of a near head reaches beside, above and under
/// it. It reaches further up, along the tail.
const LIGHT_ACROSS: i32 = 5;
const LIGHT_UP: i32 = 9;
const LIGHT_DOWN: i32 = 3;

/// How far one head tints the background, and how far many together can.
const LIGHT: f32 = 0.34;
const MOST_LIGHT: f32 = 0.45;

const FAINTEST: f32 = 0.01;

/// A number that depends only on its inputs, so a drop needs no state and
/// any moment between two ticks can be drawn.
fn scatter(seed: u64, part: u64) -> u64 {
    splitmix::mix(splitmix::mix(seed).wrapping_add(part))
}

/// A `scatter` from 0 up to but not including 1.
fn share(seed: u64, part: u64) -> f64 {
    (scatter(seed, part) >> 11) as f64 / (1_u64 << 53) as f64
}

fn between((low, high): (f64, f64), share: f64) -> f64 {
    low + (high - low) * share
}

#[derive(Debug)]
struct Streak {
    /// The row of the head, with its part of a row.
    head: f64,
    tail: f64,
    violet: bool,
}

impl Streak {
    /// The drop that `sheet` has in a column at `time`, in ticks.
    fn at(sheet: &Sheet, seed: u64, time: f64, rows: u16) -> Option<Self> {
        if share(seed, 0) >= sheet.share {
            return None;
        }
        let rows = f64::from(rows);
        let pace = between(sheet.pace, share(seed, 1));
        let tail = (rows * between(TAIL, share(seed, 2))).max(SHORTEST_TAIL);
        let cycle = rows + tail + rows * GAP * share(seed, 3);
        let fallen = time * pace + cycle * share(seed, 4);
        let count = (fallen / cycle) as u64;
        Some(Self {
            head: fallen % cycle,
            tail,
            violet: sheet.near && scatter(seed, 5 + count).is_multiple_of(RARE),
        })
    }

    /// How bright the drop makes a row, from 0 to 1 at the head.
    fn brightness(&self, row: u16) -> f32 {
        let behind = self.head.floor() - f64::from(row);
        if behind < 0.0 {
            0.0
        } else if behind == 0.0 {
            1.0
        } else {
            let left = 1.0 - (self.head - f64::from(row)) / self.tail;
            TAIL_STRENGTH * (left.max(0.0) as f32).powf(FADE)
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Lit {
    strength: f32,
    sheet: usize,
    violet: bool,
}

#[derive(Debug)]
pub struct Matrix {
    cues: Vec<Cue>,
    seed: u64,
    palette: &'static Palette,
    table: Vec<char>,
    ticks: u64,
    progress: f64,
}

impl Matrix {
    pub fn new(mut rng: Rng, palette: &'static Palette) -> Self {
        Self {
            cues: Vec::new(),
            seed: rng.random(),
            palette,
            table: glyphs().collect(),
            ticks: 0,
            progress: 0.0,
        }
    }

    /// The glyph of a cell in one sheet. It stays with the cell while the
    /// rain falls past, and each cell changes at its own pace.
    fn glyph(&self, x: u16, y: u16, sheet: usize, time: f64) -> char {
        let cell = scatter(
            self.seed,
            u64::from(x) << 32 | u64::from(y) << 8 | sheet as u64,
        );
        let turn = time * SHEETS[sheet].churn * share(cell, 0) + share(cell, 1);
        let pick = scatter(cell, 2 + turn as u64) % self.table.len() as u64;
        self.table[pick as usize]
    }

    fn colour(&self, lit: Lit) -> Color {
        let Palette {
            base,
            pine,
            foam,
            text,
            iris,
            ..
        } = *self.palette;
        if lit.strength >= 1.0 {
            text
        } else if lit.violet {
            octant::mix(base, iris, lit.strength)
        } else {
            octant::ramp(&[base, pine, foam, text], lit.strength)
        }
    }
}

/// Adds the light of a near head in column `x` to each cell it reaches. A
/// cell is twice as tall as it is wide, so a row under the head counts
/// double. A row above it counts less, so the light trails along the tail.
fn shine(light: &mut [f32], area: Rect, x: u16, head: f64) {
    let (width, height) = (i32::from(area.width), i32::from(area.height));
    let row = head as i32;
    for y in (row - LIGHT_UP).max(0)..(row + LIGHT_DOWN + 1).min(height) {
        let below = (f64::from(y) - head + 0.5) as f32;
        let down = if below < 0.0 {
            below * 0.75
        } else {
            below * 2.0
        };
        for column in
            (i32::from(x) - LIGHT_ACROSS).max(0)..(i32::from(x) + LIGHT_ACROSS + 1).min(width)
        {
            let across = (column - i32::from(x)) as f32;
            light[(y * width + column) as usize] += (-(across * across + down * down) / 7.0).exp();
        }
    }
}

impl Scene for Matrix {
    fn tick(&mut self, area: Rect) {
        if !area.is_empty() {
            self.cues.push(Cue::Matrix);
        }
        self.ticks += 1;
        self.progress = 0.0;
    }

    fn set_progress(&mut self, progress: f64) -> bool {
        std::mem::replace(&mut self.progress, progress) != progress
    }

    fn drain_cues(&mut self, out: &mut Vec<Cue>) {
        out.append(&mut self.cues);
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let time = self.ticks as f64 + self.progress;
        let width = usize::from(area.width);
        let cells = width * usize::from(area.height);
        let mut rain = vec![Lit::default(); cells];
        let mut light = vec![0.0; cells];
        for (index, sheet) in SHEETS.iter().enumerate() {
            for x in 0..area.width {
                let seed = scatter(self.seed, u64::from(x) << 8 | index as u64);
                let Some(streak) = Streak::at(sheet, seed, time, area.height) else {
                    continue;
                };
                for y in 0..area.height {
                    let strength = streak.brightness(y) * sheet.strength;
                    let lit = &mut rain[usize::from(y) * width + usize::from(x)];
                    if strength > lit.strength {
                        *lit = Lit {
                            strength,
                            sheet: index,
                            violet: streak.violet,
                        };
                    }
                }
                if sheet.near {
                    shine(&mut light, area, x, streak.head);
                }
            }
        }
        for y in 0..area.height {
            for x in 0..area.width {
                let index = usize::from(y) * width + usize::from(x);
                let cell = &mut buf[(area.x + x, area.y + y)];
                let tint = (light[index] * LIGHT).min(MOST_LIGHT);
                if tint > FAINTEST && !self.palette.see_through {
                    cell.set_bg(octant::mix(self.palette.base, self.palette.pine, tint));
                }
                let lit = rain[index];
                if lit.strength > DIMMEST {
                    cell.set_char(self.glyph(x, y, lit.sheet, time))
                        .set_fg(self.colour(lit));
                }
            }
        }
    }
}
