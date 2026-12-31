#!/usr/bin/env bash
# Synthetic offline check; operates only on its disposable copy.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${GPUI_FAST_LINUX_ARCHIVE:?Provide the exact gpui-fast-linux 0.1.24 crate archive}
archive=$(realpath -- "$archive")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/scripts" "$tmp/patches"
cp -p scripts/prepare-gpui-native.sh "$tmp/scripts/"
cp patches/gpui-fast-linux-0.1.24-*.patch "$tmp/patches/"
export GPUI_FAST_LINUX_ARCHIVE="$archive"
prepare() { bash "$tmp/scripts/prepare-gpui-native.sh"; }
expect_failure() {
    local needle=$1; shift
    if "$@" >"$tmp/result" 2>&1; then
        echo "Unexpected successful preparation" >&2; exit 1
    fi
    grep -F -- "$needle" "$tmp/result" >/dev/null
}
prepare
dest="$tmp/deps/gpui-fast-linux"
grep -F 'pub fn live_layer_identity(' "$dest/src/linux/wayland/client.rs"
prepare
echo 'PASS authenticated preparation and exact repeat'
printf 'bad archive' > "$tmp/bad.crate"
expect_failure 'Refusing GPUI Fast archive' env GPUI_FAST_LINUX_ARCHIVE="$tmp/bad.crate" bash "$tmp/scripts/prepare-gpui-native.sh"
echo 'PASS corrupt archive rejected'
patch="$tmp/patches/gpui-fast-linux-0.1.24-launcher-identity.patch"
cp "$patch" "$tmp/patch.orig"
printf '\n' >> "$patch"
expect_failure 'Refusing native bridge patch' prepare
mv "$tmp/patch.orig" "$patch"
echo 'PASS modified patch rejected'
printf 'local work' > "$dest/LOCAL"
expect_failure 'Refusing unrelated changes' prepare
test "$(cat "$dest/LOCAL")" = 'local work'
echo 'PASS existing changes preserved'
mv "$dest" "$tmp/untouched"
ln -s "$tmp/untouched" "$dest"
expect_failure 'Refusing symlink' prepare
test -L "$dest"
test "$(cat "$tmp/untouched/LOCAL")" = 'local work'
echo 'PASS symlink target untouched'
# Even if dereferencing a nested symlink would compare byte-exactly, it is
# not an authentic regular source tree and must never be accepted.
rm -- "$dest"
mv "$tmp/untouched" "$dest"
rm -- "$dest/LOCAL"
mv "$dest/src" "$tmp/external-src"
ln -s "$tmp/external-src" "$dest/src"
expect_failure 'Refusing nested symlink or special file' prepare
test -L "$dest/src"
grep -Fq 'pub fn live_layer_identity(' "$tmp/external-src/linux/wayland/client.rs"
echo 'PASS equal-content nested symlink rejected'
rm -- "$dest/src"
mv "$tmp/external-src" "$dest/src"
mkfifo "$dest/LOCAL"
expect_failure 'Refusing nested symlink or special file' prepare
test -p "$dest/LOCAL"
rm -- "$dest/LOCAL"
echo 'PASS special file rejected without reading'
mv "$dest" "$tmp/untouched"
printf 'local file' > "$dest"
expect_failure 'Refusing non-directory' prepare
test "$(cat "$dest")" = 'local file'
rm -- "$dest"
echo 'PASS existing regular destination untouched'
# Parent symlinks must be rejected before temporary directories are created.
mv "$tmp/deps" "$tmp/external-deps"
printf 'parent data' > "$tmp/external-deps/LOCAL"
ln -s "$tmp/external-deps" "$tmp/deps"
expect_failure 'Refusing symlink at' prepare
test -L "$tmp/deps"
test "$(cat "$tmp/external-deps/LOCAL")" = 'parent data'
test "$(find "$tmp/external-deps" -mindepth 1 -maxdepth 1 -printf '%f\n')" = LOCAL
rm -- "$tmp/deps"
printf 'parent file' > "$tmp/deps"
expect_failure 'Refusing non-directory or symlink' prepare
test "$(cat "$tmp/deps")" = 'parent file'
rm -- "$tmp/deps"
mv "$tmp/external-deps" "$tmp/deps"
echo 'PASS symlink and regular-file parent untouched'
# Deterministically create the destination precisely when the final rename
# is attempted; the wrapper itself still delegates to GNU mv.
real_mv=$(command -v mv)
mkdir "$tmp/bin"
cat > "$tmp/bin/mv" <<'SHIM'
#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == -T && "$2" == --no-clobber && "$3" == -- ]]
dest=${@: -1}
mkdir -- "$dest"
printf 'concurrent data' > "$dest/LOCAL"
exec "$REAL_MV" "$@"
SHIM
chmod +x "$tmp/bin/mv"
expect_failure 'Refusing concurrent destination' env PATH="$tmp/bin:$PATH" REAL_MV="$real_mv" bash "$tmp/scripts/prepare-gpui-native.sh"
test "$(cat "$dest/LOCAL")" = 'concurrent data'
test "$(find "$dest" -mindepth 1 -maxdepth 1 -printf '%f\n')" = LOCAL
echo 'PASS concurrent destination untouched and no nested install'
