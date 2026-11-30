//! Command-line entry point. The logic lives in the core crate; this file
//! only connects it to the terminal.

use std::io::Write;
use std::path::Path;

use switchboard_core::Os;

pub fn run(args: &[String], os: Os, root: &Path) -> i32 {
    let version = env!("CARGO_PKG_VERSION");
    let (mut out, mut err) = console::streams();
    let code = switchboard_core::cli::main(args, os, root, version, &mut out, &mut err);
    let _ = out.flush();
    let _ = err.flush();
    code
}

#[cfg(not(windows))]
mod console {
    use std::io::Write;

    pub fn streams() -> (Box<dyn Write>, Box<dyn Write>) {
        (Box::new(std::io::stdout()), Box::new(std::io::stderr()))
    }
}

/// Release builds on Windows are "GUI" programs, which start without a
/// console. To print anything, the process has to attach to the console of
/// the terminal that started it.
#[cfg(windows)]
mod console {
    use std::fs::OpenOptions;
    use std::io::Write;

    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
        fn GetStdHandle(std_handle: u32) -> isize;
    }

    /// True when output was redirected to a file or a pipe by the caller.
    fn redirected(handle: u32) -> bool {
        let h = unsafe { GetStdHandle(handle) };
        h != 0 && h != -1
    }

    fn stream(handle: u32, std: Box<dyn Write>) -> Box<dyn Write> {
        // Keep a pipe or file redirect; otherwise write to the console itself.
        if redirected(handle) {
            return std;
        }
        match OpenOptions::new().write(true).open("CONOUT$") {
            Ok(console) => Box::new(console),
            Err(_) => std,
        }
    }

    pub fn streams() -> (Box<dyn Write>, Box<dyn Write>) {
        let out_redirected = redirected(STD_OUTPUT_HANDLE);
        let err_redirected = redirected(STD_ERROR_HANDLE);
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
        let out: Box<dyn Write> = if out_redirected {
            Box::new(std::io::stdout())
        } else {
            stream(STD_OUTPUT_HANDLE, Box::new(std::io::stdout()))
        };
        let err: Box<dyn Write> = if err_redirected {
            Box::new(std::io::stderr())
        } else {
            stream(STD_ERROR_HANDLE, Box::new(std::io::stderr()))
        };
        (out, err)
    }
}
