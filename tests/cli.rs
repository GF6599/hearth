#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod repo;

use hearth::scene::{ALL, SceneKind};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::num::NonZero;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use clap::Parser;
use hearth::cli::Cli;
use hearth::config::Config;
use ratatui::{buffer::Buffer, layout::Rect};
use repo::repository;

/// A folder for `XDG_CONFIG_HOME` that holds `config` as hearth's file, or
/// no file at all, so a run never reads the config of the machine it runs on.
fn config_home(name: &str, config: Option<&str>) -> PathBuf {
    let home =
        std::env::temp_dir().join(format!("hearth-cli-{}-{name}-config", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(home.join("hearth")).unwrap();
    if let Some(config) = config {
        fs::write(home.join("hearth").join("config.toml"), config).unwrap();
    }
    home
}

fn run(args: &[&str], home: &Path) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_hearth"))
        .args(args)
        .env("XDG_CONFIG_HOME", home)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(home);
    (
        output.status.code().unwrap(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_typing(repo: &Path) -> (i32, String) {
    let name = repo.file_name().unwrap().to_string_lossy().into_owned();
    let result = run(
        &["typing", "--repo", &repo.to_string_lossy()],
        &config_home(&name, None),
    );
    let _ = fs::remove_dir_all(repo);
    result
}

/// Given: a config file whose fire speed is a word, and one whose scene is
/// no scene.
/// When: hearth starts with each, with no terminal.
/// Then: each exits 1 with a message that names the file and the key.
///
/// Why it matters: a bad value read as the default leaves the user
/// wondering why the file does nothing.
#[test]
fn a_bad_config_file_stops_startup_and_names_the_key() {
    for (name, config, key) in [
        ("word", "[speed]\nfire = \"fast\"\n", "speed.fire"),
        ("scene", "scene = \"nope\"\n", "scene"),
    ] {
        // Given:
        let home = config_home(name, Some(config));
        let file = home.join("hearth").join("config.toml");

        // When:
        let (code, stderr) = run(&["fire"], &home);

        // Then:
        assert_eq!(code, 1, "{name}");
        assert!(stderr.contains(&file.display().to_string()), "{stderr}");
        assert!(stderr.contains(key), "{stderr}");
    }
}

/// Given: a config file whose repo is a repository with no function.
/// When: hearth starts the typing scene with no `--repo`.
/// Then: it refuses that repository, so the file chose it.
#[test]
fn the_config_file_chooses_the_repository() {
    let repo = repository("configured", &[("README.md", "# Title\n")]);
    let config = format!("repo = {:?}\n", repo.display().to_string());
    let (code, stderr) = run(&["typing"], &config_home("configured", Some(&config)));
    let _ = fs::remove_dir_all(&repo);
    assert_eq!(code, 1);
    assert!(stderr.contains("no function"), "{stderr}");
}

/// Given: a repository whose only file is Markdown, and one with a Rust
/// function.
/// When: hearth starts the typing scene on each, with no terminal.
/// Then: the Markdown one exits 1 with a message that says there is no
/// function, and the Rust one gets past that check.
///
/// Why it matters: a scene with nothing to type shows an empty screen
/// forever, with no word on why.
#[test]
fn a_repository_with_no_function_is_refused_at_startup() {
    // Given, when:
    let (code, stderr) = run_typing(&repository(
        "prose",
        &[("README.md", "# Title\n\nSome text.\n")],
    ));

    // Then:
    assert_eq!(code, 1);
    assert!(stderr.contains("no function"), "{stderr}");
    let (_, stderr) = run_typing(&repository("code", &[("main.rs", "fn main() {}\n")]));
    assert!(!stderr.contains("no function"), "{stderr}");
}

/// Given: a bad config file in the temp folder, where any user on the
/// machine can put one.
/// When: hearth starts fire with `XDG_CONFIG_HOME` on that folder, and
/// again with no `HOME` and no `XDG_CONFIG_HOME`.
/// Then: the first start refuses the file, and the second does not read it.
///
/// Why it matters: a config read from a shared folder lets another user
/// choose the repository hearth runs git in, and a symlink planted there
/// sends a save over a file of their choosing.
#[test]
fn no_home_folder_means_no_config_file() {
    // Given:
    let temp = std::env::temp_dir().join(format!("hearth-cli-{}-tmpdir", std::process::id()));
    let _ = fs::remove_dir_all(&temp);
    fs::create_dir_all(temp.join("hearth")).unwrap();
    fs::write(
        temp.join("hearth").join("config.toml"),
        "scene = \"nope\"\n",
    )
    .unwrap();

    fs::create_dir_all(temp.join(".config/hearth")).unwrap();
    fs::copy(
        temp.join("hearth/config.toml"),
        temp.join(".config/hearth/config.toml"),
    )
    .unwrap();
    let fire = |xdg: Option<&Path>, home: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hearth"));
        command
            .arg("fire")
            .current_dir(&temp)
            .env_remove("HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env("TMPDIR", &temp);
        if let Some(xdg) = xdg {
            command.env("XDG_CONFIG_HOME", xdg);
        }
        if let Some(home) = home {
            command.env("HOME", home);
        }
        let output = command.output().unwrap();
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let refused = "scene must be";

    // When:
    let read = fire(Some(&temp), None);
    let unread = [
        fire(None, None),
        fire(None, Some("")),
        fire(Some(Path::new(".")), None),
    ];
    let _ = fs::remove_dir_all(&temp);

    // Then:
    assert!(read.contains(refused), "{read}");
    for message in unread {
        assert!(!message.contains(refused), "{message}");
    }
}

/// Runs `args` in a new pseudo terminal through `script`, so hearth opens
/// its screen when the test has no terminal. The util-linux `script` takes
/// the command as one shell line, and the BSD one on macOS as arguments.
fn in_terminal(args: &[&str]) -> Command {
    let mut script = Command::new("script");
    script.arg("-q");
    if cfg!(target_os = "linux") {
        let line: Vec<String> = args.iter().map(|arg| format!("'{arg}'")).collect();
        script.args(["-e", "-c", &line.join(" "), "/dev/null"]);
    } else {
        script.arg("/dev/null").args(args);
    }
    script
}

/// Only River asks Git for history.
/// Given: a terminal with a Git command that records each invocation.
/// When: each scene starts, displays a frame and quits.
/// Then: only River invokes Git.
/// Why it matters: an early terminal failure can hide a background read.
#[test]
fn no_scene_but_the_river_runs_git() {
    // Given:
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let git = root.join("git");
    fs::write(&git, "#!/bin/sh\necho run >> \"$CALLS\"\nexit 1\n").unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let inherited = std::env::var_os("PATH").unwrap();
    let search = std::env::join_paths(
        std::iter::once(root.to_path_buf()).chain(std::env::split_paths(&inherited)),
    )
    .unwrap();
    fs::create_dir(root.join("hearth")).unwrap();
    fs::write(root.join("hearth/config.toml"), "sound = false\n").unwrap();

    // When:
    for kind in std::iter::once(&SceneKind::River)
        .chain(ALL.iter().filter(|kind| **kind != SceneKind::River))
    {
        let calls = root.join(kind.name());
        let output = root.join("screen");
        let mut child = in_terminal(&[env!("CARGO_BIN_EXE_hearth"), kind.name(), "--seed", "7"])
            .current_dir(root)
            .env("PATH", &search)
            .env("CALLS", &calls)
            .env("XDG_CONFIG_HOME", root)
            .stdin(Stdio::piped())
            .stdout(fs::File::create(&output).unwrap())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut quiet = None;
        let mut runs = 0;
        loop {
            let current = fs::read_to_string(&calls).map_or(0, |s| s.lines().count());
            if runs != current {
                runs = current;
                quiet = None;
            }
            let end = b"\x1b[?2026l";
            if quiet.is_none()
                && (*kind != SceneKind::River || runs > 0)
                && fs::read(&output)
                    .unwrap()
                    .windows(end.len())
                    .any(|bytes| bytes == end)
            {
                quiet = Some(Instant::now());
            }
            if quiet.is_some_and(|since| since.elapsed() >= Duration::from_millis(200)) {
                break;
            }
            if Instant::now() >= deadline || child.try_wait().unwrap().is_some() {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{kind:?} did not start");
            }
            thread::sleep(Duration::from_millis(10));
        }
        child.stdin.take().unwrap().write_all(b"q").unwrap();
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{kind:?} did not quit");
            }
            thread::sleep(Duration::from_millis(10));
        }

        // Then:
        assert!(child.wait().unwrap().success(), "{kind:?}");
        assert_eq!(calls.exists(), *kind == SceneKind::River, "{kind:?}");
    }
}

/// Given: a config file that sets a theme, and a `git` first on the path
/// that counts its runs and finds no history.
/// When: River starts, then Shift-Tab opens City and a split previews River.
/// Then: each visible River reads the history once.
///
/// Why it matters: each river that is built reads the history with its
/// own `git log`, so a scene built twice at startup reads a large
/// repository twice.
#[test]
fn river_reads_its_history_once_at_startup_and_once_in_a_split() {
    // Quitting at the first run hides a second read that starts later.
    const SETTLE: Duration = Duration::from_millis(400);

    // Given:
    let home = config_home("once", Some("theme = \"rose-pine-moon\"\n"));
    let calls = home.join("calls");
    let bin = home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let git = bin.join("git");
    let counter = format!("#!/bin/sh\necho run >> '{}'\nexit 1\n", calls.display());
    fs::write(&git, counter).unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let search =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited)))
            .unwrap();
    let runs = || fs::read_to_string(&calls).map_or(0, |text| text.lines().count());

    // When:
    let mut hearth = in_terminal(&[env!("CARGO_BIN_EXE_hearth"), "river"])
        .current_dir(&home)
        .env("PATH", search)
        .env("XDG_CONFIG_HOME", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while runs() == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(SETTLE);
    let at_start = runs();
    hearth
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"\x1b[Zv")
        .unwrap();
    while runs() <= at_start && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(SETTLE);
    hearth.stdin.take().unwrap().write_all(b"q").unwrap();
    while hearth.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let quit = hearth.try_wait().unwrap().is_some();
    if !quit {
        hearth.kill().unwrap();
    }
    let count = runs();
    let _ = fs::remove_dir_all(&home);

    // Then:
    assert!(quit, "hearth did not quit on q");
    assert_eq!(at_start, 1);
    assert_eq!(count - at_start, 1, "history reads from the split");
}

/// Given: a latitude out of range on the command line, and a latitude with
/// no longitude.
/// When: hearth starts with each, with no terminal.
/// Then: each exits 2 with a message that names the flag at fault.
///
/// Why it matters: half a location or a wrong one would fetch the weather
/// of another place, or fail on every fetch.
#[test]
fn a_bad_location_flag_stops_startup_and_names_the_flag() {
    for (name, args, flag) in [
        (
            "range",
            &["--latitude", "91", "--longitude", "10"][..],
            "--latitude",
        ),
        ("half", &["--latitude", "59.91"][..], "--longitude"),
    ] {
        // When:
        let (code, stderr) = run(args, &config_home(name, None));

        // Then:
        assert_eq!(code, 2, "{name}: {stderr}");
        assert!(stderr.contains(flag), "{name}: {stderr}");
    }
}

/// Refuses an empty repository address before starting Git.
/// Given: a configuration with an empty repository.
/// When: Hearth starts.
/// Then: the error identifies the invalid setting and preserves the cached source.
/// Why it matters: an empty value cannot identify a cached checkout.
#[test]
fn an_empty_repository_reports_the_setting() {
    // Given:
    let home = config_home("empty-repo", Some("repo = \"\"\n"));

    let checkout = home.join("cache/hearth/offline");
    fs::create_dir_all(&checkout).unwrap();
    fs::write(checkout.join("source.rs"), "fn saved() {}").unwrap();

    // When:
    let output = Command::new(env!("CARGO_BIN_EXE_hearth"))
        .arg("typing")
        .env("XDG_CONFIG_HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .output()
        .unwrap();

    // Then:
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("repo must not be empty"));
    assert_eq!(
        fs::read_to_string(checkout.join("source.rs")).unwrap(),
        "fn saved() {}"
    );
    fs::remove_dir_all(home).unwrap();
}

/// Keeps the clone address private when Git cannot fetch a repository.
/// Given: a file URL with a private marker and no repository.
/// When: Hearth reports the failed fetch.
/// Then: the error names the operation and omits the address.
/// Why it matters: a clone URL can include credentials.
#[test]
fn a_failed_fetch_omits_the_address() {
    // Given:
    let home = config_home("failed-fetch", None);
    let address = format!("file://{}/private-address-marker", home.display());

    // When:
    let output = Command::new(env!("CARGO_BIN_EXE_hearth"))
        .args(["typing", "--repo", &address])
        .env("XDG_CONFIG_HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .output()
        .unwrap();

    // Then:
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(message.contains("cannot clone"), "{message}");
    assert!(!message.contains("private-address-marker"));
    fs::remove_dir_all(home).unwrap();
}

/// Opens the same repository from two simultaneous first runs.
/// Given: one empty cache and a repository with one document.
/// When: two instances request that repository and the remote then goes offline.
/// Then: both starts and an offline start read the document-only checkout.
/// Why it matters: a clone must not publish a partial checkout or remove another instance's work.
#[test]
fn concurrent_first_runs_publish_one_usable_checkout() {
    // Given:
    let home = config_home("concurrent-fetch", None);
    let origin = repository("concurrent-origin", &[("README.md", "a document\n")]);
    let address = format!("file://{}", origin.display());
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_hearth"))
            .args(["typing", "--repo", &address])
            .env("XDG_CONFIG_HOME", &home)
            .env("XDG_CACHE_HOME", home.join("cache"))
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };

    // When:
    let children = [start(), start()];
    let mut outputs = children
        .map(|child| child.wait_with_output().unwrap())
        .to_vec();
    fs::remove_dir_all(origin).unwrap();
    outputs.push(start().wait_with_output().unwrap());

    // Then:
    for output in outputs {
        let message = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1));
        assert!(message.contains("no function"), "{message}");
    }
    fs::remove_dir_all(home).unwrap();
}

/// Requires a user cache base to start a remote clone.
/// Given: an empty home variable and a relative XDG cache path.
/// When: the CLI requests a repository.
/// Then: startup names the missing cache location and leaves the launch folder alone.
/// Why it matters: a launch folder can be shared by several users.
#[test]
fn a_remote_without_a_user_cache_reports_the_missing_location() {
    // Given:
    let home = config_home("no-cache-base", None);

    // When:
    let output = Command::new(env!("CARGO_BIN_EXE_hearth"))
        .args(["typing", "--repo", "file:///no-such-hearth-remote"])
        .current_dir(&home)
        .env("HOME", "")
        .env("XDG_CONFIG_HOME", &home)
        .env("XDG_CACHE_HOME", "relative")
        .output()
        .unwrap();

    // Then:
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("XDG_CACHE_HOME"));
    assert!(!home.join("relative").exists());
    fs::remove_dir_all(home).unwrap();
}

/// Missing relative paths stay local even when shaped like GitHub shorthand.
/// Given: an explicit relative path with no checkout.
/// When: the CLI resolves it with remote protocols disabled.
/// Then: the diagnostic names the missing local checkout.
/// Why it matters: a mistyped path must not send a directory name to GitHub.
#[test]
fn missing_local_checkout_stays_local() {
    // Given:
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path();
    // When:
    let output = Command::new(env!("CARGO_BIN_EXE_hearth"))
        .args(["typing", "--repo", "./absent"])
        .current_dir(home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_CACHE_HOME", home)
        .env("GIT_ALLOW_PROTOCOL", "file")
        .output()
        .unwrap();
    // Then:
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("./absent"));
}

/// River opens a checkout with history and no functions.
/// Given: a committed Markdown file.
/// When: River starts without a terminal.
/// Then: the CLI reaches terminal setup.
/// Why it matters: River reads commits in documentation repositories.
#[test]
fn river_accepts_document_history() {
    // Given:
    let repo = repository("river-doc", &[("README.md", "Notes")]);
    // When:
    let (_, stderr) = run(
        &["river", "--repo", repo.to_str().unwrap()],
        &config_home("river-doc", None),
    );
    // Then:
    fs::remove_dir_all(repo).unwrap();
    assert!(stderr.contains("cannot open the terminal"), "{stderr}");
}

/// An unrelated scene starts without its configured checkout.
/// Given: a local checkout that no longer exists.
/// When: Fire starts without a terminal.
/// Then: startup reaches the terminal and Typing still diagnoses the checkout.
/// Why it matters: moving a checkout must not disable every scene.
#[test]
fn only_repository_scenes_require_the_checkout_at_startup() {
    // Given:
    let settings = Some("repo = \"./missing-hearth-checkout\"\n");

    // When:
    let (_, fire) = run(&["fire"], &config_home("independent", settings));
    let (_, typing) = run(&["typing"], &config_home("dependent", settings));

    // Then:
    assert!(fire.contains("cannot open the terminal"), "{fire}");
    assert!(typing.contains("missing-hearth-checkout"), "{typing}");
}

/// Switching to Typing opens the selected checkout.
/// Given: the picker starts before a checkout exists.
/// When: the checkout appears and the user selects Typing.
/// Then: the pane shows its function.
/// Why it matters: a delayed read must use the requested source.
#[test]
fn typing_reads_the_checkout_on_selection() {
    // Given:
    let dir = tempfile::tempdir().unwrap();
    let checkout = dir.path().join("source");
    let cli = Cli::parse_from(["hearth", "--repo", checkout.to_str().unwrap()]);
    let mut app = cli.start(&Config::default()).unwrap();
    let origin = repository("on-selection", &[("book.rs", "fn read_book() {}\n")]);
    fs::rename(origin, checkout).unwrap();

    // When:
    app.start_search();
    for c in "typing".chars() {
        app.type_in_search(c);
    }
    app.start_selected();
    let area = Rect::new(0, 0, 100, 30);
    let deadline = Instant::now() + Duration::from_secs(5);
    let shown = loop {
        app.tick(area);
        let mut buffer = Buffer::empty(area);
        app.render(area, &mut buffer);
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        if text.contains("read_book") || Instant::now() > deadline {
            break text;
        }
        thread::sleep(Duration::from_millis(5));
    };

    // Then:
    assert!(
        shown.contains("book.rs") && shown.contains("read_book"),
        "{shown}"
    );
}

/// Opens the picker on `repo` in a terminal of 100 by 30, and selects
/// Typing, so hearth clones `repo` behind its screen. A tool in `tools`
/// comes before the one on the path.
fn typing_from(repo: &str, home: &Path, tools: &Path, screen: &Path) -> Child {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let tools = std::iter::once(tools.to_path_buf());
    let search = std::env::join_paths(tools.chain(std::env::split_paths(&inherited))).unwrap();
    let sized = "stty rows 30 cols 100 && exec \"$0\" \"$@\"";
    let mut hearth = in_terminal(&[
        "sh",
        "-c",
        sized,
        env!("CARGO_BIN_EXE_hearth"),
        "--repo",
        repo,
    ])
    .current_dir(home)
    .env("XDG_CONFIG_HOME", home)
    .env("XDG_CACHE_HOME", home)
    .env("PATH", search)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env_remove("GIT_SSH")
    .env_remove("GIT_SSH_COMMAND")
    .env_remove("SSH_ASKPASS_REQUIRE")
    .stdin(Stdio::piped())
    .stdout(fs::File::create(screen).unwrap())
    .spawn()
    .unwrap();
    // A key sent before hearth owns the terminal reads Enter as a newline.
    let end_of_frame = b"\x1b[?2026l";
    assert!(within_ten_seconds(|| {
        let shown = fs::read(screen).unwrap();
        shown
            .windows(end_of_frame.len())
            .any(|bytes| bytes == end_of_frame)
    }));
    let keys = hearth.stdin.as_mut().unwrap();
    keys.write_all(b"/typing\r").unwrap();
    hearth
}

/// Polls `done` until it holds or ten seconds pass, and says which.
fn within_ten_seconds(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        if Instant::now() > deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
    true
}

/// A quit stops the clone behind the screen and takes its files with it.
/// Given: a git server that accepts a connection and never answers.
/// When: hearth clones from it for Typing, and `q` quits hearth.
/// Then: git closes its connection, and the cache keeps no partial clone.
/// Why it matters: a clone that outlives hearth downloads a repository
/// nobody waits for and leaves it in the cache for good.
#[test]
fn a_quit_stops_the_clone_behind_the_screen() {
    // Given:
    let home = config_home("quit-clone", Some("sound = false\n"));
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let address = format!("git://{}/owner/name", server.local_addr().unwrap());

    // When:
    let mut hearth = typing_from(&address, &home, &home, &home.join("screen"));
    let mut connection = None;
    within_ten_seconds(|| {
        connection = server.accept().ok().map(|(stream, _)| stream);
        connection.is_some()
    });
    hearth.stdin.take().unwrap().write_all(b"q").unwrap();
    let quit = within_ten_seconds(|| hearth.try_wait().unwrap().is_some());
    let _ = hearth.kill();

    // Then:
    let mut connection = connection.expect("git never connected");
    assert!(quit, "hearth did not quit on q");
    connection.set_nonblocking(false).unwrap();
    connection
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let closed = connection.read_to_end(&mut Vec::new());
    assert!(closed.is_ok(), "git still runs: {closed:?}");
    let left: Vec<_> = fs::read_dir(home.join("hearth"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(".fetch-"))
        .collect();
    let _ = fs::remove_dir_all(&home);
    assert!(left.is_empty(), "{left:?}");
}

/// A clone behind the screen fails when ssh has a question.
/// Given: an ssh that asks on the terminal, unless `SSH_ASKPASS_REQUIRE`
/// sends its questions to a program.
/// When: hearth clones from an ssh address for Typing.
/// Then: the pane says the clone failed, and no question reaches the screen.
/// Why it matters: ssh opens the terminal itself, so its question lands on
/// the frame and takes the keys meant for hearth.
#[test]
fn a_clone_behind_the_screen_asks_nothing_on_the_terminal() {
    // Given:
    let home = config_home("ssh-clone", Some("sound = false\n"));
    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    let ssh = bin.join("ssh");
    let script = "#!/bin/sh\n[ \"$SSH_ASKPASS_REQUIRE\" = force ] || printf 'PASSPHRASE?' > /dev/tty\nexit 255\n";
    fs::write(&ssh, script).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    let address = "git@example.invalid:owner/name.git";

    // When:
    let raw = home.join("screen");
    let [rows, columns] = [30, 100].map(|cells| NonZero::new(cells).unwrap());
    let mut hearth = typing_from(address, &home, &bin, &raw);
    let mut shown = String::new();
    let failed = within_ten_seconds(|| {
        let mut terminal = vt100::Parser::new(rows, columns, 0);
        terminal.process(&fs::read(&raw).unwrap());
        shown = terminal.screen().contents();
        shown.contains("cannot clone repository")
    });
    hearth.stdin.take().unwrap().write_all(b"q").unwrap();
    let quit = within_ten_seconds(|| hearth.try_wait().unwrap().is_some());
    let _ = hearth.kill();
    let written = String::from_utf8_lossy(&fs::read(&raw).unwrap()).into_owned();
    let _ = fs::remove_dir_all(&home);

    // Then:
    assert!(failed, "{shown}");
    assert!(quit, "hearth did not quit on q");
    assert!(
        !written.contains("PASSPHRASE?"),
        "ssh asked on the terminal"
    );
}
