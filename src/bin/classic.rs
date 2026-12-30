fn main() {
    if let Err(error) = lawn_launcher::run(lawn_launcher::Variant::Classic) {
        eprintln!("lawn-launcher-classic: {error}");
        std::process::exit(1);
    }
}
