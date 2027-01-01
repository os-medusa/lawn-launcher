# Lawn Launcher

Independent Rust launchers for the Lawn desktop, with two separately runnable
providers, one shared catalog/layout model and **no dependency on a running
Cutefish compositor, Dock service or a provider-selection registry**.

| Provider | Binary | Application ID / session D-Bus well-known name |
|---|---|---|
| Classic | `lawn-launcher-classic` | `ru.medusium.lawn.Launcher.Classic` |
| FullScreen | `lawn-launcher-fullscreen` | `ru.medusium.lawn.Launcher.FullScreen` |

Classic follows the 800×500 windowed fork; FullScreen follows the original
responsive full-output grid, not just a maximized Classic sidebar. Both use
the authoritative Lawn Toolkit installed application catalog, Unicode search,
shared ordered layout/folders/new badges, and distinct provider preferences.
Both have source-timed root/folder pages, modal folder animation and transactional
local reorder/merge with cancellation, source dot paging/alpha and visible-cell
springs/3×3 folder pulses, tested using real headless widget input.
Classic exposes Favorites and populated categories; Favorites are independent
of Dock pins. Source references and limitations are in
[parity.md](docs/parity.md); the proposed privileged integration and real native acceptance are in [native-integration.md](docs/native-integration.md). **Initial standalone implementation, not yet a
claim of full 1:1 native compositor behavior.**

## Build and launch

Use Rust 2024-compatible toolchain (source tests/checks used verified 1.101.0)
and normal Linux Wayland development/runtime dependencies for GPUI Fast.
The preparation script fetches the current Toolkit `main` branch, checks out
the resolved commit, and reports its exact commit and tree. It refuses to
overwrite a modified dependency checkout. Toolkit is not vendored. Cargo
generates an ignored `Cargo.lock` before compilation. The package builder preserves the exact resolved lock. For a reproducible packaging
run, set `LAWN_TOOLKIT_REV` to the resolved full commit SHA and optionally
`LAWN_TOOLKIT_TREE` to its full tree SHA before running the script.

```sh
scripts/prepare-deps.sh
cargo generate-lockfile
cargo build --locked --bins
cargo test --locked --no-default-features --lib
cargo test --locked --lib
# Actual widget events/geometry using GPUI TestPlatform, no native display:
cargo test --locked --features interaction-tests --lib
scripts/check-cli.sh "$(pwd)/target/debug"
```

For local visual comparison, no provider registration or persistent writes:

```sh
cargo run --locked --bin lawn-launcher-classic -- --preview
cargo run --locked --bin lawn-launcher-fullscreen -- --preview
# Standalone deterministic synthetic fixture; no real app launch:
cargo run --locked --bin lawn-launcher-classic -- --preview-fixture
cargo run --locked --bin lawn-launcher-fullscreen -- --preview-fixture
```

Both previews are independent ordinary toplevels and may coexist. They use
their respective geometry but FullScreen preview does not request fullscreen.
Preview reads installed apps and optionally existing preferences/layout; edits
are memory-only, and launches/Desktop actions are dry-run. `--preview-fixture`
uses only fictional built-in entries and default preferences, so it never
needs access to user configuration. `--list`, `--check-fixture`, `--version`
and `--help` are command-line entrypoints. The isolated CLI check uses real compiled binaries and four fictional .desktop files; it tests visibility exclusion, distinct IDs, shared folder/search fixture, and an explicit no-Wayland refusal without any user config writes. The normal provider displays an
ordinary window (FullScreen requests standard xdg fullscreen), **not** an
authorized overlay.

## Configuration

Respect absolute `XDG_CONFIG_HOME`, falling back to `$HOME/.config`:
- `medusium/ru.medusium.lawn.Launcher.Classic.toml`
- `medusium/ru.medusium.lawn.Launcher.FullScreen.toml`
- `medusium/ru.medusium.lawn.Launcher.toml` — shared layout/folders/Favorites/
  known and new-app IDs, not a provider registry.

Optional per-provider file:

```toml
schema = 1
theme = "system" # system | light | dark
```

Absent preferences use system appearance; absent shared file starts at the
first complete catalog scan. Normal layout changes use private 0600 TOML,
directory lock (explicit release before descriptor close), exact generation
compare-and-swap and atomic replacement.
Absent applications retain dormant positions and folder membership. Malformed
or stale state is not silently overwritten; a rejected edit reloads available
state and reports the error. Lawn Settings and Dock use a separate file,
`medusium/ru.medusium.lawn.LauncherSelection.toml`:

```toml
schema = 1
provider = "ru.medusium.lawn.Launcher.Classic"
```

Use `ru.medusium.lawn.Launcher.FullScreen` for the fullscreen variant. Without
this file Dock defaults to Classic. Direct launches of either binary ignore the
selector; installing a provider does not change the preference. The tiny
`selection/` crate is the shared contract; it brings no GPUI or D-Bus runtime.

## Provider contract

`ru.medusium.lawn.Launcher1` interface, object path
`/ru/medusium/lawn/Launcher`, methods `Show`, `Hide`, and `Toggle`, each
with no arguments or return value. A successful reply acknowledges admission to
the bounded UI queue, not native placement, focus, lock state or presentation.
Duplicate provider registration cannot take over an existing name.
`--show` requests the existing unique D-Bus owner if present, otherwise starts
its own provider. `--provider` starts hidden and responds to requests.
Each binary's distinct Wayland app ID and well-known bus name are stable.

Example **at a real user session** (not executed by the source tests):

```sh
gdbus call --session --dest ru.medusium.lawn.Launcher.Classic \
  --object-path /ru/medusium/lawn/Launcher \
  --method ru.medusium.lawn.Launcher1.Show
```

Packaging source is under `data/`: two `.desktop` entries, two session
D-Bus activation services, introspection and one BSD icon. For a distro
package, install the binaries in `/usr/bin` (service Exec paths are fixed),
desktop entries in `/usr/share/applications/`, services in
`/usr/share/dbus-1/services/`, introspection in
`/usr/share/dbus-1/interfaces/`, and the icon in
`/usr/share/icons/hicolor/scalable/apps/`. No active install or shell
selection is performed merely by building. A future compositor/Dock must
explicitly choose and call one provider, and implement native trusted surface
placement/authority before replacing its integrated launcher.

The optional actual wire test requires a private new session bus: 

```sh
dbus-run-session -- env LAWN_LAUNCHER_TEST_PRIVATE_BUS=1 cargo test --locked --lib service::tests::private_bus_two_names_one_interface -- --ignored --exact
```

Do not run that test on the real desktop session bus. See [licenses and exact provenance](THIRD_PARTY_NOTICES.md).
