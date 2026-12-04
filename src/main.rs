mod api;
mod app;
mod cli;
mod config;
mod core;
mod event;
mod format;
mod os;
mod themes;
mod ui;

use std::{io, panic, process::ExitCode};

use api::client::ApiClient;
use app::App;
use clap::{CommandFactory, Parser, error::ErrorKind};
use color_eyre::{
    Result,
    eyre::{WrapErr, eyre},
};
use config::{Config, Overrides, Profiles};
use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
};
use tokio::sync::mpsc;
use tracing::level_filters::LevelFilter;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// Terminal UI for the Clash / mihomo External Controller.
#[derive(Debug, Parser)]
#[command(version, long_version = env!("TABBY_LONG_VERSION"), about)]
struct Cli {
    #[command(flatten)]
    overrides: Overrides,
    /// 以紧凑 JSON 输出命令结果
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<cli::Command>,
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    if let Some(command) = cli.command {
        return Ok(cli::run(command, &cli.overrides, cli.json).await);
    }
    if cli.json {
        Cli::command()
            .error(ErrorKind::MissingSubcommand, "--json 需要子命令")
            .exit();
    }
    run_tui(&cli.overrides).await?;
    Ok(ExitCode::SUCCESS)
}

async fn run_tui(overrides: &Overrides) -> Result<()> {
    color_eyre::install()?;
    let dirs = config::Dirs::current();
    init_logging(dirs.as_ref())?;
    let path = dirs.as_ref().map(config::Dirs::config_file);
    let last_controller_path = dirs.as_ref().map(config::Dirs::last_controller_file);
    let mut file = Config::load(path.as_deref())?;
    file.open_core(dirs.as_ref().map(|dirs| dirs.data.as_path()))?;
    if let Some(path) = &last_controller_path {
        file.load_last_controller(path);
    }
    let settings = file.resolve(overrides)?;
    let picker = themes::Picker {
        dir: dirs.as_ref().map(config::Dirs::themes),
        config: path.clone(),
        ..themes::Picker::default()
    };
    let theme = themes::load(&settings.theme, picker.dir.as_deref())?;
    let profiles = Profiles {
        path,
        last_controller_path,
        ..file.profiles(overrides, &settings)
    };
    tracing::info!(
        profile = %settings.profile,
        url = %settings.url,
        theme = %settings.theme,
        "starting tabby {}",
        env!("TABBY_LONG_VERSION"),
    );
    let client = ApiClient::new(&settings.url, settings.secret.as_deref())?;
    let (msg_tx, msg_rx) = mpsc::channel(event::MSG_BUFFER);

    let mouse = settings.mouse;
    let mut terminal = ratatui::init();
    if mouse {
        if let Err(err) = execute!(io::stdout(), EnableMouseCapture) {
            ratatui::restore();
            return Err(err).wrap_err("cannot turn on mouse reporting");
        }
        release_mouse_on_panic();
    }
    let result = match terminal.size() {
        Ok(size) => {
            let mut app = App::new(settings, theme, client, msg_tx, size, profiles, picker);
            app.start();
            event::run(&mut terminal, &mut app, msg_rx).await
        }
        Err(err) => Err(err.into()),
    };
    if mouse && let Err(err) = execute!(io::stdout(), DisableMouseCapture) {
        tracing::warn!("cannot turn off mouse reporting: {err}");
    }
    ratatui::restore();
    result
}

/// Makes a panic turn mouse reporting off before anything else: the hook
/// `ratatui::init` installed restores the screen but leaves it on, and the
/// shell would then receive the pointer's escape sequences as input.
fn release_mouse_on_panic() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        // Nothing can be done about a failure while panicking.
        let _ = execute!(io::stdout(), DisableMouseCapture);
        previous(info);
    }));
}

/// Sends tracing output to `tabby.log` in the state directory (stdout belongs
/// to the TUI), and records panics there too.
///
/// Filtering follows `RUST_LOG`, defaulting to `info`.
fn init_logging(dirs: Option<&config::Dirs>) -> Result<()> {
    let dir = &dirs
        .ok_or_else(|| eyre!("cannot determine the home directory"))?
        .state;
    let file = RollingFileAppender::builder()
        .rotation(Rotation::NEVER)
        .filename_prefix("tabby.log")
        .build(dir)
        .wrap_err_with(|| format!("cannot open log file in {}", dir.display()))?;
    tracing_subscriber::fmt()
        .with_writer(file)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();

    // Installed before `ratatui::init`, which wraps it to restore the terminal first.
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        previous(info);
    }));
    Ok(())
}
