//! The settings window's own program: black_cat is installed setgid, and GTK refuses to run in such a program.
#![expect(dead_code, reason = "the shared modules also hold what only the engine uses")]

mod config;
mod keys;
mod status;
mod window;

fn main() -> std::process::ExitCode {
    window::run().into()
}
