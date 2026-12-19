#!/usr/bin/env bash
set -euo pipefail

lane=$1
targets=()
if [[ $lane == quick ]]; then
    targets+=(--lib --bins)
fi
for suite in tests/*.rs; do
    name=$(basename "$suite" .rs)
    case "$name" in
        sound|sound_first_use) group=audio ;;
        background|city|constellations|drive|embers|ink|murmuration|pipes|redraw|river|solar|study|theme|tide|weather) group=visual ;;
        *) group=quick ;;
    esac
    if [[ $lane == "$group" ]]; then
        targets+=(--test "$name")
    fi
done
if (( ${#targets[@]} == 0 )); then
    echo "No tests for $lane" >&2
    exit 1
fi
exec cargo test --locked --no-fail-fast "${targets[@]}"
