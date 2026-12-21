//! What hearth reads from a repository: the source files the typing scene
//! types, from the crate's own tree, a checkout on disk, or a clone kept in
//! a cache, and where the river scene reads its history from.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::fmt::Write;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process, test_kill_process};
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;

use unicode_width::UnicodeWidthChar;

use crate::{config, history};

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// Files over this size are skipped. A generated file or a vendored blob
/// is not worth typing.
pub const SIZE_CAP: usize = 64 * 1024;

const TAB: &str = "    ";

#[derive(Debug, Clone)]
pub struct SourceFile {
    pub path: String,
    pub text: String,
    pub(crate) longest: OnceLock<usize>,
}

#[derive(Debug, Default)]
pub struct Corpus {
    files: Vec<SourceFile>,
    /// The repository whose history the river reads. Only the river reads
    /// it, so no other scene runs git for it.
    history_root: Option<PathBuf>,
}

impl Corpus {
    pub fn embedded() -> Self {
        Self::from_files(
            EMBEDDED
                .iter()
                .map(|(path, text)| ((*path).to_string(), (*text).to_string())),
        )
    }

    /// Every line of every file is made safe to type: tabs become spaces
    /// and any glyph that is not one cell wide is dropped. A file with no
    /// text left is dropped too.
    pub fn from_files(files: impl IntoIterator<Item = (String, String)>) -> Self {
        let files = files
            .into_iter()
            .filter_map(|(path, text)| {
                let text = normalised(&text);
                (!text.trim().is_empty()).then(|| SourceFile {
                    path: normalised(&path),
                    longest: OnceLock::new(),
                    text,
                })
            })
            .collect();
        Self {
            files,
            history_root: None,
        }
    }

    pub fn with_history_root(self, root: PathBuf) -> Self {
        Self {
            history_root: Some(root),
            ..self
        }
    }

    /// The tracked text files of a checkout. Only `git ls-files` decides
    /// what is read, so an ignored or untracked file is never opened. The
    /// metadata is read without following links, so a tracked symlink in a
    /// cloned repository cannot point the scene at a file on this machine,
    /// and a file over the cap is never read into memory.
    pub fn from_checkout(root: &Path) -> io::Result<Self> {
        let listing = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["ls-files", "-z"])
            .output()
            .map_err(|e| io::Error::new(e.kind(), format!("cannot run git: {e}")))?;
        if !listing.status.success() {
            return Err(io::Error::other(format!(
                "{} is not a git checkout",
                root.display()
            )));
        }
        let directory = fs::File::open(root)?;
        let mut files = Vec::new();
        for path in listing.stdout.split(|&byte| byte == 0) {
            let Ok(path) = std::str::from_utf8(path) else {
                continue;
            };
            if path.is_empty() {
                continue;
            }
            let Ok(file) = crate::source_file::open(&directory, Path::new(path)) else {
                continue;
            };
            let Ok(meta) = file.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() > SIZE_CAP as u64 {
                continue;
            }
            let mut bytes = Vec::new();
            if file
                .take(SIZE_CAP as u64 + 1)
                .read_to_end(&mut bytes)
                .is_err()
                || bytes.len() > SIZE_CAP
                || bytes.contains(&0)
            {
                continue;
            }
            if let Ok(text) = String::from_utf8(bytes) {
                files.push((path.to_string(), text));
            }
        }
        Ok(Self::from_files(files).with_history_root(root.to_path_buf()))
    }

    /// Clones `address` into the cache on the first call, and reads the
    /// cached checkout on every call after, so a run with no network still
    /// starts. The clone holds as much history as the river reads.
    pub fn cloned(address: &str, cache: &Path) -> io::Result<Self> {
        Self::clone_into_cache(address, cache, None)
    }

    fn clone_into_cache(
        address: &str,
        cache: &Path,
        hidden: Option<&HiddenGit>,
    ) -> io::Result<Self> {
        if address.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "repo must not be empty",
            ));
        }
        let checkout = cache_path(address, cache);
        if has_origin(&checkout, address)? {
            return Self::from_checkout(&checkout);
        }
        let mut directory = fs::DirBuilder::new();
        #[cfg(unix)]
        directory.mode(0o700);
        directory.recursive(true).create(cache)?;

        // A separate lock keeps its inode across publication of the checkout.
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(checkout.with_extension("lock"))?;
        lock.lock()?;
        if !has_origin(&checkout, address)? {
            if checkout.try_exists()? {
                return Err(io::Error::other(
                    "cached checkout does not match the requested repository",
                ));
            }
            if let Some(previous) = address_named_checkout(address, cache)
                && has_origin(&previous, address)?
            {
                fs::rename(previous, &checkout)?;
            } else {
                if hidden.is_none() {
                    eprintln!("hearth: fetching repository");
                }
                remove_killed_stages(cache);
                fetch(address, cache, &checkout, hidden)?;
            }
        }
        drop(lock);
        Self::from_checkout(&checkout)
    }

    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn history_root(&self) -> Option<&Path> {
        self.history_root.as_deref()
    }
}

/// The complete address identifies a checkout without appearing in its name.
fn cache_path(address: &str, cache: &Path) -> PathBuf {
    let mut key = String::with_capacity(64);
    for byte in Sha256::digest(origin_address(address).as_encoded_bytes()) {
        let _ = write!(key, "{byte:02x}");
    }
    cache.join(key)
}

/// Git stores local clone paths relative to its working directory as absolute paths.
fn origin_address(address: &str) -> Cow<'_, OsStr> {
    if !address.contains(':')
        && Path::new(address).is_relative()
        && let Ok(here) = std::env::current_dir()
    {
        Cow::Owned(here.join(address).into_os_string())
    } else {
        Cow::Borrowed(OsStr::new(address))
    }
}

/// Earlier releases used the address as a directory name. Only a single
/// ordinary component can refer to a checkout inside the cache.
fn address_named_checkout(address: &str, cache: &Path) -> Option<PathBuf> {
    let key: String = address
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    (key.len() <= 255 && !matches!(key.as_str(), "" | "." | "..")).then(|| cache.join(key))
}

fn has_origin(checkout: &Path, address: &str) -> io::Result<bool> {
    for dir in [checkout.to_owned(), checkout.join(".git")] {
        match fs::symlink_metadata(dir) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    let origin = Command::new("git")
        .args(["config", "--no-includes", "--file"])
        .arg(checkout.join(".git/config"))
        .args(["--null", "--get-all", "remote.origin.url"])
        .output()?;
    Ok(origin.status.success()
        && origin.stdout.strip_suffix(&[0]) == Some(origin_address(address).as_encoded_bytes()))
}

/// A stage of a live process stays, because the lock covers one checkout
/// and not the cache.
fn remove_killed_stages(cache: &Path) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix(".fetch-"))
            .and_then(|rest| rest.split_once('-'))
            .and_then(|(pid, _)| pid.parse().ok())
            .and_then(Pid::from_raw)
        else {
            continue;
        };
        if test_kill_process(pid) == Err(Errno::SRCH) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn fetch(
    address: &str,
    cache: &Path,
    checkout: &Path,
    hidden: Option<&HiddenGit>,
) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stage = loop {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = cache.join(format!(".fetch-{}-{serial}", std::process::id()));
        let mut directory = fs::DirBuilder::new();
        #[cfg(unix)]
        directory.mode(0o700);
        match directory.create(&path) {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    };
    // Git's diagnostics can include the credentials from the address.
    let mut git = Command::new("git");
    git.args([
        "clone",
        "--quiet",
        "--depth",
        &history::DEPTH.to_string(),
        "--",
        address,
    ])
    .arg(&stage)
    .stderr(Stdio::null());
    let finished = match hidden {
        Some(hidden) => hidden.run(&mut git, &stage),
        None => git.status(),
    };
    let result = finished.and_then(|status| {
        if status.success() {
            fs::rename(&stage, checkout)
        } else {
            Err(io::Error::other("cannot clone repository"))
        }
    });
    if result.is_err() {
        // A leftover stage costs disk space only. The clone error says what went wrong.
        let _ = fs::remove_dir_all(stage);
    }
    result
}

fn normalised(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for glyph in text.chars() {
        match glyph {
            '\n' => out.push('\n'),
            '\t' => out.push_str(TAB),
            glyph if glyph.width() == Some(1) => out.push(glyph),
            _ => {}
        }
    }
    out
}

pub(crate) fn read_repository(repo: &str) -> io::Result<Corpus> {
    read_from(repo, None)
}

fn read_from(repo: &str, hidden: Option<&HiddenGit>) -> io::Result<Corpus> {
    let path = Path::new(repo);
    if path.is_dir() {
        return Corpus::from_checkout(path);
    }
    if path.is_absolute() || path.starts_with(".") || path.starts_with("..") {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("local checkout is not a directory: {repo}"),
        ));
    }
    let address = clone_address(repo);
    let cache = config::xdg_dir("XDG_CACHE_HOME", ".cache").ok_or_else(|| {
        io::Error::other("a remote repository needs an absolute XDG_CACHE_HOME or HOME")
    })?;
    Corpus::clone_into_cache(&address, &cache, hidden)
}

/// Reads `repo` on a thread of its own, behind the screen. The guard stops
/// a clone that still runs when it drops.
pub(crate) fn read_behind_screen(
    repo: String,
) -> io::Result<(JoinHandle<io::Result<Corpus>>, StopOnDrop)> {
    let hidden = Arc::new(HiddenGit::default());
    let guard = StopOnDrop(Arc::clone(&hidden));
    let worker = thread::Builder::new()
        .name("repository".into())
        .spawn(move || read_from(&repo, Some(&hidden)))?;
    Ok((worker, guard))
}

pub(crate) struct StopOnDrop(Arc<HiddenGit>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// A `git clone` that runs while hearth holds the terminal.
#[derive(Default)]
struct HiddenGit(Mutex<Run>);

#[derive(Default)]
struct Run {
    stopped: bool,
    /// The clone, and the folder it fills.
    clone: Option<(Child, PathBuf)>,
}

impl HiddenGit {
    fn lock(&self) -> MutexGuard<'_, Run> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Polls, because a wait would hold the child that `stop` has to reach.
    fn run(&self, git: &mut Command, stage: &Path) -> io::Result<ExitStatus> {
        const POLL: Duration = Duration::from_millis(20);
        let stopped = || io::Error::other("the clone was stopped");
        // ssh opens the terminal itself, whatever its stdin is. It asks a
        // program when told to, and `false` answers nothing.
        git.env("GIT_TERMINAL_PROMPT", "0")
            .env("SSH_ASKPASS", "false")
            .env("SSH_ASKPASS_REQUIRE", "force")
            .stdin(Stdio::null());
        let mut run = self.lock();
        if run.stopped {
            return Err(stopped());
        }
        run.clone = Some((git.spawn()?, stage.to_path_buf()));
        drop(run);
        loop {
            let mut run = self.lock();
            let (child, _) = run.clone.as_mut().ok_or_else(stopped)?;
            if let Some(status) = child.try_wait()? {
                run.clone = None;
                return Ok(status);
            }
            drop(run);
            thread::sleep(POLL);
        }
    }

    /// Ends git with a signal it can catch, so it ends its helpers too.
    fn stop(&self) {
        let mut run = self.lock();
        run.stopped = true;
        if let Some((mut child, stage)) = run.clone.take() {
            let _ = kill_process(Pid::from_child(&child), Signal::TERM);
            let _ = child.wait();
            let _ = fs::remove_dir_all(stage);
        }
    }
}

/// `owner/name` means GitHub. Anything with a scheme or an `@` is used as
/// given.
fn clone_address(repo: &str) -> String {
    let bare = !repo.contains("://") && !repo.contains('@');
    let two_parts = repo.split('/').filter(|part| !part.is_empty()).count() == 2;
    if bare && two_parts {
        format!("https://github.com/{}.git", repo.trim_matches('/'))
    } else {
        repo.to_string()
    }
}
