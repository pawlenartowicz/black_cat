mod access;
mod config;
mod detect;
mod engine;
mod keys;
mod status;
mod tray;
mod uinput;

use std::os::unix::process::CommandExt;
use std::process::ExitCode;

const HELP: &str = "Usage: black_cat [OPTION]

Blocks a keyboard while a cat walks on it. Without an option, starts
black_cat in the tray; it keeps running until you quit it.

  --settings   open the settings window
  --quit       stop the running black_cat (the keyboards are released)
  -h, --help   show this help
";

fn main() -> ExitCode {
    if let Err(e) = access::init() {
        eprintln!("black_cat: cannot put the input group aside: {e}");
        return ExitCode::FAILURE;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => run(),
        ["--settings"] => {
            eprintln!("black_cat: cannot open the settings: {}", tray::settings_command().exec());
            ExitCode::FAILURE
        }
        ["--quit"] => {
            if status::quit_running() {
                ExitCode::SUCCESS
            } else {
                eprintln!("black_cat is not running");
                ExitCode::FAILURE
            }
        }
        ["-h" | "--help"] => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("black_cat: unknown option\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

fn run() -> ExitCode {
    let _lock = match status::lock_instance() {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            eprintln!("black_cat is already running");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("black_cat: cannot create its runtime directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
    match rt.block_on(engine::run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("black_cat: {e:#}");
            ExitCode::FAILURE
        }
    }
}
