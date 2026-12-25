#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
#[path = "../wigle_import.rs"]
#[rustfmt::skip]
mod wigle_import;

fn main() {
    if let Err(error) = wigle_import::run(std::env::args_os().skip(1)) {
        eprintln!("wigle-import: {error}");
        std::process::exit(2);
    }
}
