#![allow(clippy::unwrap_used)]

use crossterm::style::force_color_output;
use hearth::screen::Output;
use ratatui::backend::Backend;
use ratatui::buffer::Cell;
use ratatui::style::{Color, Style};

/// Monochrome output preserves the attributes on each glyph.
/// Given: a row of coloured cells with plain, bold, and reversed text.
/// When: a monochrome terminal reads the row.
/// Then: text and attributes survive each colour change in the default colours.
/// Why it matters: an empty SGR colour command clears active attributes.
#[test]
fn monochrome_preserves_text_and_attributes_through_colour_changes() {
    // Given:
    force_color_output(false);
    let mut cells = [
        Cell::new("a"),
        Cell::new("b"),
        Cell::new("c"),
        Cell::new("d"),
    ];
    let red = Style::new().fg(Color::Red).bg(Color::Blue);
    cells[0].set_style(red);
    cells[1].set_style(red.bold());
    cells[2].set_style(red.fg(Color::Green).bold().reversed());
    cells[3].set_style(red.bg(Color::Yellow));

    // When:
    let mut bytes = Vec::new();
    Output::new(&mut bytes)
        .draw((0..).zip(&cells).map(|(x, cell)| (x, 0, cell)))
        .unwrap();
    let mut terminal = vt100::Parser::default();
    terminal.process(&bytes);

    // Then:
    let default = vt100::Color::Default;
    let shown: Vec<_> = (0..4)
        .map(|x| {
            let cell = terminal.screen().cell(0, x).unwrap();
            (
                cell.contents(),
                cell.fgcolor(),
                cell.bgcolor(),
                cell.bold(),
                cell.inverse(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("a", default, default, false, false),
            ("b", default, default, true, false),
            ("c", default, default, true, true),
            ("d", default, default, false, false),
        ]
    );
}
