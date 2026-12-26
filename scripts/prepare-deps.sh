#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
set -euo pipefail
cd "$(dirname -- "$0")/.."
revision=edbce85d17a9bae34b53ed2b3a364877daac7b46
tree=fc3e1a7740055848b5bd2d9254bf93488e1af21e
path=deps/lawn-toolkit
mkdir -p deps
if [[ ! -e $path && ! -L $path ]]; then
    git init -q "$path"
    git -C "$path" -c protocol.file.allow=never fetch --depth=1 --no-tags https://github.com/os-medusa/lawn-toolkit.git "$revision"
    git -C "$path" checkout --detach FETCH_HEAD
fi
[[ ! -L $path && -d $path/.git ]]
test "$(git -C "$path" rev-parse HEAD)" = "$revision"
test "$(git -C "$path" rev-parse HEAD^{tree})" = "$tree"
test -z "$(git -C "$path" status --porcelain --untracked-files=all)"
