//! Puts the ONNX Runtime library and its licence texts into a folder. Used by
//! `scripts/package-release.sh`.
//!
//! `cargo run -p mg-separate --example install_runtime -- <folder>`

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(folder) = std::env::args_os().nth(1) else {
        eprintln!("usage: install_runtime <folder>");
        return ExitCode::from(2);
    };
    match mg_separate::runtime::install(Path::new(&folder), &mut |_| {}) {
        Ok(library) => {
            println!("{}", library.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
