mod add;
mod cli;
mod icons;
mod order;
mod previews;
mod theme;
mod ui;

slint::include_modules!();

use std::process::ExitCode;

use clap::Parser;

#[derive(Parser)]
#[command(name = "dial", version, about = "All your Linux settings in one place")]
struct Cli {
    /// Open the window with this search already typed.
    #[arg(long)]
    search: Option<String>,
    /// Open at a topic ("appearance"), a page ("appearance/Colores") or a
    /// setting ("kde.kwin/Windows.FocusPolicy").
    #[arg(long)]
    at: Option<String>,
    #[command(subcommand)]
    cmd: Option<cli::Cmd>,
}

fn main() -> ExitCode {
    let args = Cli::parse();
    let result = match args.cmd {
        Some(cmd) => {
            // `dial nav | head` should end quietly, like any other command.
            unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
            cli::run(cmd)
        }
        None => ui::run(ui::Start {
            search: args.search,
            goto: args.at,
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dial: {e}");
            ExitCode::FAILURE
        }
    }
}
