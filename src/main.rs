use std::io::{self, Write as _};
use std::process::ExitCode;

use nnf::traits::Render as _;

use crate::config::Config;
use crate::errors::GenericError;
use crate::evaluate::traits::Evaluate;
use crate::run::search;

pub mod config;
pub mod errors;
pub mod evaluate;
pub mod parse;
pub mod run;
pub mod walk;

pub mod r#macro;
#[cfg(test)]
pub mod test_utils;

fn main() -> ExitCode {
    let config = match Config::build() {
        Ok(config) => config,
        Err(error) => {
            let _ =
                writeln!(io::stderr().lock(), "Failed to build configuration: {error}");
            return ExitCode::FAILURE;
        }
    };

    match run(config) {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "fgr: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(config: Config) -> io::Result<ExitCode> {
    if let Some(walk) = config.walk {
        return search(walk, config.execution_manager, config.print0);
    }

    let expression = config.execution_manager.expression();
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{expression}")?;
    writeln!(stdout, "{}", expression.render())?;
    stdout.flush()?;
    Ok(ExitCode::SUCCESS)
}
