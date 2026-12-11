//! # hearth: a terminal screensaver.
//!
//! ```text
//! main ─► loop { draw → handle_events → frame }
//!              │
//!              ├── cli       Command-line arguments
//!              ├── clock     The time since a scene began
//!              ├── config    The preferences kept between runs
//!              ├── dialog    A box over a pane, with its keys under it
//!              ├── dither    The ordered dither the scenes share
//!              ├── splitmix  The hash the scenes share for fixed noise
//!              ├── app       The panes, the picker, and the keys
//!              ├── events    Terminal events → App mutations
//!              ├── lengths   The box that sets the hourglass lengths
//!              ├── location  The box that sets the place of the weather
//!              ├── mark      The {hearth} lockup above the picker
//!              ├── pane      One scene, its seed, and the ticks it owes
//!              ├── picker    The scene list, the only chrome
//!              ├── scene     The Scene trait and the list of scenes
//!              ├── scenes    One module per scene
//!              ├── screen    Draws each frame as one synchronized update
//!              ├── sound     Turns the cues of the focused scene into sound
//!              ├── corpus    The source files the typing scene types
//!              ├── history   The commits the river scene draws
//!              ├── highlight Colours a source file by its grammar
//!              ├── minimap   A whole file drawn small, two lines to a row
//!              ├── octant    Eight pixels to a cell, in octant glyphs
//!              ├── snippet   Cuts a source file into one snippet per function
//!              ├── tree      The rows of a file tree for one open path
//!              └── theme     The palette
//! ```

pub mod app;
pub mod cli;
pub mod clock;
pub mod config;
pub mod corpus;
pub mod dialog;
pub mod dither;
pub mod events;
pub mod highlight;
pub mod history;
pub mod lengths;
pub mod location;
pub mod mark;
pub mod minimap;
pub mod octant;
pub mod pane;
pub mod picker;
pub mod scene;
pub mod scenes;
pub mod screen;
pub mod snippet;
pub mod sound;
mod source_file;
pub mod splitmix;
pub mod theme;
pub mod tree;
pub mod weather;
