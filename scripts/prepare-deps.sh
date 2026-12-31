#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
set -euo pipefail
cd "$(dirname -- "$0")/.."

# Normal development follows Toolkit main. Packaging can replay the exact
# snapshot it already resolved, independently of later changes to the branch.
url=https://github.com/os-medusa/lawn-toolkit.git
# Reviewed snapshot metadata for package planners. It is not a branch pin.
revision=85f7dcd1fc710a57471da3f6140fc446ff237be4
tree=6a1889549ae49ba350ee43c24b2823a1f18c05d2
reviewed_revision=$revision
reviewed_tree=$tree
toolkit_ref=refs/heads/main
revision=${LAWN_TOOLKIT_REV:-}
tree=${LAWN_TOOLKIT_TREE:-}
path=deps/lawn-toolkit
[[ -z $revision || $revision =~ ^[0-9a-f]{40}$ ]] || {
    echo 'LAWN_TOOLKIT_REV must be a full commit SHA' >&2; exit 2;
}
[[ -z $tree || $tree =~ ^[0-9a-f]{40}$ ]] || {
    echo 'LAWN_TOOLKIT_TREE must be a full tree SHA' >&2; exit 2;
}
[[ -z $tree || -n $revision ]] || {
    echo 'LAWN_TOOLKIT_TREE requires LAWN_TOOLKIT_REV' >&2; exit 2;
}
mkdir -p deps
if [[ ! -e $path && ! -L $path ]]; then
    git init -q "$path"
fi
[[ ! -L $path && -d $path/.git ]]
if [[ -n $(git -C "$path" status --porcelain --untracked-files=all) ]]; then
    echo "Refusing to replace modified Toolkit checkout: $path" >&2
    exit 1
fi

if [[ -z $revision || $(git -C "$path" rev-parse --verify HEAD 2>/dev/null || true) != "$revision" ]]; then
    git -C "$path" -c protocol.file.allow=never fetch --depth=1 --no-tags "$url" "${revision:-$toolkit_ref}"
    fetched=$(git -C "$path" rev-parse 'FETCH_HEAD^{commit}')
    [[ -z $revision || $fetched == "$revision" ]]
    revision=$fetched
fi
actual_tree=$(git -C "$path" rev-parse "$revision^{tree}")
if [[ $revision == "$reviewed_revision" ]]; then
    test "$actual_tree" = "$reviewed_tree"
fi
[[ -z $tree || $actual_tree == "$tree" ]] || {
    echo "Toolkit tree does not match the requested snapshot" >&2; exit 1;
}
git -C "$path" checkout --detach "$revision"
test "$(git -C "$path" rev-parse HEAD)" = "$revision"
test "$(git -C "$path" rev-parse HEAD^{tree})" = "$actual_tree"
test -z "$(git -C "$path" status --porcelain --untracked-files=all)"
printf 'Toolkit commit: %s\nToolkit tree: %s\n' "$revision" "$actual_tree"
