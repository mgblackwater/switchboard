//! Writes the dev container template into a folder.
//! Usage: cargo run -p switchboard-core --example scaffold -- <folder> [--no-firewall]

use std::path::PathBuf;

use switchboard_core::template::{scaffold, Options};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(folder) = args.next() else {
        eprintln!("usage: scaffold <folder> [--no-firewall]");
        std::process::exit(2);
    };
    let options = Options {
        firewall: !args.any(|a| a == "--no-firewall"),
        ..Options::default()
    };
    match scaffold(&PathBuf::from(folder), &options, false) {
        Ok(files) => files.iter().for_each(|f| println!("{}", f.display())),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
