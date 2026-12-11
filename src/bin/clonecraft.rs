use clap::Parser;

fn main() {
    let args = clonecraft::cli::Args::parse();
    #[cfg(feature = "gui")]
    if args.gui || args.screenshot.is_some() {
        std::process::exit(clonecraft::gui::run(args));
    }
    #[cfg(not(feature = "gui"))]
    if args.gui || args.screenshot.is_some() {
        eprintln!("clonecraft: this is the command-line-only build");
        std::process::exit(2);
    }
    std::process::exit(clonecraft::cli::main(args));
}
