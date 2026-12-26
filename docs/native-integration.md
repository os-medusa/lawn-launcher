# Native Launcher integration contract (not active)

The two independent application/service IDs and
`ru.medusium.lawn.Launcher1` Show/Hide/Toggle contract stay unchanged.
Ordinary toplevels and preview do not acquire a shell role.
This design is the next compositor integration target; no protocol global,
privileged surface, compositor process launch or Dock mutation is implemented
by this document. Do not remove the integrated launchpad yet.

## Start from the actual current Lawn authority

The exact public compositor reference
[source commit 86927660c7290623300d660774ddb15ef24648cd](https://github.com/os-medusa/lawn-compositor/tree/86927660c7290623300d660774ddb15ef24648cd)
already has these reusable patterns:

- [privileged_client.rs](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/src/wayland/privileged_client.rs):
  `SupervisedShellConnections` issues an exact private socketpair and
  revocable lease for the existing Dock/Panel identities. Named socket,
  PID, credentials, app-id, title and namespace are **not** authority.
  Revocation precedes closing the peer; no reconnect inherits authority.
- [lawn_toplevel_task_v1](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/protocols/lawn-toplevel-task-v1.xml)
  and [implementation](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/src/wayland/protocols/toplevel_task.rs):
  per-connection access, active-session availability, fresh objects after
  revocation, exact same-client handles, one-use recent actual input serials.
- [lawn_status_host_v1](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/protocols/lawn-status-host-v1.xml)
  and [implementation](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/src/wayland/protocols/status_host.rs):
  same-client mapped layer association, one active host, authoritative
  session transition epoch, revocation, full snapshot before use.
- Existing [embedded launchpad controller](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/src/shell/launchpad/launchpad.rs),
  [view](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/src/shell/launchpad/launchpad_view.rs)
  and [geometry](https://github.com/os-medusa/lawn-compositor/blob/86927660c7290623300d660774ddb15ef24648cd/src/shell/launchpad/launchpad_window.rs)
  retain source behavior and are not an out-of-process protocol.

## Concrete next boundary

1. **Single supervised native provider.** The compositor selects one of the
   two known fixed provider programs, not an arbitrary executable path or
   newly invented application registry/editor. The existing private
   socketpair/lease supervisor must gain a narrowly scoped Launcher component,
   separately from trusted shell, capture and clipboard roles. The selected
   variant is compositor-owned for that lifetime, not inferred from the app's
   claimed D-Bus name or Wayland application ID. Both other ordinary clients
   and `--preview` remain unprivileged. If an ordinary process already owns
   the provider name, fail/defer explicitly or keep the embedded fallback;
   never replace, kill or grant authority to the process by name.

2. **One exact layer and current epoch.** A new optional restricted launcher
   manager (proposed `lawn_launcher_host_v1`, not implemented) is visible
   only on the exact supervised connection and admits one current host.
   Associate the same client's actual layer surface with the lease; admit
   and configure it **before privileged first presentation**, then verify
   the acknowledged mapped surface. A pending candidate can remain
   unpresented; never elevate an already arbitrary ordinary toplevel.
   Refresh authorization on every state transition. Do not let a public layer-shell
   namespace, client-declared role or D-Bus Show imply trust. The compositor
   controls native placement/stacking/focus and acknowledges the actual mapped
   surface. A request queued by D-Bus continues to mean intent only.

3. **Coherent layout snapshot before presentation.** Publish a revision and
   one coherent set of logical output extent, scale, workarea and resting
   Dock rectangle/edge (not animated Dock geometry), with selected variant
   and session epoch. Classic uses `Metrics::classic`/calibrated 800×500
   card placement with exact workarea trimming. FullScreen uses actual
   full output and source Dock margins. Resize/reconfigure replaces the
   entire snapshot; discard stale generation. Actual wallpaper comes only
   from the compositor's selected wallpaper source (e.g. specifically
   authorized read-only image FD/bytes), not screenshot/capture grants or
   a guessed filename. Keep source dimmer/blur/contrast in the client and
   treat wallpaper change as an independent revision.

4. **Native pointer/focus and launch intent.** Compositor routes and consumes
   the outside press/release or touch sequence when dismissing the Launcher;
   do not allow the underlying app to activate on that same event. Dismiss
   when genuinely deactivated after popup/drag transient policy, not
   ordinary process window guessing. On activation of a tile, actual recent
   seat input serial from its same-client live layer/epoch authorizes a
   one-use activation token, no fabricated token on preview/DBus/typing.
   Validate popup, touch ownership and focus in the compositor, and preserve
   the existing single owner. Dock pin/remove actions require the real
   Dock owner's API/snapshot (no direct pin-file mutation by Launcher).
   External new-app badge clear needs an actual task/application-open event,
   not a PID or success inferred from spawn alone.

5. **Explicit revocation.** Session lock, inactive seat/sleep, output removal,
   provider switch, process exit and connection death revoke the host.
   Cancel input gestures, popup and drag offers, discard metadata/tokens,
   unmap the surface and release focus before any next owner proceeds.
   The client acknowledges revocation and stops native requests until a new
   independently authorized host is created. An old queue event must not
   resurrect new or revoked windows. Ordinary provider mode remains a
   separately labelled fallback; it must not silently claim authorized mode.

## Required native acceptance (future source changes and actual native runs)

Use the existing compositor protocol-test and supervised subprocess harness,
not fake privilege from app-id. No remote integration/CI changes performed
in the launcher repository.

- Two valid supervised launches, one selected at a time; wrong client with
  identical name/app-id/PID or stale lease denied; duplicate/sibling layer
  and attempts to use another client's surface denied. Lock/sleep/seat loss
  while visible, during configure, during drag and during launch, revocation
  before peer close, stale serial and second use denied.
- Actual multi-output scale/workarea/resting Dock side, output add/remove,
  native initial layout acknowledgements and wallpaper revision changes;
  numerical match and pixel comparison against both exact reference
  layouts, not screen-size heuristics. No capture/clipboard grant.
- Mouse, touch and second finger input ownership, popup transit and actual
  outside press/release consumed; verify no activation underneath and no
  accidental stale launch. Exact animation/drag transforms and actual
  pointer/IME/keyboard across locale/layout under native timing.
- Real D-Bus request to each unique name, ordinary preview simultaneous
  with supervised provider without altering selected role, no name takeover,
  legitimate activation from current seat serial, actual GIO/Bundle
  accepted/unknown results, real opened notifications for badges.
- A/B native comparison for Classic and FullScreen interactions on a real
  Wayland session, including lock, seat switch and actual Dock actions,
  then and only then switch integrated shell behavior to the new provider.
  Synthetic GPUI TestPlatform replay tests local widget interaction but
  cannot substitute for this compositor/Wayland/visual acceptance.


## Minimum remaining integration request (after standalone source qualification)

The local Launcher now covers the source model and ordinary GPUI pointer/
keyboard behavior, including actual rendered-frame replay for folder/page
motion, drag transactions, indicator ownership and the selected/clickable
indicator accessibility tree. This does **not** replace the source's native
surface role or raw touch/drag authority. Do not add a second fake native
protocol or qualify a privileged client using the ordinary preview.

There are concrete dependencies outside this repository:

- **Compositor:** extend the exact trusted socketpair supervisor to a selected
  Launcher role, and implement the restricted host manager described above.
  Its same-client layer/epoch, output/workarea/resting-Dock revision, authorized
  wallpaper bytes and one-use activation serial must have real producer
  implementations. The existing Dock/Panel role or a public namespace alone
  is insufficient. The host must consume the complete outside input
  sequence and revoke the exact layer on lock/provider switch/output loss.
- **Native GPUI bridge:** the official locked `gpui-fast-linux = 0.1.24`
  already reads an inherited `WAYLAND_SOCKET` (native client source
  `src/linux/wayland/client.rs`). It does not export Dock's locally patched
  `NativeWaylandWindow`, `configured_layer_surface`, `presented_layer` or
  `register_dispatch` bridge (see the exact Lawn Dock `presentation_gate.rs`
  and `task_wire.rs` implementation). Qualify one exact reviewed bridge and
  preserve its presentation-generation checks; do not silently replace the
  ordinary Launcher's crate or infer authority from the inherited descriptor
  itself. A genuinely native layer is not an ordinary xdg toplevel.
- **Toolkit control dimensions and native drag:** the pinned actual
  `TextFieldView` computes width `max(200, prompt + margins)` and fixes height
  at 35 logical px; source search width, height and glyph sizes are responsive.
  Add explicit per-instance geometry and retained IME/caret layout, not an
  scaled painted imitation. GPUI's stock Div drag threshold is fixed at 2
  logical px; original LaunchpadCell starts icon-only drag at 10 logical px.
  Exact native icon drag requires a real per-control admission threshold,
  image/hotspot and pointer/touch capture tied to the same-client role. Do not
  modify the shared engine globally just to hide the source discrepancy.
- **Native popup/material:** the ordinary same-window menu must be replaced
  by the shared, reviewed Toolkit popup/PopupGate presentation only after
  pinning its exact compatible version and verifying the authorized surface
  with the real compositor. Actual wallpaper/blur, text raster and icon
  theme/scale comparisons require native pixels.

Acceptance on the real host, in order:

1. Run the existing isolated Launcher source, default and interaction suites
   and both compiled `scripts/check-cli.sh` provider checks; then open both
   `--preview-fixture` variants independently to establish unprivileged
   baseline and confirm no shared configuration writes.
2. On a separately authorized native compositor instance, test a selected
   Classic and then FullScreen provider through the compositor's actual
   supervised client harness, including wrong names/identities, duplicate
   layers, stale epochs, output scale/workarea/Dock change and disconnect.
   Require correct native first-layer admission and revocation before
   disabling embedded fallback.
3. With actual native input, replay source keyboard/pointer/touch sequences,
   non-Latin IME, drag thresholds and second-touch exclusion, outside
   press/release consumption, Dock menu pinning and one real serial-bound
   application activation. Test AT-SPI/AccessKit semantic actions separately
   from the physical pointer owner (the local tests inspect the actual
   rendered accessibility tree; GPUI's test transport does not expose external
   AT-SPI action delivery).
4. Compare matched source/native captures on the same wallpaper, output
   geometry, scale and light/dark theme (Classic side/bottom Dock and compact
   window, FullScreen 720p/1080p/wide output). Inspect folder overlay,
   thumbnail, label/new mark/selection, moving cells and actual icon drag
   pixels, popups and search text/IME/caret. Validate raw touch and no
   unnecessary idle redraw with a real frame/input trace.
5. Only when both modes meet those gates, migrate Dock/provider selection and
   remove the integrated launcher fallback through separately reviewed
   compositor/Dock changes. No native CI or changes to those repositories
   are authorized by this Launcher-only checklist.
