#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
set -euo pipefail
cd "$(dirname -- "$0")/.."
revision=05facb22b33c24c1bb4f5f166d25b420b448a989
tree=76da5ab999a8280ceb3b409dfbfa5947acc7f0dd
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
