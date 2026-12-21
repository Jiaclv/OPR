//! rustc wrapper for this project. See docs/ARCHITECTURE.md, "Windows GNU toolchain".
//!
//! rustc needs a working `dlltool.exe` to link `raw-dylib` libraries (windows-sys
//! uses them; tokio and many other crates depend on windows-sys). The GNU dlltool
//! bundled with the rustup windows-gnu toolchain cannot run on its own: it shells
//! out to an `as.exe` assembler that rustup does not ship. This directory holds a
//! complete portable MinGW-w64 (`..\mingw64\bin`: gcc, binutils with as and
//! dlltool), and rustc only finds those tools on PATH. The wrapper therefore
//! prepends them to PATH for the rustc process only, then runs the real rustc with
//! the same arguments and exit status. Nothing outside the project is modified.
//!
//! Build it with porting\toolchain\build.cmd (plain rustc, no dependencies).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{self, Command};

fn real_rustc() -> PathBuf {
    if let Some(p) = std::env::var_os("ODOO_RUSTC") {
        return PathBuf::from(p);
    }
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".cargo")));
    if let Some(dir) = cargo_home {
        let p = dir.join("bin").join("rustc.exe");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("rustc")
}

fn tool_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            let mingw = dir.join("..").join("mingw64").join("bin");
            if mingw.is_dir() {
                dirs.push(mingw);
            }
        }
    }
    dirs
}

fn main() {
    let mut path = OsString::new();
    for dir in tool_dirs() {
        path.push(&dir);
        path.push(";");
    }
    path.push(std::env::var_os("PATH").unwrap_or_default());

    let status = Command::new(real_rustc())
        .args(std::env::args_os().skip(1))
        .env("PATH", path)
        .status();
    match status {
        Ok(s) => match s.code() {
            // process::exit keeps the full 32-bit code (ExitCode truncates to 8 bits).
            Some(c) => process::exit(c),
            None => process::exit(1),
        },
        Err(e) => {
            eprintln!("rustc-wrap: cannot start rustc: {e}");
            process::exit(1)
        }
    }
}
