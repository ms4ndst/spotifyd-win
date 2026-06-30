#![cfg_attr(windows, windows_subsystem = "windows")]

use crate::config::{APP_NAME, CliConfig, ExecutionMode};
use clap::Parser;
use color_eyre::eyre::{self, Context};
use fern::colors::ColoredLevelConfig;
use log::{LevelFilter, info, trace};
use oauth::run_oauth;
use std::{fs, path::PathBuf};
use tokio::runtime::Runtime;

mod config;
mod error;
mod main_loop;
mod no_mixer;
mod oauth;
mod process;
mod setup;
mod utils;

#[cfg(windows)]
mod service;

#[derive(Copy, Clone)]
pub(crate) enum LogTarget {
    Terminal,
    File,
}

fn log_file_path() -> eyre::Result<PathBuf> {
    let dirs = directories::BaseDirs::new()
        .ok_or_else(|| eyre::eyre!("failed to determine BaseDirs"))?;
    let mut p = dirs.data_local_dir().to_path_buf();
    p.push(APP_NAME);
    fs::create_dir_all(&p).wrap_err("failed to create log directory")?;
    p.push("spotifyd-win.log");
    Ok(p)
}

pub(crate) fn setup_logger(log_target: LogTarget, verbose: u8) -> eyre::Result<()> {
    let log_level = match verbose {
        0 => LevelFilter::Info,
        1 => LevelFilter::Debug,
        2.. => LevelFilter::Trace,
    };

    let mut logger = fern::Dispatch::new().level(log_level);
    if verbose == 0 {
        logger = logger.level_for("symphonia_format_ogg::demuxer", LevelFilter::Warn);
    }

    let logger = match log_target {
        LogTarget::Terminal => {
            let colors = ColoredLevelConfig::new();
            logger
                .format(move |out, message, record| {
                    let target = if verbose > 0 { format!(" {}", record.target()) } else { String::new() };
                    out.finish(format_args!("[{}{}] {}", colors.color(record.level()), target, message))
                })
                .chain(std::io::stdout())
        }
        LogTarget::File => {
            let log_file = log_file_path()?;
            let file = fs::OpenOptions::new().create(true).append(true).open(&log_file)
                .wrap_err_with(|| format!("failed to open {log_file:?}"))?;
            logger
                .format(|out, message, record| {
                    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
                    out.finish(format_args!("{ts} [{}] {} {}", record.level(), record.target(), message))
                })
                .chain(file)
        }
    };
    logger.apply().wrap_err("logger init failed")
}

// Built with `windows_subsystem = "windows"` so Task Scheduler / Startup-folder
// launches don't allocate a console window. When launched from a terminal we
// reattach to the parent's console so `authenticate`, `--help`, and foreground
// runs still produce visible output.
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
        STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };

    unsafe fn handle_is_unset(std_handle: u32) -> bool {
        let h = unsafe { GetStdHandle(std_handle) };
        h.is_null() || h == INVALID_HANDLE_VALUE
    }

    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        let need_out = handle_is_unset(STD_OUTPUT_HANDLE);
        let need_err = handle_is_unset(STD_ERROR_HANDLE);
        let need_in = handle_is_unset(STD_INPUT_HANDLE);
        if !(need_out || need_err || need_in) {
            return;
        }
        let conout: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        let conin: Vec<u16> = "CONIN$\0".encode_utf16().collect();
        if need_out || need_err {
            let out = CreateFileW(
                conout.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if out != INVALID_HANDLE_VALUE {
                if need_out {
                    SetStdHandle(STD_OUTPUT_HANDLE, out);
                }
                if need_err {
                    SetStdHandle(STD_ERROR_HANDLE, out);
                }
            }
        }
        if need_in {
            let inp = CreateFileW(
                conin.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if inp != INVALID_HANDLE_VALUE {
                SetStdHandle(STD_INPUT_HANDLE, inp);
            }
        }
    }
}

fn main() -> eyre::Result<()> {
    #[cfg(windows)]
    attach_parent_console();
    color_eyre::install().wrap_err("error reporting init failed")?;
    let cli_config = CliConfig::parse();

    match cli_config.mode {
        None => run_foreground(cli_config),
        Some(ExecutionMode::Authenticate { oauth_port }) => run_oauth(cli_config, oauth_port),
        #[cfg(windows)]
        Some(ExecutionMode::InstallService { auto_start }) => {
            setup_logger(LogTarget::Terminal, cli_config.verbose)?;
            service::install(auto_start)
        }
        #[cfg(windows)]
        Some(ExecutionMode::UninstallService) => {
            setup_logger(LogTarget::Terminal, cli_config.verbose)?;
            service::uninstall()
        }
        #[cfg(windows)]
        Some(ExecutionMode::RunService) => service::run_as_service(),
        #[cfg(not(windows))]
        Some(_) => Err(eyre::eyre!("service subcommands are only supported on Windows")),
    }
}

/// Foreground run — used when the user launches the binary directly.
/// Shuts down on Ctrl-C.
fn run_foreground(mut cli_config: CliConfig) -> eyre::Result<()> {
    setup_logger(LogTarget::Terminal, cli_config.verbose)?;
    cli_config.load_config_file_values().wrap_err("could not load the config file")?;
    trace!("{cli_config:?}");

    let internal = config::get_internal_config(cli_config);

    let runtime = Runtime::new().unwrap();
    runtime.block_on(async {
        let state = setup::initial_state(internal)?;
        state.run(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("Ctrl-C received, shutting down…");
        }).await
    })
}

/// Service run — used when the SCM has handed us a stop channel.
/// `shutdown_rx` fires when the SCM tells us to stop.
#[cfg(windows)]
pub(crate) fn run_service_inner(shutdown_rx: std::sync::mpsc::Receiver<()>) -> eyre::Result<()> {
    // In service mode there is no terminal; log to file instead.
    let mut cli_config = CliConfig::default();
    // Service-mode arguments aren't passed through clap; load the config file directly.
    setup_logger(LogTarget::File, 0)?;
    cli_config.load_config_file_values().wrap_err("could not load the config file")?;
    info!("spotifyd-win service starting");

    let internal = config::get_internal_config(cli_config);

    let runtime = Runtime::new().unwrap();
    runtime.block_on(async move {
        let state = setup::initial_state(internal)?;
        // Bridge the std::sync::mpsc receiver onto an async oneshot.
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        std::thread::spawn(move || {
            let _ = shutdown_rx.recv();
            let _ = tx.send(());
        });
        state.run(async {
            let _ = rx.await;
            info!("SCM stop received, shutting down…");
        }).await
    })?;

    info!("spotifyd-win service stopped");
    Ok(())
}
