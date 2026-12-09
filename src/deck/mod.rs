mod artwork;
mod client;
mod input;
mod runtime;
mod state;
#[cfg(test)]
mod tests;
mod ui;

use std::time::Duration;

use crate::persist;
use crate::theme::ThemePreset;

const EXIT_OK: i32 = 0;
const EXIT_RUNTIME: i32 = 1;
const EXIT_USAGE: i32 = 2;
const RUNTIME_SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

pub const USAGE: &str = "\
Usage: ytt deck [OPTIONS]

Open the compact side-pane player deck attached to a running ytt / ytt daemon.
Automatically starts the headless daemon if no player is running.

Options:
      --no-art           Hide album artwork thumbnail
      --no-visualizer    Disable animated equalizer bars
      --no-auto-start    Stay on the standby card instead of starting the daemon
      --resume           Resume the last saved session when auto-starting the daemon
      --theme <preset>   Override theme preset (e.g. default, gruvbox, nord, rose_pine)
  -h, --help             Show this help
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckOptions {
    pub show_art: bool,
    pub show_visualizer: bool,
    pub auto_start: bool,
    pub resume: bool,
    pub theme_override: Option<String>,
}

impl Default for DeckOptions {
    fn default() -> Self {
        Self {
            show_art: true,
            show_visualizer: true,
            auto_start: true,
            resume: false,
            theme_override: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParseError {
    Usage,
    Invalid(String),
}

fn parse_args(args: &[String]) -> Result<DeckOptions, ParseError> {
    let mut opts = DeckOptions::default();
    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "-h" | "--help" => return Err(ParseError::Usage),
            "--no-art" => opts.show_art = false,
            "--no-visualizer" => opts.show_visualizer = false,
            "--no-auto-start" => opts.auto_start = false,
            "--auto-start" => opts.auto_start = true,
            "--resume" => opts.resume = true,
            "--theme" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err(ParseError::Invalid(
                        "--theme requires a preset name".to_owned(),
                    ));
                };
                let Some(preset) = ThemePreset::from_id(value)
                    .or_else(|| ThemePreset::from_id(&value.replace('-', "_")))
                else {
                    return Err(ParseError::Invalid(format!(
                        "unknown theme preset `{value}`"
                    )));
                };
                opts.theme_override = Some(preset.id().to_owned());
            }
            other => {
                return Err(ParseError::Invalid(format!(
                    "unknown option `{other}` (try `ytt deck --help`)"
                )));
            }
        }
        idx += 1;
    }
    Ok(opts)
}

pub fn run_cli(args: &[String]) -> i32 {
    let options = match parse_args(args) {
        Ok(opts) => opts,
        Err(ParseError::Usage) => {
            print!("{USAGE}");
            return EXIT_OK;
        }
        Err(ParseError::Invalid(message)) => {
            eprintln!("ytt deck: {message}");
            return EXIT_USAGE;
        }
    };

    let persistence_access = match persist::initialize_persistence_reader() {
        Ok(access) => access,
        Err(error) => {
            eprintln!("ytt deck: {error}");
            return EXIT_RUNTIME;
        }
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(512 * 1024)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(error) => {
            eprintln!("ytt deck: could not start runtime: {error}");
            return EXIT_RUNTIME;
        }
    };

    let result = rt.block_on(runtime::run(options, persistence_access));
    rt.shutdown_timeout(RUNTIME_SHUTDOWN_GRACE);
    match result {
        Ok(()) => EXIT_OK,
        Err(error) => {
            eprintln!("ytt deck: {error:#}");
            EXIT_RUNTIME
        }
    }
}
