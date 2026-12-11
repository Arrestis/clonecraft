#![cfg_attr(windows, windows_subsystem = "windows")]
use clap::Parser;

fn main() {
    std::process::exit(clonecraft::gui::run(clonecraft::cli::Args::parse()));
}
