use std::sync::Arc;

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::config::Background;
use crate::corpus::Corpus;
use crate::scene::{Control, FRAMES_PER_TICK, QUARTERS_PER_TICK, Rate, Scene, SceneKind, Settings};
use crate::scenes::hourglass::Lengths;
use crate::scenes::typing::Speed;
use crate::scenes::weather::View;
use crate::sound::Cue;
use crate::theme::{self, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Every split is 1:1, so the panes keep their places relative to each
/// other on any screen. The focus moves on this plane, because a key
/// arrives with no frame size.
const PLANE: Rect = Rect::new(0, 0, 1 << 15, 1 << 15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    Beside,
    Below,
}

/// A leaf names its pane by its place in `Panes::panes`, so a split
/// replaces one leaf and moves no scene.
#[derive(Debug)]
enum Node {
    Leaf(usize),
    Split(Split, Box<Node>, Box<Node>),
}

/// The panes on screen as an i3 tree of splits, each split 1:1.
#[derive(Debug)]
pub struct Panes {
    tree: Node,
    panes: Vec<Pane>,
    focus: usize,
}

/// Where each pane and each rule goes in one area. `panes` is in the
/// order of `Panes::panes`.
#[derive(Debug)]
pub struct Layout {
    pub panes: Vec<Rect>,
    pub rules: Vec<(Split, Rect)>,
}

impl Panes {
    pub fn new(pane: Pane) -> Self {
        Self {
            tree: Node::Leaf(0),
            panes: vec![pane],
            focus: 0,
        }
    }

    pub fn focus(&self) -> usize {
        self.focus
    }

    pub fn is_split(&self) -> bool {
        self.panes.len() > 1
    }

    /// The nearest pane on that side that shares a row or a column with
    /// the focused one, and of two at the same distance, the one across
    /// from its middle. At an edge the focus stays.
    pub fn move_focus(&mut self, direction: Direction) {
        let panes = self.layout(PLANE).panes;
        let from = panes[self.focus];
        let middle = Position::new(from.x + from.width / 2, from.y + from.height / 2);
        let beside = |to: &Rect| from.top() < to.bottom() && to.top() < from.bottom();
        let above = |to: &Rect| from.left() < to.right() && to.left() < from.right();
        let gap = |to: &Rect| match direction {
            Direction::Left => {
                (to.right() <= from.left() && beside(to)).then(|| from.left() - to.right())
            }
            Direction::Right => {
                (from.right() <= to.left() && beside(to)).then(|| to.left() - from.right())
            }
            Direction::Up => {
                (to.bottom() <= from.top() && above(to)).then(|| from.top() - to.bottom())
            }
            Direction::Down => {
                (from.bottom() <= to.top() && above(to)).then(|| to.top() - from.bottom())
            }
        };
        let across = |to: &Rect| match direction {
            Direction::Left | Direction::Right => (to.top()..to.bottom()).contains(&middle.y),
            Direction::Up | Direction::Down => (to.left()..to.right()).contains(&middle.x),
        };
        let nearest = panes
            .iter()
            .enumerate()
            .filter_map(|(index, to)| Some((index, gap(to)?, !across(to))))
            .min_by_key(|&(_, gap, off)| (gap, off));
        if let Some((index, _, _)) = nearest {
            self.focus = index;
        }
    }

    pub fn focused(&self) -> &Pane {
        &self.panes[self.focus]
    }

    pub fn focused_mut(&mut self) -> &mut Pane {
        &mut self.panes[self.focus]
    }

    pub fn iter(&self) -> impl Iterator<Item = &Pane> {
        self.panes.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Pane> {
        self.panes.iter_mut()
    }

    /// The new pane goes after the focused one and takes the focus, as in
    /// i3.
    pub fn split(&mut self, split: Split, pane: Pane) {
        let added = self.panes.len();
        self.panes.push(pane);
        if let Some(leaf) = self.tree.leaf_mut(self.focus) {
            *leaf = Node::Split(
                split,
                Box::new(Node::Leaf(self.focus)),
                Box::new(Node::Leaf(added)),
            );
        }
        self.focus = added;
    }

    /// The sibling of the focused pane takes the area of their split and
    /// the focus. The last pane does not close.
    pub fn close(&mut self) {
        let gone = self.focus;
        let Some(sibling) = self.tree.remove(gone) else {
            return;
        };
        self.tree.renumber(gone);
        self.panes.remove(gone);
        self.focus = if sibling > gone { sibling - 1 } else { sibling };
    }

    pub fn layout(&self, area: Rect) -> Layout {
        let mut layout = Layout {
            panes: vec![Rect::default(); self.panes.len()],
            rules: Vec::new(),
        };
        self.tree.place(area, &mut layout);
        layout
    }
}

impl Node {
    fn leaf_mut(&mut self, index: usize) -> Option<&mut Node> {
        match self {
            Node::Leaf(leaf) if *leaf == index => Some(self),
            Node::Leaf(_) => None,
            Node::Split(_, first, second) => match first.leaf_mut(index) {
                Some(leaf) => Some(leaf),
                None => second.leaf_mut(index),
            },
        }
    }

    /// Replaces the split that holds the leaf with the leaf's sibling, and
    /// answers the first pane of that sibling.
    fn remove(&mut self, index: usize) -> Option<usize> {
        let Node::Split(_, first, second) = self else {
            return None;
        };
        let kept = match (&**first, &**second) {
            (Node::Leaf(leaf), _) if *leaf == index => {
                std::mem::replace(&mut **second, Node::Leaf(0))
            }
            (_, Node::Leaf(leaf)) if *leaf == index => {
                std::mem::replace(&mut **first, Node::Leaf(0))
            }
            _ => return first.remove(index).or_else(|| second.remove(index)),
        };
        *self = kept;
        Some(self.first_leaf())
    }

    fn first_leaf(&self) -> usize {
        match self {
            Node::Leaf(index) => *index,
            Node::Split(_, first, _) => first.first_leaf(),
        }
    }

    /// Closes the gap that a removed pane leaves in `Panes::panes`.
    fn renumber(&mut self, gone: usize) {
        match self {
            Node::Leaf(index) if *index > gone => *index -= 1,
            Node::Leaf(_) => {}
            Node::Split(_, first, second) => {
                first.renumber(gone);
                second.renumber(gone);
            }
        }
    }

    fn place(&self, area: Rect, layout: &mut Layout) {
        match self {
            Node::Leaf(index) => layout.panes[*index] = area,
            Node::Split(split, first, second) => {
                let (before, rule, after) = halves(*split, area);
                layout.rules.push((*split, rule));
                first.place(before, layout);
                second.place(after, layout);
            }
        }
    }
}

/// The first half takes the smaller share of an odd length, and the rule
/// takes one cell between the two.
fn halves(split: Split, area: Rect) -> (Rect, Rect, Rect) {
    let length = match split {
        Split::Beside => area.width,
        Split::Below => area.height,
    };
    let first = length.saturating_sub(1) / 2;
    let rule = (length - first).min(1);
    let second = length - first - rule;
    match split {
        Split::Beside => (
            Rect::new(area.x, area.y, first, area.height),
            Rect::new(area.x + first, area.y, rule, area.height),
            Rect::new(area.x + first + rule, area.y, second, area.height),
        ),
        Split::Below => (
            Rect::new(area.x, area.y, area.width, first),
            Rect::new(area.x, area.y + first, area.width, rule),
            Rect::new(area.x, area.y + first + rule, area.width, second),
        ),
    }
}

/// Gold corner marks, the region form of the `[ ]` marker, so the frame
/// around the pane keeps its colour.
pub fn render_focus(pane: Rect, palette: &Palette, buf: &mut Buffer) {
    if pane.is_empty() {
        return;
    }
    let gold = Style::default().fg(palette.marker());
    buf[(pane.left(), pane.top())]
        .set_symbol(theme::RULE.top_left)
        .set_style(gold);
    buf[(pane.right() - 1, pane.bottom() - 1)]
        .set_symbol(theme::RULE.bottom_right)
        .set_style(gold);
}

/// A rule cell joins any rule that ends against its side, so two rules
/// meet in a tee and do not read as two frames drawn over each other.
pub fn render_rules(rules: &[(Split, Rect)], palette: &Palette, buf: &mut Buffer) {
    let on_rule = |x: Option<u16>, y: Option<u16>| match (x, y) {
        (Some(x), Some(y)) => rules
            .iter()
            .any(|(_, rule)| rule.contains(Position::new(x, y))),
        _ => false,
    };
    let style = Style::default().fg(palette.muted).bg(palette.base);
    for (split, rule) in rules {
        for Position { x, y } in rule.positions() {
            let symbol = match split {
                Split::Beside => match (
                    on_rule(x.checked_sub(1), Some(y)),
                    on_rule(x.checked_add(1), Some(y)),
                ) {
                    (true, true) => theme::RULE.cross,
                    (false, true) => theme::RULE.vertical_right,
                    (true, false) => theme::RULE.vertical_left,
                    (false, false) => theme::RULE.vertical,
                },
                Split::Below => match (
                    on_rule(Some(x), y.checked_sub(1)),
                    on_rule(Some(x), y.checked_add(1)),
                ) {
                    (true, true) => theme::RULE.cross,
                    (false, true) => theme::RULE.horizontal_down,
                    (true, false) => theme::RULE.horizontal_up,
                    (false, false) => theme::RULE.horizontal,
                },
            };
            buf[(x, y)].set_symbol(symbol).set_style(style);
        }
    }
}

/// One scene and the seed it was built from. Each pane keeps its own seed,
/// so a restart in one pane replays nothing in another.
pub struct Pane {
    pub kind: SceneKind,
    pub seed: u64,
    palette: &'static Palette,
    background: Background,
    scene: Box<dyn Scene>,
    /// The share of a tick owed and not yet run, in `CREDIT_PER_TICK`
    /// parts, carried from frame to frame.
    credit: u32,
}

impl std::fmt::Debug for Pane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pane")
            .field("kind", &self.kind)
            .field("seed", &self.seed)
            .finish_non_exhaustive()
    }
}

impl Pane {
    pub fn new(
        kind: SceneKind,
        seed: u64,
        palette: &'static Palette,
        background: Background,
        corpus: &Arc<Corpus>,
        speed: Speed,
        settings: Settings,
    ) -> Self {
        Self {
            kind,
            seed,
            palette,
            background,
            scene: kind.build(seed, palette, background, corpus, speed, settings),
            credit: 0,
        }
    }

    /// Rebuilds the scene from the next seed in the chain, so a run with
    /// `--seed` replays the same sequence of restarts.
    pub fn restart(&mut self, corpus: &Arc<Corpus>, speed: Speed, settings: Settings) {
        self.seed = self.seed.wrapping_add(1);
        self.rebuild(corpus, speed, settings);
    }

    pub fn repaint(
        &mut self,
        palette: &'static Palette,
        background: Background,
        corpus: &Arc<Corpus>,
        speed: Speed,
        settings: Settings,
    ) {
        self.palette = palette;
        self.background = background;
        if !self.scene.repaint(palette) {
            self.rebuild(corpus, speed, settings);
        }
    }

    pub fn rebuild(&mut self, corpus: &Arc<Corpus>, speed: Speed, settings: Settings) {
        self.credit = 0;
        self.scene = self.kind.build(
            self.seed,
            self.palette,
            self.background,
            corpus,
            speed,
            settings,
        );
    }

    pub fn control(&mut self, control: Control) -> bool {
        self.scene.control(control)
    }

    pub fn set_lengths(&mut self, lengths: Lengths) {
        self.scene.set_lengths(lengths);
    }

    pub fn set_view(&mut self, view: View) {
        self.scene.set_view(view);
    }

    pub fn set_speed(&mut self, speed: Speed) {
        self.scene.set_speed(speed);
    }

    /// Returns whether the frame moved anything the pane draws.
    pub fn tick(&mut self, rate: Rate, area: Rect) -> bool {
        advance(&mut *self.scene, self.kind, rate, &mut self.credit, area)
    }

    pub fn hide(&mut self) {
        self.scene.hide();
    }

    pub fn drain_cues(&mut self, out: &mut Vec<Cue>) {
        self.scene.drain_cues(out);
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer) {
        self.scene.render(area, buf);
    }
}

/// A rate counts quarters of a tick for each tick, and a tick has
/// `FRAMES_PER_TICK` frames, so a frame earns `rate.quarters()` of these
/// parts and the count stays whole.
const CREDIT_PER_TICK: u32 = QUARTERS_PER_TICK * FRAMES_PER_TICK;

/// Runs one frame. A scene ticks once for each whole tick its rate has paid
/// for, then learns how far it is towards the next. Typing counts its own
/// speed in keystrokes, so it ticks as a scene at 1× does, whatever the
/// rate. Returns whether the frame moved anything the scene draws: a tick
/// always may.
pub fn advance(
    scene: &mut dyn Scene,
    kind: SceneKind,
    rate: Rate,
    credit: &mut u32,
    area: Rect,
) -> bool {
    *credit += if kind == SceneKind::Typing {
        QUARTERS_PER_TICK
    } else {
        rate.quarters()
    };
    let mut ticked = false;
    while *credit >= CREDIT_PER_TICK {
        *credit -= CREDIT_PER_TICK;
        scene.tick(area);
        ticked = true;
    }
    let glided = scene.set_progress(f64::from(*credit) / f64::from(CREDIT_PER_TICK));
    ticked || glided
}
