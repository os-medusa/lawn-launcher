#!/usr/bin/env bash
# Deterministically prepare the narrow, unvendored GPUI Fast Linux 0.1.24
# bridge against the exact official crate archive. Never edit Cargo's cache.
set -euo pipefail
cd -P -- "$(dirname "$0")/.."
root=$(pwd -P)
version=0.1.24
crate=gpui-fast-linux
checksum=6cc51a31e5e6ced7a24010af692016d99c3748c5aaa00873e6f9179dd94e24ec
dock_patch="$root/patches/$crate-$version-dock-native.patch"
launcher_patch="$root/patches/$crate-$version-launcher-identity.patch"

# Preserve the original repository-relative archive/cache path semantics.
if [[ -n "${GPUI_FAST_LINUX_ARCHIVE:-}" && "$GPUI_FAST_LINUX_ARCHIVE" != /* ]]; then
  GPUI_FAST_LINUX_ARCHIVE="$root/$GPUI_FAST_LINUX_ARCHIVE"
fi
if [[ -n "${CARGO_HOME:-}" && "$CARGO_HOME" != /* ]]; then
  CARGO_HOME="$root/$CARGO_HOME"
fi

# Work from the physical deps directory itself so relative operations and
# cleanup stay anchored there even if another process renames its parent.
deps="$root/deps"
if [[ -L "$deps" ]]; then
  echo "Refusing symlink at $deps" >&2; exit 1
fi
if [[ ! -e "$deps" ]]; then
  mkdir -- "$deps" || {
    [[ -d "$deps" && ! -L "$deps" ]] || exit 1
  }
fi
[[ -d "$deps" && ! -L "$deps" ]] || {
  echo "Refusing non-directory or symlink at $deps" >&2; exit 1;
}
cd -P -- "$deps"
[[ $(pwd -P) == "$deps" && ! -L "$deps" ]] || {
  echo "Refusing changed dependency directory: $deps" >&2; exit 1;
}
dest="$crate"
tmp=$(mktemp -d .gpui-native.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT

# Stage and authenticate the exact patch bytes that will be applied.
cp -- "$dock_patch" "$tmp/dock.patch"
cp -- "$launcher_patch" "$tmp/launcher.patch"
printf '%s  %s\n' \
  eaf8fe78e071f1628e82701afbe971948b21e8d4d6d3b0f533fd4692896478fd "$tmp/dock.patch" \
  d35125f92d83ee6807bc66b7e3f1a0b5282ec41837c65200b4259da74892370d "$tmp/launcher.patch" | sha256sum --check --status || {
    echo "Refusing native bridge patch with unexpected SHA-256" >&2; exit 1;
  }

archive="$tmp/$crate-$version.crate"
if [[ -n "${GPUI_FAST_LINUX_ARCHIVE:-}" ]]; then
  cp -- "$GPUI_FAST_LINUX_ARCHIVE" "$archive"
else
  # A trusted checksum, not the cache filename, authenticates the archive.
  shopt -s nullglob
  for cached in "${CARGO_HOME:-$HOME/.cargo}"/registry/cache/*/"$crate-$version.crate"; do
    if [[ "$(sha256sum -- "$cached" | cut -d ' ' -f1)" == "$checksum" ]]; then
      cp -- "$cached" "$archive"
      break
    fi
  done
  shopt -u nullglob
  if [[ ! -e "$archive" ]]; then
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
      "https://static.crates.io/crates/$crate/$crate-$version.crate" -o "$archive"
  fi
fi
printf '%s  %s\n' "$checksum" "$archive" | sha256sum --check --status || {
  echo "Refusing GPUI Fast archive with unexpected SHA-256" >&2; exit 1;
}
mkdir "$tmp/source"
# The byte-exact archive was authenticated above. Unpack only its single crate
# directory into the disposable source directory.
tar -xzf "$archive" --strip-components=1 --no-same-owner --no-same-permissions -C "$tmp/source"
patch --batch --forward --fuzz=0 -p1 -d "$tmp/source" < "$tmp/dock.patch"
patch --batch --forward --fuzz=0 -p1 -d "$tmp/source" < "$tmp/launcher.patch"

verify_destination() {
  [[ $(pwd -P) == "$deps" && ! -L "$deps" ]] || {
    echo "Refusing changed dependency directory: $deps" >&2; return 1;
  }
  [[ ! -L "$dest" ]] || {
    echo "Refusing symlink at $dest" >&2; return 1;
  }
  [[ -d "$dest" ]] || {
    echo "Refusing non-directory at $dest" >&2; return 1;
  }
  # Never compare through links or special files (pipes, sockets, devices).
  local special
  special=$(find -P "$dest" ! -type d ! -type f -print -quit) || return 1
  [[ -z "$special" ]] || {
    echo "Refusing nested symlink or special file at $special" >&2; return 1;
  }
  diff -qr --no-dereference -- "$tmp/source" "$dest" || {
    echo "Refusing unrelated changes to $dest; move the directory aside and rerun" >&2; return 1;
  }
}
if [[ -e "$dest" || -L "$dest" ]]; then
  verify_destination
else
  # Keep the authenticated reference for the final exact comparison. A
  # concurrent destination may not be replaced or receive a nested source.
  cp -a -- "$tmp/source" "$tmp/install"
  if ! mv -T --no-clobber -- "$tmp/install" "$dest" || [[ -e "$tmp/install" || -L "$tmp/install" ]]; then
    echo "Refusing concurrent destination at $dest" >&2; exit 1
  fi
  verify_destination
fi
