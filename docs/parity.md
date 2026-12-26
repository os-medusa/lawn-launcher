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
  menu, context folder and Favorites actions, simple in-window pointer
  drag/drop, new-app badge. Desktop link for registered non-Bundle
  desktop entry refuses overwrite. Local previews never launch applications
  or write user state, and do not dismiss each other on activation.
- Atomic shared TOML and per-provider theme settings; no reading or writing
  old shell-owned personal layout. This is a clean new shared format.

## Explicit not-yet-qualified boundaries

| Reference requirement | Current boundary / next work |
|---|---|
| Classic primary workarea, correct resting-Dock trim/side anchor, output and scale changes, true outside interception, lock/session owner and one active native surface | Exact pure geometry only. Ordinary window placement and focus are the WM's decision. Standard deactivation may dismiss, but cannot consume a click aimed at another client or guarantee trusted overlay stacking. Need a scoped compositor provider role/authority and output/workarea/current resting Dock wire; never infer from app ID or poll global windows. |
| Actual Classic compositor blur, panel stroke/dividers, precise color/contrast | Original glyphs, base palette and radius; normal Classic requests optional ordinary background blur, not proof of compositor blur. Pixel comparators against original/native capture not run. |
| FullScreen actual wallpaper decode/shrink/blur/dimmer and current output/Dock margins | Responsive metrics and ordinary fullscreen request; neutral palette, no wallpaper scrape/guess. Later explicit read-only wallpaper/workarea/Dock data from compositor. Normal fullscreen is not a privileged desktop layer. |
| Exact search field geometry and behavior on all output scales | Real pinned Toolkit field with native IME; its intrinsic 200×35 dimensions do not yet match responsive source field width/height. Left/right preserve text caret while field focused. FullScreen intentionally accepts non-Latin first search input rather than retaining upstream ASCII-only bug. Native keyboard/IME replay and translated strings remain unqualified. |
| Folder popup, folder preview exact geometry/tween; drag hover merge 450ms, edge paging 600ms, page settling and original touch/flick/swipe/velocity/animation; multi-touch ownership | Real folders and simplified same-window mouse drag/drop and wheel/keyboard paging. No claimed native touch or compositor drag MIME, no delayed merge/edge drag or native animations yet. |
| Exact context menu order and native popup input/keyboard focus; Dock send/remove via sole Dock authority | Functional same-window menu subset; send-to-desktop no-overwrite for registered .desktop entry. No direct Dock pin file edits or fake Dock state; need real owner API. |
| Native launch token, external app-open new badge clear, timeout/unknown launch semantics | Bounded GIO accepted request vs direct handler dispatch, no shell, no unbounded wait. No fabricated activation token or external task registry; must consume compositor's actual launch activation authority and task notifications. |
| Native look-and-feel and system appearance across all sessions | Source-level core proofs and native build evidence only; actual Wayland window, touch, D-Bus delivery, paired visual capture and hardware behavior require a real suitable native session. No historical screenshot or synthetic model result counted as physical verification. |

Do not remove the older compositor's launcher or change Dock/compositor provider
selection until both real independent providers pass the native integration and
visual acceptance tests. No other repo has been changed here.
