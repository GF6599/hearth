set shell := ["bash", "-uc"]

# Show available recipes
default:
    @just --list

# Run the app. Each argument reaches it whole, spaces and all
[group('run')]
[positional-arguments]
run *args:
    cargo run -- "$@"

# Record doc/demo.gif from demo.tape
[group('run')]
demo:
    cargo build --locked --release --target-dir target
    vhs demo.tape

# Cut each sound recording from its CC0 preview on Freesound, with no
# re-encode. README.md credits each source.
[group('dev')]
sounds:
    bash scripts/sounds.sh

# Lint with the same denial level CI uses
[group('dev')]
lint:
    cargo clippy --locked --all-targets -- -D warnings

# Format the crate in place
[group('dev')]
fmt:
    cargo fmt --all

# Run the quick feedback suite
[group('dev')]
test:
    bash scripts/test.sh quick

# Run the scene simulations and local forecast tests
[group('dev')]
test-visual:
    bash scripts/test.sh visual

# Check the recordings and mixer
[group('dev')]
test-audio:
    bash scripts/test.sh audio

# Include every target even when a new integration suite has no lane yet
[group('dev')]
test-all:
    cargo test --locked --all-targets --no-fail-fast

# Pinned, so a newer cargo-deny cannot change the verdict on one machine.
cargo_deny := "0.20.2"

# Install the tools the gate needs beyond the Rust toolchain
[group('dev')]
tools:
    cargo install --locked cargo-deny@{{ cargo_deny }}

# Check advisories, licences, duplicate crates and sources against deny.toml
[group('dev')]
deny:
    cargo deny --locked check

# `cargo fmt --check` belongs to no other recipe: `fmt` rewrites files,
# which is the opposite of what a gate should do.

# Run the whole quality gate
[group('dev')]
check: lint test-all deny
    cargo fmt --all -- --check

# Build the release binary in dist/, with an ad hoc signature on macOS
[group('deploy')]
build:
    cargo build --locked --release --target-dir target
    mkdir -p dist
    install -m 755 target/release/hearth dist/hearth
    if [[ "{{os()}}" == macos ]]; then codesign --force --sign - dist/hearth; fi

# Install the dist binary to ~/self-made-bin/
[group('deploy')]
ship: build
    mkdir -p ~/self-made-bin
    install -m 755 dist/hearth ~/self-made-bin/hearth
