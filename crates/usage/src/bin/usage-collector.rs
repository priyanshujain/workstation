use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let directory = std::env::args_os()
        .nth(1)
        .map_or_else(usage::system_directory, PathBuf::from);
    match usage::collect(&directory) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let message = format!("{error:#}");
            let history = usage::History::at(&directory);
            if history.failure().is_none_or(|last| last.message != message) {
                eprintln!("usage-collector: {message}");
            }
            if let Err(error) = history.record_failure(&message) {
                eprintln!("usage-collector: cannot record the failure: {error:#}");
            }
            ExitCode::FAILURE
        }
    }
}
