//! dots-player: plays videos and music, with media keys. See README.md.

use std::process::ExitCode;

use dots_player::cli::{self, Cli};

fn main() -> ExitCode {
    match cli::parse(std::env::args_os().skip(1)) {
        Ok(Cli::Version) => {
            println!("dots-player {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Cli::Play(_)) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dots-player: {error}\n{}", cli::USAGE);
            ExitCode::from(2)
        }
    }
}
