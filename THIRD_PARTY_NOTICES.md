# Source provenance and licenses

New launcher source is distributed under BSD-3-Clause; selected catalog and
dependency-preparation adaptations retain the MIT license of Lawn Dock
(Medusa OS contributors). See LICENSE and LICENSES/Medusa-MIT.txt.

- Copyright 2026 Reion Wong <reionwong@gmail.com>, original Cutefish compositor
  BSD-3-Clause. Windowed geometry/behavior reference: exact
  os-medusa/cutefish-compositor b9331feaf41b332672d4f0d4302056552a5a8323,
  `src/shell/launchpad`. FullScreen: cutefishos/cutefish-compositor
  1140e1204f21f9ba75d1221a5c87db1da2d8cf66, same subtree.
- Folder geometry/tween adapted from Copyright 2026 Sacha Grandcolas,
  BSD-3-Clause, `launchpad_folder_view.cpp` in the two exact Cutefish references
  above (windowed blob 4e095d00420cbdcd16d5610385729fee3f62cd30;
  fullscreen blob 24e2198f6911a6c67136c57f517748fdd9a66305).
  Drag timing comes from the same original LaunchpadView and the Lawn Rust
  `launchpad_drag.rs` blob a8eb48c4906eeb13df24336736872b4a018b1716.
  Dot geometry, opacity and alpha port from windowed
  `launchpad_page_indicator.cpp` blob 08290e4235d85370121ff871fe8803685985bc87.
  Preview geometry, text badge and merge pulses use the original
  `launchpad_cell.cpp`, and the visible-cell damped spring uses the Lawn
  `launchpad_tween.rs` blob c1f896b8f3aa57ceb742ecd7aefa259d76d6d00e.
- Current Rust port: os-medusa/lawn-compositor
  86927660c7290623300d660774ddb15ef24648cd,
  `src/shell/launchpad/launchpad_model.rs`, `launchpad_metrics.rs`,
  `launchpad_window.rs`, navigation and tests. BSD-3-Clause.
- Ordinary GPUI reference and original category SVG masks adapted from
  os-medusa/lawn-dock 7ea0aaed56a070ff68ceda13ca33216fafb4884b,
  `src/launchpad.rs` blob 51c024f8b9041d420a51f5c4335b2a0849f9abf6,
  `src/catalog.rs` blob 26a7e15b9e7fa518aa907e6e7362c60f87e31c2e,
  `src/lib.rs` blob 1396b2033509ac24aeb6f6fe2aacb520140fe319.
- Exact unmodified original launchpad.svg blob
  6ccaa433e6c1339ad3885117647fc2aa2d17c33d (BSD-3-Clause) installed
  as shared Launcher icon. Original author preserved under LICENSE.
- Original Lawn Toolkit dependency 05facb22b33c24c1bb4f5f166d25b420b448a989,
  tree 76da5ab999a8280ceb3b409dfbfa5947acc7f0dd, BSD-3-Clause.
  Current builds resolve Toolkit main with `scripts/prepare-deps.sh` (or
  replay a supplied exact snapshot); the script reports its commit and tree.
- GPUI Fast 0.1.24, upstream crates under their own published licenses.
  Dependency resolution started from exact existing Lawn Dock
  Cargo.lock Git blob ee180d4625cada45316327f5a5eccc52195d3002,
  with the regular upstream gpui-fast-linux crate replacing Dock's local
  patched copy (SHA256 6cc51a31e5e6ced7a24010af692016d99c3748c5aaa00873e6f9179dd94e24ec).
  No unpacked GPUI source is vendored. The separate, opt-in native preparation
  uses the exact MIT Lawn Dock patch from os-medusa/lawn-dock
  34de19fb2ebd624425cd6beec36a603be149350d,
  `patches/gpui-fast-linux-0.1.24-dock-native.patch` (SHA256
  eaf8fe78e071f1628e82701afbe971948b21e8d4d6d3b0f533fd4692896478fd),
  plus a Launcher-specific identity accessor. The preparation script is
  adapted from the same Dock revision. Preserve LICENSES/Medusa-MIT.txt,
  upstream GPUI licenses and source notices. The normal Cargo graph still
  uses the published crate; preparation alone does not select the patched crate.
  Downstream binary packaging must include applicable third-party license
  notices from the locked dependencies.


## Consolidated file-level source notices

The following is an exact transcription of the repetitive file-header notices
from the pre-consolidation Lawn Launcher revision
`d4b0287b4efe1d3c496d03ca8c25bc1d51ad5ed7`. Their association with the paths is
preserved. The historical Cutefish attribution records upstream source
provenance, not an assertion that the upstream author wrote the current Rust
implementation. This consolidation neither modifies any license grant nor
reassigns copyright. The original license texts (`LICENSE` and `LICENSES/`)
and distinct third-party source headers remain intact.

### Files

- `scripts/check-cli.sh`

```text
# SPDX-License-Identifier: BSD-3-Clause
```

### Files

- `src/model.rs`

```text
// Copyright 2026 Reion Wong <reionwong@gmail.com>
// Copyright (c) 2026 Medusa OS contributors
// SPDX-License-Identifier: BSD-3-Clause
```

### Files

- `src/cell_motion.rs`
- `src/drag.rs`
- `src/indicator.rs`
- `src/metrics.rs`
- `src/motion.rs`

```text
// Copyright 2026 Reion Wong <reionwong@gmail.com>
// Copyright 2026 Medusa OS contributors
// SPDX-License-Identifier: BSD-3-Clause
```

### Files

- `src/ui.rs`

```text
// Copyright 2026 Reion Wong <reionwong@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
```

### Files

- `selection/src/bus.rs`
- `selection/src/lib.rs`
- `src/appearance.rs`
- `src/bin/classic.rs`
- `src/bin/fullscreen.rs`
- `src/lib.rs`
- `src/navigation.rs`
- `src/provider.rs`
- `src/service.rs`
- `src/ui_replay.rs`

```text
// SPDX-License-Identifier: BSD-3-Clause
```
