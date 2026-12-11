#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod frames;
mod palette;

use std::fs;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
#[cfg(target_os = "macos")]
use std::{os::unix::fs::MetadataExt, process::Command};

use clap::Parser;
use hearth::app::App;
use hearth::cli::Cli;
use hearth::config::{Background, Config};
use hearth::corpus::Corpus;
use hearth::scene::{ALL, SceneKind};
use hearth::scenes::typing::Speed;
use hearth::scenes::weather::View;
use hearth::sound::Volume;
use hearth::theme;
use hearth::weather::Location;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use palette::colours;

const AREA: Rect = Rect::new(0, 0, 60, 6);

/// A path in a fresh folder, holding `text` when there is some.
fn config_file(name: &str, text: Option<&str>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hearth-config-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    if let Some(text) = text {
        fs::write(&path, text).unwrap();
    }
    path
}

fn app(args: &[&str], config: &Config) -> App {
    let cli = Cli::try_parse_from(args).unwrap();
    cli.app(config, Arc::new(Corpus::embedded()))
}

fn frame(app: &App) -> Buffer {
    let mut buffer = Buffer::empty(AREA);
    app.render(AREA, &mut buffer);
    buffer
}

fn header(app: &App) -> String {
    let buffer = frame(app);
    (0..AREA.width)
        .map(|x| buffer[(x, 0)].symbol().to_string())
        .collect()
}

/// Given: a file that sets fire to 2 and typing to 80.
/// When: hearth starts fire, and `-` is pressed in fire, in life, and `+`
/// in typing.
/// Then: fire steps down from 2×, life from 1×, and typing from 80.
///
/// Why it matters: a speed in the file that does not reach the scene is
/// a preference the user saved for nothing.
#[test]
fn a_speed_in_the_file_is_the_speed_a_scene_starts_at() {
    // Given:
    let path = config_file("speeds", Some("[speed]\nfire = 2.0\ntyping = 80\n"));
    let config = Config::load(&path).unwrap();

    // When, then:
    let mut app = app(&["hearth", "fire"], &config);
    app.slower();
    assert!(header(&app).contains("1.5×"), "{}", header(&app));
    app.next_scene();
    app.slower();
    assert!(header(&app).contains("¾×"), "{}", header(&app));
    for _ in 1..frames::tabs(SceneKind::Fire, SceneKind::Typing) {
        app.next_scene();
    }
    app.faster();
    let typing: Speed = "80".parse().unwrap();
    let shown = format!("{} cps", typing.faster());
    assert!(header(&app).contains(&shown), "{}", header(&app));
}

/// Given: a path where no file exists.
/// When: the config loads from it and hearth starts fire.
/// Then: fire starts at 1×, and the file still does not exist.
///
/// Why it matters: a read that creates the file writes to the user's
/// home on a run that changed nothing.
#[test]
fn a_missing_file_gives_the_defaults_and_is_not_created() {
    let path = config_file("missing", None);
    let config = Config::load(&path).unwrap();
    let mut app = app(&["hearth", "fire"], &config);
    app.slower();
    assert!(header(&app).contains("¾×"), "{}", header(&app));
    assert!(!path.exists());
}

/// Given: a file whose scene is fire.
/// When: hearth starts with no scene named, and with life named.
/// Then: the first is fire and the second is life, frame for frame.
///
/// Why it matters: the command line is the user's choice for this run,
/// and the file only fills in what it leaves out.
#[test]
fn the_command_line_comes_before_the_file() {
    let path = config_file("scene", Some("scene = \"fire\"\n"));
    let config = Config::load(&path).unwrap();
    let corpus = Arc::new(Corpus::embedded());
    for (args, kind) in [
        (&["hearth", "--seed", "7"][..], SceneKind::Fire),
        (&["hearth", "life", "--seed", "7"], SceneKind::Life),
    ] {
        let mut started = app(args, &config);
        let mut expected = App::new(kind, 7, Arc::clone(&corpus));
        for _ in 0..5 {
            started.tick(AREA);
            expected.tick(AREA);
        }
        assert_eq!(frame(&started), frame(&expected), "{args:?}");
    }
}

/// Given: files with a word for a speed, a speed between two steps, a
/// typing speed of zero, a key no scene has, a scene that does not exist,
/// a theme that does not exist, a `shortest` over 1, under 0, not a
/// number or a word, a key the typing table does not have, a typing value
/// that is not a table, and text that is not TOML.
/// When: each loads.
/// Then: each fails with a message that names the file and, where there
/// is one, the key.
#[test]
fn a_bad_value_names_the_file_and_the_key() {
    let cases = [
        ("word", "[speed]\nfire = \"fast\"\n", "speed.fire"),
        ("between", "[speed]\nfire = 1.7\n", "speed.fire"),
        ("zero", "[speed]\ntyping = 0\n", "speed.typing"),
        ("unknown", "[speed]\nfyre = 2\n", "speed.fyre"),
        ("start-nope", "scene = \"nope\"\n", "scene"),
        ("palette-nope", "theme = \"nope\"\n", "theme"),
        ("long-work", "[hourglass]\nwork = 181\n", "hourglass.work"),
        ("no-break", "[hourglass]\nbreak = 0\n", "hourglass.break"),
        (
            "words",
            "[hourglass]\nlong_break = \"x\"\n",
            "hourglass.long_break",
        ),
        ("nap", "[hourglass]\nnap = 3\n", "hourglass.nap"),
        ("flat", "hourglass = 5\n", "hourglass"),
        ("rate", "[speed]\nhourglass = 2\n", "speed.hourglass"),
        ("over-one", "[typing]\nshortest = 1.5\n", "typing.shortest"),
        (
            "under-zero",
            "[typing]\nshortest = -0.25\n",
            "typing.shortest",
        ),
        ("nan", "[typing]\nshortest = nan\n", "typing.shortest"),
        ("half", "[typing]\nshortest = \"half\"\n", "typing.shortest"),
        ("fill-unknown", "[typing]\nlongest = 1\n", "typing.longest"),
        ("fill-flat", "typing = 0.5\n", "typing"),
        ("off-step", "volume = 65\n", "volume"),
        ("too-loud", "volume = 110\n", "volume"),
        ("loud", "volume = \"loud\"\n", "volume"),
        ("broken", "[speed\n", ""),
    ];
    for (name, text, key) in cases {
        let path = config_file(name, Some(text));
        let error = Config::load(&path).unwrap_err();
        assert!(
            error.contains(&path.display().to_string()),
            "{name}: {error}"
        );
        assert!(error.contains(key), "{name}: {error}");
    }
}

/// The background is the theme's unless the file asks for the terminal's.
/// Given: files with no background, with `background = "terminal"`, with
/// `background = "theme"`, with `background = "glass"`, and with a key
/// hearth does not know.
/// When: each loads.
/// Then: the first and the third give the theme's background and the
/// second the terminal's. The fourth fails with a message that names the
/// key and both values, and the last with one that lists `background`
/// among the settings.
///
/// Why it matters: the terminal's background on by default would show a
/// light theme over a dark terminal, and a wrong value that loads quietly
/// is a setting the user saved for nothing.
#[test]
fn the_background_is_the_themes_unless_the_file_asks_for_the_terminals() {
    for (name, text, expected) in [
        ("bg-none", "", Background::Theme),
        (
            "bg-set-t",
            "background = \"terminal\"\n",
            Background::Terminal,
        ),
        ("bg-set-p", "background = \"theme\"\n", Background::Theme),
    ] {
        // Given:
        let path = config_file(name, Some(text));

        // When:
        let config = Config::load(&path).unwrap();

        // Then:
        assert_eq!(config.background, expected, "{name}");
    }

    let path = config_file("bg-glass", Some("background = \"glass\"\n"));
    let error = Config::load(&path).unwrap_err();
    for word in ["background", "theme", "terminal"] {
        assert!(error.contains(word), "{error}");
    }

    let path = config_file("bg-unknown", Some("backdrop = \"terminal\"\n"));
    let error = Config::load(&path).unwrap_err();
    assert!(error.contains("background"), "{error}");
}

/// Given: files with no volume, with `volume = 60`, and with `volume = 0`.
/// When: each loads.
/// Then: the first plays at 100%, the second at 60%, and the third at 0%.
///
/// Why it matters: hearth must not play quieter for a user who never
/// chose a volume.
#[test]
fn the_volume_is_full_unless_the_file_sets_one() {
    for (name, text, percent) in [
        ("volume-none", "", 100),
        ("volume-60", "volume = 60\n", 60),
        ("volume-0", "volume = 0\n", 0),
    ] {
        // Given:
        let path = config_file(name, Some(text));

        // When:
        let config = Config::load(&path).unwrap();

        // Then:
        assert_eq!(
            config.volume,
            Volume::from_percent(percent).unwrap(),
            "{name}"
        );
    }
}

/// Given: a file with a comment above the table, one above `fire`, one
/// after its value, and `matrix` after `fire`.
/// When: hearth saves to it, `+` is pressed in fire, and `+` in typing.
/// Then: the file reads fire at 3 and typing one step above the default,
/// every comment is still there, and `fire` still comes before `matrix`.
///
/// Why it matters: a save that rewrites the file from scratch throws away
/// the notes the user wrote in it.
#[test]
fn plus_saves_the_speed_and_keeps_the_comments() {
    // Given:
    let text = "# my speeds\n[speed]\n# the fire one\nfire = 2.0 # quick\nmatrix = 0.5\n";
    let path = config_file("save", Some(text));
    let config = Config::load(&path).unwrap();
    let mut app = app(&["hearth", "fire"], &config).saving_to(path.clone());

    // When:
    app.faster();
    for _ in 0..frames::tabs(SceneKind::Fire, SceneKind::Typing) {
        app.next_scene();
    }
    app.faster();

    // Then:
    let saved = Config::load(&path).unwrap();
    let fire = app_with(&saved, "fire");
    assert!(fire.contains("3×"), "{fire}");
    assert_eq!(saved.typing, Some(Speed::DEFAULT.faster()));
    let text = fs::read_to_string(&path).unwrap();
    for comment in ["# my speeds", "# the fire one", "# quick"] {
        assert!(text.contains(comment), "{comment} lost: {text}");
    }
    assert!(
        text.find("fire").unwrap() < text.find("matrix").unwrap(),
        "{text}"
    );
}

/// The header after the scene steps to its own speed and back, which
/// shows the speed it started at.
fn app_with(config: &Config, scene: &str) -> String {
    let mut app = app(&["hearth", scene], config);
    app.faster();
    app.slower();
    header(&app)
}

/// Given: a path in a folder that does not exist yet.
/// When: `-` is pressed in fire.
/// Then: the folder and the file now exist, and the file reads fire at ¾×.
#[test]
fn the_first_save_creates_the_folder_and_the_file() {
    let path = config_file("first", None)
        .parent()
        .unwrap()
        .join("new")
        .join("config.toml");
    let mut app = app(&["hearth", "fire"], &Config::default()).saving_to(path.clone());
    app.slower();
    let saved = Config::load(&path).unwrap();
    assert!(app_with(&saved, "fire").contains("¾×"));
}

/// Given: a config file in a folder no one may write to.
/// When: `+` is pressed in fire.
/// Then: the notice shows the new speed and that it was not saved, fire
/// runs at that speed, and the file is unchanged.
///
/// Why it matters: a save that fails in silence lets the user think the
/// speed will be there next run, and one that stops the scene loses a
/// screensaver to a full disk.
#[test]
fn a_failed_save_shows_in_the_notice_and_keeps_the_speed() {
    // Given:
    let path = config_file("locked", Some("[speed]\nfire = 2.0\n"));
    let folder = path.parent().unwrap().to_path_buf();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let config = Config::load(&path).unwrap();
    let mut app = app(&["hearth", "fire"], &config).saving_to(path.clone());

    // When:
    app.faster();

    // Then:
    let shown = header(&app);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(shown.contains("3×"), "{shown}");
    assert!(shown.contains("not saved"), "{shown}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "[speed]\nfire = 2.0\n");
}

/// Given: a config file that is a symlink to a file in another folder, as
/// a dotfiles manager makes.
/// When: `+` is pressed in fire.
/// Then: the link is still a link, and the file it points to holds the
/// new speed.
///
/// Why it matters: a save that renames over the link puts a plain file in
/// its place, and the user's dotfiles stop seeing every later change.
#[test]
fn a_save_through_a_symlink_keeps_the_link() {
    // Given:
    let real = config_file("real", Some("[speed]\nfire = 2.0\n"));
    let link = config_file("link", None);
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let config = Config::load(&link).unwrap();
    let mut app = app(&["hearth", "fire"], &config).saving_to(link.clone());

    // When:
    app.faster();

    // Then:
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let saved = Config::load(&real).unwrap();
    assert!(app_with(&saved, "fire").contains("3×"));
}

/// Given: a file that sets fire to 2 and typing to 80.
/// When: hearth starts with no scene and the picker renders in a terminal
/// tall enough for every scene.
/// Then: the fire row reads `fire 2×`, the typing row `typing 80 cps`, and
/// the life row `life 1×`.
///
/// Why it matters: a picker that shows the default speed for a scene the
/// user slowed down tells them the wrong thing about what Enter starts.
#[test]
fn the_picker_shows_each_scene_at_its_saved_speed() {
    // Given:
    let path = config_file("picker", Some("[speed]\nfire = 2.0\ntyping = 80\n"));
    let config = Config::load(&path).unwrap();
    let app = app(&["hearth"], &config);

    // When:
    let tall = frames::tall();
    let area = Rect::new(0, 0, 100, tall);
    let mut buffer = Buffer::empty(area);
    app.render(area, &mut buffer);
    let rows: Vec<String> = (0..area.height)
        .map(|y| {
            let row: String = (0..area.width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect();
            row.split_whitespace()
                .filter(|word| *word != "│")
                .collect::<Vec<_>>()
                .join(" ")
                .replace(['[', ']'], "")
        })
        .collect();

    // Then:
    for expected in ["fire 2×", "typing 80 cps", "life 1×"] {
        assert!(
            rows.iter().any(|row| row == expected),
            "{expected}: {rows:#?}"
        );
    }
}

/// Given: a file that sets each theme other than the default, by the name
/// the file gives it.
/// When: hearth starts the picker, and then each scene, and runs a while.
/// Then: no cell draws in a Rose Pine colour that the theme does not have,
/// and no glyph and no background is left in the terminal's own colour.
///
/// Why it matters: one surface that keeps the old colours, or the
/// terminal's, draws dark on a light theme and reads as broken.
#[test]
fn a_theme_in_the_file_colours_every_scene_and_the_picker() {
    let area = Rect::new(0, 0, 100, 30);
    for &(name, palette) in &theme::THEMES[1..] {
        // Given:
        let text = format!("theme = \"{name}\"\n");
        let path = config_file(&format!("theme-{name}"), Some(&text));
        let config = Config::load(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let own = colours(palette);
        let foreign: Vec<Color> = colours(&theme::ROSE_PINE)
            .into_iter()
            .filter(|colour| !own.contains(colour))
            .collect();
        assert_theme_everywhere(&config, area, name, &foreign);
    }
}

/// Starts the picker and each scene under `config`, and checks every cell
/// of a frame against `foreign`, the colours the theme must not show.
///
/// Every start takes one seed. A cell's colour averages its pixels, so a
/// shaded edge passes through a smooth range of the theme's blends, and on
/// some seeds one of them lands on a Rose Pine colour exactly. A scene that
/// reads a Rose Pine colour shows it on every seed, so one seed finds it.
fn assert_theme_everywhere(config: &Config, area: Rect, name: &str, foreign: &[Color]) {
    let mut starts = vec![vec!["hearth", "--seed", "7"]];
    starts.extend(
        ALL.iter()
            .map(|kind| vec!["hearth", kind.name(), "--seed", "7"]),
    );
    for args in starts {
        // When:
        let mut app = app(&args, config);
        for _ in 0..40 {
            app.tick(area);
        }
        let mut buffer = Buffer::empty(area);
        app.render(area, &mut buffer);

        // Then:
        for position in area.positions() {
            let cell = &buffer[position];
            let at = format!("{name} {args:?} at {position:?}");
            assert!(
                !foreign.contains(&cell.fg),
                "Rose Pine fg {:?} {at}",
                cell.fg
            );
            assert!(
                !foreign.contains(&cell.bg),
                "Rose Pine bg {:?} {at}",
                cell.bg
            );
            assert_ne!(cell.bg, Color::Reset, "terminal bg {at}");
            if !cell.symbol().trim().is_empty() {
                assert_ne!(
                    cell.fg,
                    Color::Reset,
                    "terminal fg on {:?} {at}",
                    cell.symbol()
                );
            }
        }
    }
}

/// Given: a file with a comment above `theme`, one after its value, and a
/// speed table, and a second file with no `theme` key.
/// When: hearth saves to each, and `t` is pressed.
/// Then: the first file reads the next theme with every comment and the
/// speed where they were, and the second file loads with the next theme
/// and its speed.
///
/// Why it matters: a theme chosen with a key that the next start forgets
/// is a choice the user makes again every run.
#[test]
fn t_saves_the_theme_and_keeps_the_comments() {
    let (next, _) = theme::THEMES[1];
    let cases = [
        (
            "theme-commented",
            "# looks\ntheme = \"rose-pine\" # the default\n\n[speed]\nfire = 2.0\n",
        ),
        ("theme-absent", "[speed]\nfire = 2.0\n"),
    ];
    for (name, text) in cases {
        // Given:
        let path = config_file(name, Some(text));
        let config = Config::load(&path).unwrap();
        let mut app = app(&["hearth", "fire"], &config).saving_to(path.clone());

        // When:
        app.next_theme();

        // Then:
        let saved = fs::read_to_string(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(
            loaded.theme.map(|at| theme::THEMES[at].0),
            Some(theme::THEMES[1].0),
            "{name}: {saved}"
        );
        assert!(saved.contains("fire = 2.0"), "{name}: {saved}");
        if name == "theme-commented" {
            assert_eq!(
                saved,
                format!("# looks\ntheme = \"{next}\" # the default\n\n[speed]\nfire = 2.0\n")
            );
        }
    }
}

/// Given: a file in a folder hearth may not write to.
/// When: `t` is pressed in a scene and in the picker.
/// Then: the notice names the new theme and says it was not saved, and the
/// file is as it was.
///
/// Why it matters: a save that fails without a word leaves the user sure
/// that the next start keeps this theme.
#[test]
fn a_failed_theme_save_shows_in_the_notice() {
    // Given:
    let path = config_file("theme-locked", Some("[speed]\nfire = 2.0\n"));
    let folder = path.parent().unwrap().to_path_buf();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let config = Config::load(&path).unwrap();
    // When:
    let shown = [&["hearth", "fire"][..], &["hearth"]].map(|args| {
        let mut app = app(args, &config).saving_to(path.clone());
        app.next_theme();
        header(&app)
    });
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

    // Then:
    let (next, _) = theme::THEMES[1];
    for row in shown {
        assert!(row.contains(next), "{row}");
        assert!(row.contains("not saved"), "{row}");
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), "[speed]\nfire = 2.0\n");
}

/// The picker shows the hourglass lengths from the file.
/// Given: a file whose `[hourglass]` table sets work to 50 minutes and the
/// break to 10, and a file with no table.
/// When: hearth starts on the picker with each.
/// Then: the hourglass row reads 50/10/15 min with the first, so the long
/// break keeps its default, and 25/5/15 min with the second.
///
/// Why it matters: a length in the file that does not reach the hourglass
/// is a preference the user saved for nothing.
#[test]
fn the_picker_shows_the_hourglass_lengths_from_the_file() {
    for (name, text, expected) in [
        (
            "lengths",
            "[hourglass]\nwork = 50\nbreak = 10\n",
            "hourglass 50/10/15 min",
        ),
        ("no-lengths", "", "hourglass 25/5/15 min"),
    ] {
        // Given:
        let path = config_file(name, Some(text));
        let config = Config::load(&path).unwrap();
        let app = app(&["hearth"], &config);

        // When:
        let tall = frames::tall();
        let area = Rect::new(0, 0, 100, tall);
        let mut buffer = Buffer::empty(area);
        app.render(area, &mut buffer);

        // Then:
        let rows: Vec<String> = (0..area.height)
            .map(|y| {
                let row: String = (0..area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect();
                row.split_whitespace()
                    .filter(|word| *word != "│")
                    .collect::<Vec<_>>()
                    .join(" ")
                    .replace(['[', ']'], "")
            })
            .collect();
        assert!(
            rows.iter().any(|row| row == expected),
            "{expected}: {rows:#?}"
        );
    }
}

/// `+` and `-` on the hourglass change its time and save nothing.
/// Given: hearth on the hourglass, saving to a file that holds a comment.
/// When: `+` is pressed, then `-`.
/// Then: the screen shows 26:00 left in the first work round, then 25:00
/// left, and the file is as it was each time.
///
/// Why it matters: the hourglass keeps real time, so a speed for it would
/// mean nothing, and a save of one would put a key in the file that the
/// next start refuses.
#[test]
fn plus_and_minus_on_the_hourglass_save_nothing() {
    // Given:
    let text = "# my settings\n";
    let path = config_file("hourglass-keys", Some(text));
    let config = Config::load(&path).unwrap();
    let mut app = app(&["hearth", "hourglass"], &config).saving_to(path.clone());
    let area = Rect::new(0, 0, 100, 30);
    app.tick(area);

    for (press, expected) in [
        (App::faster as fn(&mut App), "work 1/4 · 26:00 left"),
        (App::slower, "work 1/4 · 25:00 left"),
    ] {
        // When:
        press(&mut app);

        // Then:
        let mut buffer = Buffer::empty(area);
        app.render(area, &mut buffer);
        let shown = (0..area.height).any(|y| {
            let row: String = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
            row.contains(expected)
        });
        assert!(shown, "no {expected:?} on screen");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
}

/// Given: files whose `[typing]` table sets `shortest` to the whole 0, the
/// whole 1 and 0.25, and a file with a key hearth does not know.
/// When: each loads.
/// Then: the first three load, and the last fails with a message that
/// lists `typing` among the settings.
///
/// Why it matters: TOML reads `0` and `1` as whole numbers, so a share
/// read only as a float refuses the two ends of its own range.
#[test]
fn the_typing_table_takes_a_share_from_0_to_1() {
    for (name, text) in [
        ("fill-0", "[typing]\nshortest = 0\n"),
        ("fill-1", "[typing]\nshortest = 1\n"),
        ("fill-quarter", "[typing]\nshortest = 0.25\n"),
    ] {
        let path = config_file(name, Some(text));
        assert!(Config::load(&path).is_ok(), "{name}");
    }
    let path = config_file("fill-list", Some("speeds = 1\n"));
    let error = Config::load(&path).unwrap_err();
    assert!(error.contains("typing"), "{error}");
}

/// A save goes through when a crash left the temp file of an earlier save.
/// Given: a config file, and beside it a temp file at the name this process
/// saves through.
/// When: the volume is saved.
/// Then: the save succeeds and the file holds the volume.
///
/// Why it matters: a process id comes back after a reboot, and a temp file
/// that blocks every save from it loses each change the user makes.
#[test]
fn a_stale_temp_file_does_not_block_a_save() {
    // Given:
    let path = config_file("stale-temp", Some("theme = \"dracula\"\n"));
    let folder = path.parent().unwrap().canonicalize().unwrap();
    let stale = folder.join(format!(".config.toml.{}.tmp", std::process::id()));
    fs::write(&stale, "half a save\n").unwrap();

    // When:
    let saved = hearth::config::save_volume(&path, Volume::from_percent(40).unwrap());

    // Then:
    assert!(saved.is_ok(), "{saved:?}");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("volume = 40"), "{text}");
    assert!(text.contains("theme = \"dracula\""), "{text}");
}

fn rows_of(app: &App, area: Rect) -> Vec<String> {
    let mut buffer = Buffer::empty(area);
    app.render(area, &mut buffer);
    (0..area.height)
        .map(|y| {
            let row: String = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
            row.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect()
}

fn shows(app: &App, area: Rect, text: &str) -> bool {
    rows_of(app, area).iter().any(|row| row.contains(text))
}

/// The lengths editor saves all three lengths, keeps the file's comments,
/// and the next phase and the next start take them.
/// Given: hearth on the hourglass, saving to a file whose `[hourglass]`
/// table sets work to 25 with comments around it.
/// When: `e` opens the editor, work goes up a minute, the break up two and
/// the long break down one, and Enter saves.
/// Then: the editor first marks work at 25 min. After the save it is gone,
/// the notice reads "lengths 26/7/14 min", the file keeps its comments and
/// reads back 26/7/14 min, the running round still has 25:00 left, and the
/// editor opens again on work at 26 min. The next phase is a break of 7:00,
/// and hearth started again from the file runs a work round of 26:00.
///
/// Why it matters: a length set in the editor that the file loses, or that
/// the next round does not take, is a preference the user set for nothing.
#[test]
fn the_editor_saves_the_lengths_and_keeps_the_comments() {
    // Given:
    let text = "# my settings\n[hourglass]\n# rounds\nwork = 25 # focus\n";
    let path = config_file("lengths-editor", Some(text));
    let config = Config::load(&path).unwrap();
    let mut app = app(&["hearth", "hourglass"], &config).saving_to(path.clone());
    let area = Rect::new(0, 0, 100, 30);
    app.tick(area);

    // When:
    app.edit_lengths();

    // Then:
    assert!(
        shows(&app, area, "› work 25 min"),
        "{:#?}",
        rows_of(&app, area)
    );

    // When:
    app.lengthen();
    app.next_length();
    app.lengthen();
    app.lengthen();
    app.next_length();
    app.shorten();
    app.save_lengths();
    app.tick(area);

    // Then:
    assert!(!shows(&app, area, "› "), "{:#?}", rows_of(&app, area));
    assert!(shows(&app, area, "lengths 26/7/14 min"));
    let saved = fs::read_to_string(&path).unwrap();
    for kept in ["# my settings", "# rounds", "work = 26 # focus"] {
        assert!(saved.contains(kept), "no {kept:?} in {saved:?}");
    }
    let reloaded = Config::load(&path).unwrap();
    assert_eq!(reloaded.hourglass.to_string(), "26/7/14 min");
    assert!(shows(&app, area, "work 1/4 · 25:00 left"));

    // When:
    app.edit_lengths();

    // Then:
    assert!(
        shows(&app, area, "› work 26 min"),
        "{:#?}",
        rows_of(&app, area)
    );

    // When:
    app.cancel_lengths();
    app.next_phase();
    app.tick(area);

    // Then:
    assert!(shows(&app, area, "break 1/4 · 7:00 left"));

    // When:
    let mut again = self::app(&["hearth", "hourglass"], &reloaded);
    again.tick(area);

    // Then:
    assert!(shows(&again, area, "work 1/4 · 26:00 left"));
}

/// Esc leaves the lengths editor and saves nothing.
/// Given: hearth on the hourglass, saving to a file that holds a comment.
/// When: `e` opens the editor, work goes up a minute, and Esc leaves it,
/// then `e` opens it again.
/// Then: after Esc the editor is gone, the picker is not open, and the file
/// is as it was. The editor opens again on work at 25 min.
///
/// Why it matters: a change the user backed out of that still reaches the
/// file, or the next open, sets a length they did not choose.
#[test]
fn esc_leaves_the_editor_and_saves_nothing() {
    // Given:
    let text = "# my settings\n";
    let path = config_file("lengths-cancel", Some(text));
    let config = Config::load(&path).unwrap();
    let mut app = app(&["hearth", "hourglass"], &config).saving_to(path.clone());
    let area = Rect::new(0, 0, 100, 30);
    app.tick(area);

    // When:
    app.edit_lengths();
    app.lengthen();
    app.cancel_lengths();

    // Then:
    assert!(!shows(&app, area, "› "), "{:#?}", rows_of(&app, area));
    assert!(!app.is_picking());
    assert_eq!(fs::read_to_string(&path).unwrap(), text);

    // When:
    app.edit_lengths();

    // Then:
    assert!(
        shows(&app, area, "› work 25 min"),
        "{:#?}",
        rows_of(&app, area)
    );
}

/// The weather table sets the location, and the two flags win over it.
/// Given: a file whose `[weather]` holds Oslo, and one with whole degrees.
/// When: hearth reads each with no flags, and the first again with
/// `--latitude` and `--longitude`.
/// Then: the location is the file's place, then the flags' place.
///
/// Why it matters: the flags let a user look at another place for one run
/// without editing the file.
#[test]
fn the_weather_table_sets_the_location_and_the_flags_win() {
    // Given:
    let oslo = Config::load(&config_file(
        "weather-oslo",
        Some("[weather]\nlatitude = 59.91\nlongitude = 10.75\n"),
    ))
    .unwrap();
    let whole = Config::load(&config_file(
        "weather-whole",
        Some("[weather]\nlatitude = 60\nlongitude = -10\n"),
    ))
    .unwrap();
    let plain = Cli::try_parse_from(["hearth"]).unwrap();
    let flagged =
        Cli::try_parse_from(["hearth", "--latitude", "-33.87", "--longitude", "-70.65"]).unwrap();

    // Then:
    assert_eq!(
        plain.location(&oslo),
        Some(Location::new(59.91, 10.75).unwrap())
    );
    assert_eq!(
        plain.location(&whole),
        Some(Location::new(60.0, -10.0).unwrap())
    );
    assert_eq!(
        flagged.location(&oslo),
        Some(Location::new(-33.87, -70.65).unwrap())
    );
    assert_eq!(plain.location(&Config::default()), None);
}

/// `w` switches the weather scene between its sky and its emblem, and
/// saves the view.
/// Given: a file with comments whose `[weather]` sets the sky view, read by
/// a weather scene, and a fire whose file sets only the theme.
/// When: `w` is pressed in the weather scene twice, and then in the fire.
/// Then: the notice names the emblem and then the sky. The file holds each
/// view in turn and keeps its comments. In the fire the file stays as it
/// was.
///
/// Why it matters: the view is a choice a user makes once, so it must hold
/// the next run, and a key meant for one scene must not save in another.
#[test]
fn w_switches_the_weather_view_and_saves_it() {
    // Given:
    let path = config_file(
        "view",
        Some("# my settings\n[weather]\n# how it looks\nview = \"sky\"\n"),
    );
    let config = Config::load(&path).unwrap();
    assert_eq!(config.view, View::Sky);
    let mut weather = app(&["hearth", "weather"], &config).saving_to(path.clone());

    // When:
    weather.switch_view();

    // Then:
    assert!(header(&weather).contains("emblem"), "{}", header(&weather));
    assert_eq!(Config::load(&path).unwrap().view, View::Emblem);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(
        saved.contains("# my settings") && saved.contains("# how it looks"),
        "{saved}"
    );

    // When:
    weather.switch_view();

    // Then:
    assert!(header(&weather).contains("sky"), "{}", header(&weather));
    assert_eq!(Config::load(&path).unwrap().view, View::Sky);

    // Given:
    let fire_path = config_file("view-fire", Some("theme = \"rose-pine\"\n"));
    let mut fire = app(&["hearth", "fire"], &Config::default()).saving_to(fire_path.clone());

    // When:
    fire.switch_view();

    // Then:
    assert_eq!(
        fs::read_to_string(&fire_path).unwrap(),
        "theme = \"rose-pine\"\n"
    );
}

/// A bad weather table stops startup with a message that names the key.
/// Given: a latitude out of range, a longitude that is a word, a latitude
/// with no longitude, a key that is no setting, and a view hearth does not
/// have.
/// When: hearth reads each file.
/// Then: each is refused with a message that names the key and its rule.
///
/// Why it matters: a location read half or not at all shows the weather of
/// another place, or none, with no hint why.
#[test]
fn a_bad_weather_table_names_the_key() {
    for (name, text, expected) in [
        (
            "range",
            "[weather]\nlatitude = 91\nlongitude = 10\n",
            "weather.latitude must be from -90 to 90",
        ),
        (
            "word",
            "[weather]\nlatitude = 59.91\nlongitude = \"east\"\n",
            "weather.longitude must be a number",
        ),
        (
            "half",
            "[weather]\nlatitude = 59.91\n",
            "weather needs both latitude and longitude",
        ),
        (
            "other",
            "[weather]\nplace = \"Oslo\"\n",
            "weather.place is not a setting",
        ),
        (
            "view",
            "[weather]\nview = \"map\"\n",
            "weather.view must be sky or emblem",
        ),
    ] {
        // When:
        let refused =
            Config::load(&config_file(&format!("weather-{name}"), Some(text))).unwrap_err();

        // Then:
        assert!(refused.contains(expected), "{name}: {refused}");
    }
}

/// A listener in place of Open-Meteo that answers nothing, and the first
/// request line it reads.
fn listen() -> (&'static str, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, requests) = mpsc::channel();
    thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let mut line = String::new();
        let _ = BufReader::new(stream).read_line(&mut line);
        let _ = sender.send(line.trim_end().to_string());
    });
    (Box::leak(base.into_boxed_str()), requests)
}

fn type_in_location(app: &mut App, text: &str) {
    for letter in text.chars() {
        app.type_in_location(letter);
    }
}

/// A weather with no place asks for one, and Enter saves it to the file and
/// reads the weather there.
/// Given: a file with comments whose `[weather]` sets only the emblem view,
/// and a listener in place of Open-Meteo.
/// When: hearth starts the weather, the latitude 59.91 and the longitude
/// 10.75 are typed, and Enter saves them. Then `e` opens the box again.
/// Then: the box asks for the latitude first and says where the place goes.
/// After Enter the box is gone, the file keeps its comments and its view and
/// reads back Oslo, and the listener gets a request for Oslo. The box opens
/// again on the saved latitude.
///
/// Why it matters: a place that the file loses is asked for on every run,
/// and a place that does not reach the request shows no weather at all.
#[test]
fn a_weather_with_no_place_asks_for_one_and_saves_it() {
    // Given:
    let text = "# my settings\n[weather]\n# how it looks\nview = \"emblem\"\n";
    let path = config_file("location", Some(text));
    let config = Config::load(&path).unwrap();
    let (base, requests) = listen();
    let area = Rect::new(0, 0, 100, 30);

    // When:
    let mut app = app(&["hearth", "weather"], &config)
        .saving_to(path.clone())
        .reading_weather_from(base);
    app.tick(area);

    // Then:
    assert!(
        shows(&app, area, "› latitude"),
        "{:#?}",
        rows_of(&app, area)
    );
    assert!(shows(&app, area, "sent to Open-Meteo to read the"));

    // When:
    type_in_location(&mut app, "59.91");
    app.next_location_field();
    type_in_location(&mut app, "10.75");
    app.save_location();
    app.tick(area);

    // Then:
    assert!(!shows(&app, area, "› "), "{:#?}", rows_of(&app, area));
    let saved = fs::read_to_string(&path).unwrap();
    for kept in ["# my settings", "# how it looks", "view = \"emblem\""] {
        assert!(saved.contains(kept), "no {kept:?} in {saved:?}");
    }
    let reloaded = Config::load(&path).unwrap();
    assert_eq!(
        reloaded.location,
        Some(Location::new(59.91, 10.75).unwrap())
    );
    assert_eq!(reloaded.view, View::Emblem);
    let request = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        request.contains("latitude=59.91&longitude=10.75"),
        "{request}"
    );

    // When:
    app.edit_location();

    // Then:
    assert!(
        shows(&app, area, "› latitude 59.91"),
        "{:#?}",
        rows_of(&app, area)
    );
}

/// Two settings saved at the same time survive with the file's original access mode.
/// Given: a private config shared by two Hearth sessions.
/// When: each saves a different setting at the same time.
/// Then: a fresh load sees both settings and the file stays private.
/// Why it matters: replacing a config can discard another session's edit or expose its contents.
#[test]
fn concurrent_saves_keep_both_settings_and_the_file_mode() {
    // Given:
    let path = config_file("shared", Some(&"# settings\n".repeat(4000)));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let start = std::sync::Barrier::new(2);

    // When:
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            hearth::config::save_theme(&path, "dracula").unwrap();
        });
        start.wait();
        hearth::config::save_sound(&path, false).unwrap();
    });

    // Then:
    let saved = Config::load(&path).unwrap();
    assert_eq!(saved.theme, theme::position("dracula"));
    assert_eq!(saved.sound, Some(false));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

/// macOS access rules survive a preference save.
/// Given: a config with an explicit access rule.
/// When: the theme changes.
/// Then: the replacement has the same access rule, owner, and group.
/// Why it matters: the config can hold a private repository and the user's location.
#[cfg(target_os = "macos")]
#[test]
fn saving_preserves_the_macos_access_rules() {
    // Given:
    let path = config_file("access-rules", Some("sound = false\n"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(
        Command::new("/bin/chmod")
            .args(["+a", "group:everyone deny execute"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let acl = || {
        let out = Command::new("/bin/ls")
            .arg("-len")
            .arg(&path)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let before = acl();
    assert!(before.contains("deny execute"), "{before}");
    let previous = fs::metadata(&path).unwrap();

    // When:
    hearth::config::save_theme(&path, "dracula").unwrap();

    // Then:
    assert_eq!(acl(), before);
    let current = fs::metadata(&path).unwrap();
    assert_eq!(
        Config::load(&path).unwrap().theme,
        theme::position("dracula")
    );
    assert_eq!(current.mode(), previous.mode());
    assert_eq!(
        (current.uid(), current.gid()),
        (previous.uid(), previous.gid())
    );
}
