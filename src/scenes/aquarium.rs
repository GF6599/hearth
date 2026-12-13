use rand::RngExt;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use crate::scene::{Rng, Scene};
use crate::sound::Cue;
use crate::theme::Palette;

pub const BUBBLE: char = 'o';
const WATERLINE: char = '~';

/// The row the waterline sits on. Water is every row below it.
const SURFACE: u16 = 0;

/// Each sprite faces right. The mirror for a fish heading left swaps the
/// glyphs that have a handed twin and reverses each row.
const SPRITES: [&[&str]; 3] = [
    &["><>"],
    &[" _", ">(o>"],
    &[" \\  /\\", "  >(o )>", " /  \\/"],
];

const fn fish_colours(palette: &Palette) -> [Color; 5] {
    [
        palette.love,
        palette.gold,
        palette.rose,
        palette.iris,
        palette.foam,
    ]
}

const COLUMNS_PER_FISH: u16 = 20;
const MOST_FISH: usize = 8;
const SLOWEST: u16 = 3;

/// One tick in this many, a fish lets out a bubble.
const BUBBLE_ODDS: u32 = 30;

const COLUMNS_PER_WEED: u16 = 12;
const TALLEST_WEED: u16 = 4;

const SWAY_EVERY: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heading {
    Left,
    Right,
}

fn mirrored(glyph: char) -> char {
    match glyph {
        '<' => '>',
        '>' => '<',
        '(' => ')',
        ')' => '(',
        '/' => '\\',
        '\\' => '/',
        other => other,
    }
}

#[derive(Debug)]
struct Fish {
    rows: Vec<Vec<char>>,
    width: u16,
    heading: Heading,
    x: i32,
    y: u16,
    ticks_per_column: u16,
    ticks_since_move: u16,
    colour: Color,
}

impl Fish {
    fn new(sprite: &[&str], heading: Heading, x: i32, y: u16, colour: Color) -> Self {
        let width = sprite
            .iter()
            .map(|row| row.chars().count())
            .max()
            .unwrap_or(0);
        let rows = sprite
            .iter()
            .map(|row| {
                let mut cells: Vec<char> = row.chars().collect();
                cells.resize(width, ' ');
                if heading == Heading::Left {
                    cells.reverse();
                    for cell in &mut cells {
                        *cell = mirrored(*cell);
                    }
                }
                cells
            })
            .collect();
        Self {
            rows,
            width: u16::try_from(width).unwrap_or(u16::MAX),
            heading,
            x,
            y,
            ticks_per_column: 1,
            ticks_since_move: 0,
            colour,
        }
    }

    fn height(&self) -> u16 {
        u16::try_from(self.rows.len()).unwrap_or(u16::MAX)
    }

    /// The column of the fish's mouth, where a bubble starts.
    fn mouth(&self) -> i32 {
        match self.heading {
            Heading::Right => self.x + i32::from(self.width) - 1,
            Heading::Left => self.x,
        }
    }
}

#[derive(Debug)]
struct Bubble {
    x: u16,
    y: u16,
}

#[derive(Debug)]
struct Weed {
    x: u16,
    height: u16,
}

#[derive(Debug)]
pub struct Aquarium {
    rng: Rng,
    palette: &'static Palette,
    size: (u16, u16),
    fish: Vec<Fish>,
    bubbles: Vec<Bubble>,
    weeds: Vec<Weed>,

    ticks: u32,
    cues: Vec<Cue>,
}

impl Aquarium {
    pub fn new(rng: Rng, palette: &'static Palette) -> Self {
        Self {
            rng,
            palette,
            size: (0, 0),
            fish: Vec::new(),
            bubbles: Vec::new(),
            weeds: Vec::new(),

            ticks: 0,
            cues: Vec::new(),
        }
    }

    fn water_rows(&self) -> u16 {
        self.size.1.saturating_sub(SURFACE + 1)
    }

    fn random_depth(&mut self, height: u16) -> u16 {
        let deepest = self.size.1 - height;
        self.rng.random_range(SURFACE + 1..=deepest)
    }

    fn stock(&mut self) {
        let (width, _) = self.size;
        let wanted = usize::from(width / COLUMNS_PER_FISH).clamp(1, MOST_FISH);
        if self.fish.len() >= wanted {
            return;
        }
        let sprite = SPRITES[self.rng.random_range(0..SPRITES.len())];
        let heading = if self.rng.random_bool(0.5) {
            Heading::Right
        } else {
            Heading::Left
        };
        let colours = fish_colours(self.palette);
        let colour = colours[self.rng.random_range(0..colours.len())];
        let mut fish = Fish::new(sprite, heading, 0, 0, colour);
        if fish.height() > self.water_rows() {
            return;
        }
        fish.x = match heading {
            Heading::Right => -i32::from(fish.width),
            Heading::Left => i32::from(width),
        };
        fish.y = self.random_depth(fish.height());
        fish.ticks_per_column = self.rng.random_range(1..=SLOWEST);
        self.fish.push(fish);
    }

    fn plant_weeds(&mut self) {
        let (width, height) = self.size;
        self.weeds.clear();
        if height <= SURFACE + 1 {
            return;
        }
        let tallest = TALLEST_WEED.min(height - SURFACE - 1);
        for _ in 0..width / COLUMNS_PER_WEED {
            let weed = Weed {
                x: self.rng.random_range(0..width),
                height: self.rng.random_range(1..=tallest),
            };
            self.weeds.push(weed);
        }
    }

    fn swim(&mut self) {
        let (width, height) = self.size;
        let mut fish = std::mem::take(&mut self.fish);
        for one in &mut fish {
            one.ticks_since_move += 1;
            if one.ticks_since_move < one.ticks_per_column {
                continue;
            }
            one.ticks_since_move = 0;
            match one.heading {
                Heading::Right => {
                    one.x += 1;
                    if one.x >= i32::from(width) {
                        one.x = 1 - i32::from(one.width);
                        one.y = self.random_depth(one.height());
                    }
                }
                Heading::Left => {
                    one.x -= 1;
                    if one.x + i32::from(one.width) <= 0 {
                        one.x = i32::from(width) - 1;
                        one.y = self.random_depth(one.height());
                    }
                }
            }
            let mouth = one.mouth();
            if self.rng.random_range(0..BUBBLE_ODDS) == 0
                && let Ok(x) = u16::try_from(mouth)
                && x < width
                && one.y > SURFACE
                && one.y < height
            {
                self.bubbles.push(Bubble { x, y: one.y });
            }
        }
        self.fish = fish;
    }

    fn rise(&mut self) {
        for bubble in &mut self.bubbles {
            bubble.y = bubble.y.saturating_sub(1);
        }
        self.bubbles.retain(|bubble| bubble.y > SURFACE);
    }
}

impl Scene for Aquarium {
    fn tick(&mut self, area: Rect) {
        if (area.width, area.height) != self.size {
            self.size = (area.width, area.height);
            self.fish.clear();
            self.bubbles.clear();
            self.plant_weeds();
        }
        if area.width == 0 || area.height == 0 {
            return;
        }
        self.cues.push(Cue::Aquarium);
        self.ticks = self.ticks.wrapping_add(1);
        self.stock();
        self.swim();
        self.rise();
    }

    fn drain_cues(&mut self, out: &mut Vec<Cue>) {
        out.append(&mut self.cues);
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let (width, height) = (area.width.min(self.size.0), area.height.min(self.size.1));
        let mut put = |x: i32, y: i32, glyph: char, colour: Color| {
            if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y))
                && x < width
                && y < height
            {
                buf[(area.x + x, area.y + y)].set_char(glyph).set_fg(colour);
            }
        };

        if SURFACE < height {
            for x in 0..width {
                put(
                    i32::from(x),
                    i32::from(SURFACE),
                    WATERLINE,
                    self.palette.pine,
                );
            }
        }

        let sway = (self.ticks / SWAY_EVERY).is_multiple_of(2);
        for weed in &self.weeds {
            for row in 0..weed.height {
                let y = i32::from(height) - 1 - i32::from(row);
                let leans_left = row.is_multiple_of(2) == sway;
                let glyph = if leans_left { '(' } else { ')' };
                put(i32::from(weed.x), y, glyph, self.palette.pine);
            }
        }

        for fish in &self.fish {
            for (row, cells) in fish.rows.iter().enumerate() {
                let y = i32::from(fish.y) + i32::try_from(row).unwrap_or(0);
                for (column, &glyph) in cells.iter().enumerate() {
                    if glyph == ' ' {
                        continue;
                    }
                    let x = fish.x + i32::try_from(column).unwrap_or(0);
                    put(x, y, glyph, fish.colour);
                }
            }
        }

        for bubble in &self.bubbles {
            put(
                i32::from(bubble.x),
                i32::from(bubble.y),
                BUBBLE,
                self.palette.foam,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ROSE_PINE;
    use rand::SeedableRng;

    /// Shows a fish entering from the left after it swims beyond the right edge.
    /// Given: a fish moving past the last three columns.
    /// When: the aquarium ticks across the edge.
    /// Then: its last visible glyph leaves on the right and its first returns on the left.
    /// Why it matters: a whole sprite jumping back into view breaks the wrap.
    #[test]
    fn fish_wraps_from_right_to_left() {
        // Given:
        let area = Rect::new(0, 0, 20, 8);
        let mut tank = Aquarium::new(Rng::seed_from_u64(7), &ROSE_PINE);
        tank.size = (area.width, area.height);
        tank.fish
            .push(Fish::new(SPRITES[0], Heading::Right, 17, 4, ROSE_PINE.love));
        // When:
        for _ in 0..2 {
            tank.tick(area);
        }
        // Then:
        let fish = |tank: &Aquarium| {
            let mut buf = Buffer::empty(area);
            tank.render(area, &mut buf);
            area.positions()
                .filter(|p| buf[*p].fg == ROSE_PINE.love)
                .map(|p| (p.x, buf[p].symbol().to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(fish(&tank), [(19, ">".into())]);
        // And:
        tank.tick(area);
        assert_eq!(fish(&tank), [(0, ">".into())]);
    }

    /// Shows a bubble rising until it reaches the waterline.
    /// Given: a bubble six rows below the surface.
    /// When: the aquarium ticks six times.
    /// Then: the bubble rises one row per tick and leaves the surface clear.
    /// Why it matters: a bubble that remains at the surface covers the waterline.
    #[test]
    fn bubble_rises_and_pops_at_the_surface() {
        // Given:
        let area = Rect::new(0, 0, 20, 10);
        let mut tank = Aquarium::new(Rng::seed_from_u64(7), &ROSE_PINE);
        tank.size = (area.width, area.height);
        tank.bubbles.push(Bubble { x: 5, y: 6 });
        // When:
        for y in (0..6).rev() {
            tank.tick(area);
            let mut buf = Buffer::empty(area);
            tank.render(area, &mut buf);
            // Then:
            assert_eq!(buf[(5, y)].symbol(), if y == SURFACE { "~" } else { "o" });
            assert_ne!(buf[(5, y + 1)].symbol(), "o");
        }
    }
}
