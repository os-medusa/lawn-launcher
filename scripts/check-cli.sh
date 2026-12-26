#!/usr/bin/env bash
# SPDX-License-Identifier: BSD-3-Clause
# Actual built binaries; isolated data/config paths. No launch, host GUI or bus.
set -euo pipefail
[[ $# == 1 ]] || { echo 'Usage: scripts/check-cli.sh /absolute/path/to/built/binaries' >&2; exit 2; }
bin=$(realpath -- "$1")
[[ -x $bin/lawn-launcher-classic && -x $bin/lawn-launcher-fullscreen ]]
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
mkdir -p "$fixture/home" "$fixture/data/applications" "$fixture/system/applications" "$fixture/config"
cat > "$fixture/data/applications/alpha.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Альфа
Comment=Synthetic not executed
Exec=/bin/true
Icon=application-x-executable
Categories=Graphics;
ENTRY
cat > "$fixture/data/applications/beta.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Beta Browser
Exec=/bin/true
Categories=Network;
ENTRY
cat > "$fixture/data/applications/hidden.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Hidden App
Exec=/bin/true
NoDisplay=true
ENTRY
cat > "$fixture/data/applications/terminal.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Terminal Only
Exec=/bin/true
Terminal=true
ENTRY
printf 'alpha\tАльфа\nbeta\tBeta Browser\n' > "$fixture/list.expected"
for v in classic fullscreen; do
    if [[ $v == classic ]]; then id=ru.medusium.lawn.Launcher.Classic; else id=ru.medusium.lawn.Launcher.FullScreen; fi
    p="$bin/lawn-launcher-$v"
    test "$("$p" --version)" = "$id 0.1.0"
    printf '%s\nbeta\tБраузер\t0\nfolder:1\tTools\t2\nalpha\tAlpha Paint\t0\nsearch\tterminal\tТерминал\n' "$id" > "$fixture/model.expected"
    "$p" --check-fixture > "$fixture/model.actual"
    cmp "$fixture/model.expected" "$fixture/model.actual"
    env -i PATH=/usr/bin:/bin HOME="$fixture/home" XDG_DATA_HOME="$fixture/data" \
        XDG_DATA_DIRS="$fixture/system" XDG_CONFIG_HOME="$fixture/config" XDG_CURRENT_DESKTOP=Lawn LANG=C.UTF-8 \
        timeout 22 "$p" --list > "$fixture/list.actual"
    cmp "$fixture/list.expected" "$fixture/list.actual"
    set +e
    env -i PATH=/usr/bin:/bin HOME="$fixture/home" XDG_DATA_HOME="$fixture/data" \
        XDG_DATA_DIRS="$fixture/system" XDG_CONFIG_HOME="$fixture/config" LANG=C.UTF-8 \
        timeout 6 "$p" --preview-fixture >"$fixture/preview.out" 2>"$fixture/preview.err"
    rc=$?
    set -e
    [[ $rc == 1 ]] && grep -q 'A Wayland session is required' "$fixture/preview.err"
    [[ -z $(find "$fixture/config" -mindepth 1 -print -quit) ]]
    printf '%s: identity, actual catalog (hidden/terminal excluded), model fixture, no-display refusal/no writes PASS\n' "$id"
done
