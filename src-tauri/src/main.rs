#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod desktop;
mod launch;
mod proxy_check;
mod settings;
mod startup;
mod tray_popup;
mod win;

use cli::{DesktopMode, Options};
use launch::{Operation, Outcome};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if cli::is_startup_migration(&args) {
        return match startup::Registration::for_current_user()
            .and_then(|registration| registration.transfer_for_install())
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(1)
            }
        };
    }
    let result = if let Some(mode) = DesktopMode::from_args(&args) {
        run_desktop(mode)
    } else {
        run_cli(&args)
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            if cli::is_diagnostic(&args) {
                eprintln!("{error}");
            } else {
                win::message(&error, true);
            }
            ExitCode::from(2)
        }
    }
}

fn run_desktop(mode: DesktopMode) -> Result<u8, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    if let Some(instance) =
        win::DesktopInstance::acquire(mode, &executable).map_err(|error| error.to_string())?
    {
        desktop::run(mode, &instance)
            .map_err(|error| format!("无法运行 Codex Proxy Launcher。\n{error}"))?;
    }
    Ok(0)
}

fn run_cli(args: &[String]) -> Result<u8, String> {
    let options = Options::parse(args)?;
    if options.help {
        if options.self_test {
            println!("{}", cli::HELP);
        } else {
            win::message(cli::HELP, false);
        }
        return Ok(0);
    }
    if options.self_test {
        println!("PASS: Rust launcher arguments verified.");
        println!("Proxy: {}", options.proxy);
        println!("AppId: {}", options.app_id);
        println!(
            "Restart running: {}",
            if options.restart_running {
                "enabled"
            } else {
                "disabled"
            }
        );
        println!("No application was activated.");
        return Ok(0);
    }

    match launch::execute(Operation::Launch {
        proxy: options.proxy,
        app_id: options.app_id,
        restart: options.restart_running,
    }) {
        Ok(outcome) => {
            match outcome {
                Outcome::AlreadyRunning => win::message(
                    "Codex 已在运行。请保存工作，在任务管理器中结束 Codex、ChatGPT 及相关进程，然后重新运行启动器。",
                    false,
                ),
                Outcome::Busy => {
                    win::message("另一个启动器正在处理启动或清理请求。请稍后重试。", false)
                }
                _ => {}
            }
            Ok(outcome.exit_code())
        }
        Err(error) => {
            win::message(&format!("启动失败。\n\n{error}"), true);
            Ok(1)
        }
    }
}
