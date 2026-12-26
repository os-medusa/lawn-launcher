# Parity acceptance: source behavior versus first independent client

Ultimate target is behavioral and visual **1:1**, not a newly invented launcher.
The upstream and fork fixtures are distinct:
- Windowed Classic: cutefish-compositor
  [b9331feaf41b332672d4f0d4302056552a5a8323](https://github.com/os-medusa/cutefish-compositor/tree/b9331feaf41b332672d4f0d4302056552a5a8323/src/shell/launchpad).
- FullScreen original: cutefish-compositor
  [1140e1204f21f9ba75d1221a5c87db1da2d8cf66](https://github.com/cutefishos/cutefish-compositor/tree/1140e1204f21f9ba75d1221a5c87db1da2d8cf66/src/shell/launchpad).
- Extracted/adapted current Lawn
  [Rust model/metrics/interaction reference](https://github.com/os-medusa/lawn-compositor/tree/86927660c7290623300d660774ddb15ef24648cd/src/shell/launchpad)
  (not a complete renderer) and
  [ordinary Dock fallback](https://github.com/os-medusa/lawn-dock/blob/7ea0aaed56a070ff68ceda13ca33216fafb4884b/src/launchpad.rs)
  (not the source's Favorites or editable grid).

## Implemented / executable first milestone

- Two separate ordinary Wayland client entrypoints, app IDs, provider bus
  names, static registration metadata and generation-safe asynchronous
  Show/Hide/Toggle. No Cutefish bus, no provider registry/editor.
- Authoritative Toolkit catalog, desktop visibility/TryExec/session flags,
  excluding terminal/hidden/NoDisplay entries. Real GIO desktop launch
  request or registry-provided Bundle entry argv, no shell or duplicate
  runtime. Successful direct handler spawn hides promptly but is dispatch
  only, never a badge clear or a UI gate awaiting application exit. GIO
  request completion is bounded (5 seconds); only accepted request exit
  clears the badge, timeout/error is explicitly unknown, no kill or
  automatic retry. No external task-state observation yet.
- Pure shared layout model: first scan locale order, later append/new badges,
  personal ordered grid, independent insertion-ordered Favorites, populated
  categories, multi-category classification, dormant restoration, folders,
  rename/ungroup/merge/remove/move, drag transaction model, global search
  through name/generic name/comment/id including folder children. UI uses
  ICU4X simple casefold (including Cyrillic) and locale comparison; no
  keyboard-layout English-only filter. Exact numeric source selection/geometry
  goldens for both variants, including Classic 800×500 max placement
  calculation and responsive FullScreen thresholds.
- Actual normal GPUI cards, original source category glyphs, editable Toolkit
  native text/IME field, 150ms search debounce, page restored on clear,
  arrows/Enter/Escape with stable selected row IDs and visible-page checks
  under catalog mutation/resize, root and folder pages, wheel threshold, compact
  menu, context folder and Favorites actions, real in-window pointer
  drag/drop, new-app badge. Root paging now uses source 300ms in/out
  quadratic tween, 10px no-jump background swipe, latest 100ms motion
  samples/strict 400px/s one-page flick, half rubber overscroll, 120-unit
  wheel and 250ms reset/270ms reorder hold. Only visible neighboring pages
  are drawn inside a clipped grid, their actual rendered hit positions
  authorize local pointer interaction. The compact category picker requires
  its own click press; a background swipe releasing over a header, tile or
  attempted overlay stays owned by the swipe and settles exactly once. Frame requests stop after the slide,
  not an idle animation timer. Folders now use dynamic visible rows (up to
  four columns and one fewer row than the root), content-centered source
  geometry, measured title baseline, 280/220 ms out-cubic opening/closing
  from the actually painted icon, and the same clipped 300 ms page motion,
  wheel and pointer swipe. The folder indicator uses the exact source dot
  spacing, padding and half-spacing picker range. Root and folder share the
  original press/move picker with one admitted pointer owner, 200 ms out-cubic
  opacity and 160 ms linear per-dot alpha, without truncating the root to nine
  logical pages. Accessible dot Buttons expose current selected state and
  explicit semantic Click rather than synthesizing another pointer owner; modal
  folder hides the background root indicator semantics, stale or clipped
  targets and any held physical gesture reject semantic activation. Source
  keyboard arrows/Enter and Tab order are unchanged. Actual window-capture move/release keeps the picker owner even
  above the grid or dismiss backdrop. Unchanged idle state requests no frames.
  Folder name Escape/outside press respectively
  discard/commit the draft. Closing keeps a modal input barrier through the
  final frame. GPUI Wayland notch lines map to source
  value120; continuous scroll is a logical unit adapter, not raw touch. Desktop link for registered non-Bundle
  desktop entry refuses overwrite. Local GPUI drag runs one model reorder
  transaction: 450 ms stable *non-icon* hover reorders to a destination
  index, 600 ms edge dwell pages (repeats while held), actual icon drop merges
  target-first, and canceled drag restores structure while preserving new
  catalog/badges. Source merge is on drop, not a speculative hover mutation.
  Source folder extraction and cancellation are implemented without nested
  folders; only a completed gesture persists structure. Visible root/folder
  cells use the original critically damped spring (frequency 2π/0.25, velocity
  retained on retarget, source stop cutoffs) from their last painted slot; page
  transforms are independent. Canceled drag clears pending/active motion.
  Folder previews now show up to nine icons in source 3×3 geometry, 360 ms
  out-back new group and 300 ms sine pulse/added-thumbnail opacity. The
  original icon-expanded merge plate, contrast rule, two-line label geometry
  and first-line New mark are drawn from the current Toolkit font/layout
  (only a selected visible cell needs the extra height measurement),
  not a guessed text width or icon-corner badge. Local previews never launch applications
  or write user state, and do not dismiss each other on activation.
- Atomic shared TOML and per-provider theme settings; no reading or writing
  old shell-owned personal layout. This is a clean new shared format. A scoped
  directory lock explicitly unlocks before closing (even if another duplicate
  of its open-file description remains temporarily alive); nonblocking CAS
  and stale-state refusal are unchanged.

## Explicit not-yet-qualified boundaries

| Reference requirement | Current boundary / next work |
|---|---|
| Classic primary workarea, correct resting-Dock trim/side anchor, output and scale changes, true outside interception, lock/session owner and one active native surface | Exact pure geometry only. Ordinary window placement and focus are the WM's decision. Standard deactivation may dismiss, but cannot consume a click aimed at another client or guarantee trusted overlay stacking. Need a scoped compositor provider role/authority and output/workarea/current resting Dock wire; never infer from app ID or poll global windows. |
| Actual Classic compositor blur, panel stroke/dividers, precise color/contrast | Original glyphs, base palette and radius; normal Classic requests optional ordinary background blur, not proof of compositor blur. Pixel comparators against original/native capture not run. |
| FullScreen actual wallpaper decode/shrink/blur/dimmer and current output/Dock margins | Responsive metrics and ordinary fullscreen request; neutral palette, no wallpaper scrape/guess. Later explicit read-only wallpaper/workarea/Dock data from compositor. Normal fullscreen is not a privileged desktop layer. |
| Exact search field geometry and behavior on all output scales | Base InputState supplies the editor through the Toolkit search frame. The frame uses the responsive source width; its height/glyph and the native IME still require output-scale qualification. Left/right preserve text caret while field focused. FullScreen intentionally accepts non-Latin first search input rather than retaining upstream ASCII-only bug. Native keyboard/IME replay and translated strings remain unqualified. |
| Folder popup/preview, hover reorder 450ms, edge paging 600ms, merge on drop, original touch/long-press/drag multi-touch ownership | Source folder geometry/timing, dynamic rows, open/close cubic and page tween, real modal pointer/wheel, local GPUI drag timers, extraction/rollback and merge-on-drop are exercised by actual GPUI TestPlatform. GPUI scales actual panel/cell layout instead of the original compositor subtree transform. Source 3×3 preview geometry, folder merge pulses, visible-cell spring, source contrast/selection/first-line New mark and shared dot press/move/opacity/alpha now replay locally. Pixel rounding and actual native wallpaper/blur, offscreen cross-page moving cells, the original 400ms reorder-animation admission window for unrelated catalog changes, native icon-only drag image/hotspot/10px threshold, native raw touch and compositor drag MIME are still not 1:1. GPUI's recognized scroll is not raw touch ownership; pure motion ownership tests are not native multi-touch proof. |
| Exact context menu order and native popup input/keyboard focus; Dock send/remove via sole Dock authority | Functional same-window menu subset; send-to-desktop no-overwrite for registered .desktop entry. No direct Dock pin file edits or fake Dock state; need real owner API. |
| Native launch token, external app-open new badge clear, timeout/unknown launch semantics | Bounded GIO accepted request vs direct handler dispatch, no shell, no unbounded wait. No fabricated activation token or external task registry; must consume compositor's actual launch activation authority and task notifications. |
| Native look-and-feel and system appearance across all sessions | Actual headless GPUI TestPlatform widget draw/input and virtual-time frame replay now cover root and folder navigation, Cyrillic search, Favorites, menu, resize, real internal drag including delayed reorder/edge paging and rollback, normal/preview dismissal, modal folder open/close, dot press/move/alpha and moving-cell hit-testing, merge pulses and actual shaped-label first-line New mark. No native Wayland window, touch, D-Bus delivery, paired pixel capture or hardware proof; [native acceptance contract](native-integration.md) gives precise supervisor/epoch/input boundaries. |

Do not remove the older compositor's launcher or change Dock/compositor provider
selection until both real independent providers pass the native integration and
visual acceptance tests. No other repo has been changed here.
