#!/bin/sh
set -eu
binary=$1
target=$2
case "$target" in
    aarch64-apple-darwin) arch=arm64 ;;
    x86_64-apple-darwin) arch=x86_64 ;;
    *) echo "unsupported macOS target: $target" >&2; exit 1 ;;
esac

# otool can exit zero on a text file. Verify the Mach-O slice and file type.
header=$(otool -arch "$arch" -hv "$binary")
if [ ! -x "$binary" ] || ! printf '%s\n' "$header" | awk -v arch="$arch" '
    $1 == "MH_MAGIC_64" && $2 == toupper(arch) && $5 == "EXECUTE" { found=1 }
    END { exit !found }
'; then
    echo "$binary is not an executable for $target" >&2
    exit 1
fi

links=$(otool -arch "$arch" -L "$binary")
twice=$(printf '%s\n' "$links" | tail -n +2 | sed -E 's/^[[:space:]]+//; s/ \(compatibility version .*//' | sort | uniq -d)
if [ -n "$twice" ]; then
    echo "$binary links $twice more than once" >&2
    exit 1
fi
if [ "$(uname -m)" = "$arch" ]; then
    "$binary" --version
fi
