# Source provenance and licenses

New launcher source is distributed under BSD-3-Clause; selected catalog and
dependency-preparation adaptations retain the MIT license of Lawn Dock
(Medusa OS contributors). See LICENSE and LICENSES/Medusa-MIT.txt.

- Copyright 2026 Reion Wong <reionwong@gmail.com>, original Cutefish compositor
  BSD-3-Clause. Windowed geometry/behavior reference: exact
  os-medusa/cutefish-compositor b9331feaf41b332672d4f0d4302056552a5a8323,
  `src/shell/launchpad`. FullScreen: cutefishos/cutefish-compositor
  1140e1204f21f9ba75d1221a5c87db1da2d8cf66, same subtree.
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
- Lawn Toolkit dependency 05facb22b33c24c1bb4f5f166d25b420b448a989,
  tree 76da5ab999a8280ceb3b409dfbfa5947acc7f0dd, BSD-3-Clause.
- GPUI Fast 0.1.24, upstream crates under their own published licenses.
  Dependency resolution started from exact existing Lawn Dock
  Cargo.lock Git blob ee180d4625cada45316327f5a5eccc52195d3002,
  with the regular upstream gpui-fast-linux crate replacing Dock's local
  patched copy (SHA256 6cc51a31e5e6ced7a24010af692016d99c3748c5aaa00873e6f9179dd94e24ec).
  No GPUI source or local patch is vendored into this repository.
  Downstream binary packaging must include applicable third-party license
  notices from the locked dependencies.
