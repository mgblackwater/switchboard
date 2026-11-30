//! Prints the summary Switchboard shows for a failed `devcontainer up`.
//! Usage: cargo run -p switchboard-core --example summarize -- <stdout-file> <stderr-file>

use switchboard_core::devcontainer::summarize_failure;

fn main() {
    let mut args = std::env::args().skip(1);
    let read = |path: Option<String>| {
        path.and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default()
    };
    let (stdout, stderr) = (read(args.next()), read(args.next()));
    println!("{}", summarize_failure(&stdout, &stderr));
}
