#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod repo;

use std::fs;
use std::path::PathBuf;

use hearth::corpus::{Corpus, SIZE_CAP};

use repo::{git, scratch};

/// A repository with one tracked text file, one tracked binary file, one
/// tracked file over the size cap, one tracked symlink to a file outside
/// the repository, and one untracked file.
fn repository(name: &str) -> PathBuf {
    let repo = scratch(name);
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("main.rs"), "fn main() {}\n").unwrap();
    fs::write(repo.join("blob.bin"), b"PK\x03\x04\x00\x00\x00\x08").unwrap();
    fs::write(repo.join("big.txt"), "x".repeat(SIZE_CAP + 1)).unwrap();
    let outside = scratch(&format!("{name}-outside")).join("secret.txt");
    fs::write(&outside, "a local secret\n").unwrap();
    std::os::unix::fs::symlink(&outside, repo.join("link.rs")).unwrap();
    git(&repo, &["add", "main.rs", "blob.bin", "big.txt", "link.rs"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    fs::write(repo.join("notes.txt"), "not tracked\n").unwrap();
    repo
}

/// Given: a checkout with a tracked text file, a tracked binary file, a
/// tracked file over the cap, a tracked symlink out of the repository, and
/// an untracked file.
/// When: the corpus is read from it.
/// Then: only the text file is in the corpus.
///
/// Why it matters: a binary file types as garbage, an untracked file is
/// where a secret lives, and a symlink in a cloned repository can point
/// at any file on this machine.
#[test]
fn a_checkout_yields_its_tracked_text_files_only() {
    // Given:
    let repo = repository("checkout");
    let module = repo.join("module");
    let moved = repo.join("moved");
    fs::create_dir(&module).unwrap();
    fs::write(module.join("nested.rs"), "fn nested() {}").unwrap();
    git(&repo, &["add", "module"]);
    fs::rename(&module, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &module).unwrap();

    // When:
    let corpus = Corpus::from_checkout(&repo).unwrap();

    // Then:
    let paths: Vec<&str> = corpus.files().iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["main.rs"]);
    assert_eq!(corpus.files()[0].text, "fn main() {}\n");
    let _ = fs::remove_dir_all(&repo);
}

/// Given: a repository standing in for a remote, and an empty cache.
/// When: the corpus is cloned once, the remote is deleted, and the corpus
/// is cloned again from the same address.
/// Then: the second read succeeds from the cache and holds the same file.
///
/// Why it matters: a screensaver with no network has to start on what it
/// fetched last time.
#[test]
fn a_second_clone_is_served_from_the_cache() {
    // Given:
    let remote = repository("remote");
    let cache = scratch("cache");
    let address = remote.to_str().unwrap().to_string();

    // When:
    let first = Corpus::cloned(&address, &cache).unwrap();
    fs::remove_dir_all(&remote).unwrap();
    let second = Corpus::cloned(&address, &cache).unwrap();

    // Then:
    let paths = |corpus: &Corpus| -> Vec<String> {
        corpus
            .files()
            .iter()
            .map(|file| file.path.clone())
            .collect()
    };
    assert_eq!(paths(&first), ["main.rs"]);
    assert_eq!(paths(&second), ["main.rs"]);
    assert_eq!(second.files()[0].text, first.files()[0].text);
    let _ = fs::remove_dir_all(&cache);
}

/// A clone removes the stage of a killed run and keeps the stage of a live one.
/// Given: a cache that holds a stage named for a process that has exited,
/// and a stage named for this process.
/// When: the corpus is cloned into that cache.
/// Then: the stage of the exited process is gone, and the other stays.
///
/// Why it matters: each stage that a killed run leaves holds a shallow clone,
/// and nothing else ever removes it from the cache.
#[test]
fn a_clone_removes_the_stage_of_a_killed_run_only() {
    // Given:
    let remote = repository("stage-remote");
    let cache = scratch("stage-cache");
    let mut exited = std::process::Command::new("true").spawn().unwrap();
    let dead = exited.id();
    exited.wait().unwrap();
    let killed = cache.join(format!(".fetch-{dead}-0"));
    let live = cache.join(format!(".fetch-{}-999999", std::process::id()));
    fs::create_dir_all(killed.join(".git")).unwrap();
    fs::create_dir_all(&live).unwrap();

    // When:
    Corpus::cloned(remote.to_str().unwrap(), &cache).unwrap();

    // Then:
    assert!(!killed.exists(), "the stage of the killed run stays");
    assert!(live.exists(), "the stage of a live run is gone");
    let _ = fs::remove_dir_all(&cache);
}

/// Given: a path that is not a repository.
/// When: the corpus is read from it.
/// Then: the error names the path.
#[test]
fn a_directory_without_a_repository_is_refused() {
    let dir = scratch("plain");
    let error = Corpus::from_checkout(&dir).unwrap_err();
    assert!(error.to_string().contains("plain"), "{error}");
    let _ = fs::remove_dir_all(&dir);
}

/// Keeps two repositories with similar addresses available offline.
/// Given: two file URLs whose separators differ.
/// When: Hearth fetches both and their remotes go offline.
/// Then: each cached checkout returns its own source.
/// Why it matters: displaying another repository's code breaks the selection.
#[test]
fn distinct_origins_remain_distinct_offline() {
    // Given:
    let home = scratch("origins");
    let first = home.join("team").join("sample_code");
    let second = home.join("team_sample").join("code");
    let cache = home.join("cache");
    for (root, name) in [(&first, "first.rs"), (&second, "second.rs")] {
        fs::create_dir_all(root).unwrap();
        git(root, &["init", "-q"]);
        fs::write(root.join(name), "fn sample() {}\n").unwrap();
        git(root, &["add", name]);
        git(root, &["commit", "-q", "-m", "source"]);
    }
    let origins = [
        format!("file://{}", first.display()),
        format!("file://{}", second.display()),
    ];

    // When:
    for origin in &origins {
        Corpus::cloned(origin, &cache).unwrap();
    }
    fs::remove_dir_all(first).unwrap();
    fs::remove_dir_all(second).unwrap();

    // Then:
    for (origin, name) in origins.iter().zip(["first.rs", "second.rs"]) {
        let corpus = Corpus::cloned(origin, &cache).unwrap();
        assert_eq!(corpus.files()[0].path, name);
        let cached = corpus
            .history_root()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        assert!(
            !cached.contains("sample"),
            "repository name appears in cache: {cached}"
        );
    }
    fs::remove_dir_all(home).unwrap();
}

/// Reads a verified checkout made by earlier versions without network access.
/// Given: a checkout with its original cache name and origin in git config.
/// When: only the cached checkout remains.
/// Then: the matching address still opens its source.
/// Why it matters: an offline user may have no other copy.
#[test]
fn a_matching_cached_origin_opens_offline() {
    // Given:
    let cache = scratch("offline");
    let address = "file:///hearth-offline-fixture/remote.git";
    let checkout = cache.join("file____hearth-offline-fixture_remote");
    fs::create_dir(&checkout).unwrap();
    git(&checkout, &["init", "-q"]);
    git(&checkout, &["remote", "add", "origin", address]);
    fs::write(checkout.join("offline.rs"), "fn offline() {}\n").unwrap();
    git(&checkout, &["add", "offline.rs"]);

    // When:
    let corpus = Corpus::cloned(address, &cache).unwrap();

    // Then:
    assert_eq!(corpus.files()[0].path, "offline.rs");
    fs::remove_dir_all(cache).unwrap();
}

/// Refuses a cached checkout whose configured origin changed.
/// Given: a populated cache whose checkout now names another remote.
/// When: Hearth opens the address it originally fetched.
/// Then: the operation fails and keeps the existing checkout.
/// Why it matters: a cache directory name alone cannot establish repository identity.
#[test]
fn a_changed_origin_is_refused_without_replacing_the_checkout() {
    // Given:
    let source = repo::repository("requested-origin", &[("one.rs", "fn requested() {}\n")]);
    let cache = scratch("changed-origin");
    let address = format!("file://{}", source.display());
    let first = Corpus::cloned(&address, &cache).unwrap();
    let checkout = first.history_root().unwrap();
    git(
        checkout,
        &[
            "remote",
            "set-url",
            "origin",
            "file:///a-different-repository",
        ],
    );

    // When:
    let result = Corpus::cloned(&address, &cache);

    // Then:
    assert!(result.is_err());
    assert_eq!(
        fs::read_to_string(checkout.join("one.rs")).unwrap(),
        "fn requested() {}\n"
    );
    fs::remove_dir_all(cache).unwrap();
    fs::remove_dir_all(source).unwrap();
}

/// Reuses a relative local origin after Git records its absolute path.
/// Given: an existing local repository named relative to the launch folder.
/// When: the repository is opened again after it goes offline.
/// Then: the cached checkout still serves its file.
/// Why it matters: Git expands local paths in its remote configuration.
#[test]
fn a_relative_local_origin_stays_available_offline() {
    // Given:
    let source = repo::repository("relative-origin", &[("local.rs", "fn local() {}\n")]);
    let cache = scratch("relative-cache");
    let mut relative = PathBuf::from(".");
    for _ in std::env::current_dir().unwrap().ancestors().skip(1) {
        relative.push("..");
    }
    relative.push(source.strip_prefix("/").unwrap());
    let address = relative.to_str().unwrap();
    Corpus::cloned(address, &cache).unwrap();
    fs::remove_dir_all(source).unwrap();

    // When:
    let cached = Corpus::cloned(address, &cache).unwrap();

    // Then:
    assert_eq!(cached.files()[0].path, "local.rs");
    fs::remove_dir_all(cache).unwrap();
}
