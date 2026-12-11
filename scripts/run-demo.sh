#!/bin/sh
set -eu
binary="$PWD/target/release/hearth"
workspace=$(mktemp -d)
trap 'rm -rf "$workspace"' EXIT
cd "$workspace"
mkdir -p .config/hearth
printf '%s\n' 'sound = false' > .config/hearth/config.toml

# Keep both Git and Hearth isolated from the user's repository and preferences.
in_demo() {
    env -i PATH="$PATH" HOME="$workspace" TERM="${TERM:-xterm-256color}" \
        LANG="${LANG:-C}" GIT_CONFIG_NOSYSTEM=1 "$@"
}
in_demo git init -q --template= --initial-branch=main
for subject in 'Add the first scene' 'Draw the river' 'Colour the water'; do
    in_demo git -c user.name=Hearth -c user.email=hearth@example.invalid commit -q --allow-empty -m "$subject"
done
in_demo "$binary" --seed 7
