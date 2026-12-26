// SPDX-License-Identifier: BSD-3-Clause
fn main() {
    if let Err(error) = lawn_launcher::run(lawn_launcher::Variant::FullScreen) {
        eprintln!("lawn-launcher-fullscreen: {error}");
        std::process::exit(1);
    }
}
