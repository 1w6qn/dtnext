//! Isolated graphics-off Unity worker; never starts the installed game executable.
use anyhow::Result;
use clap::{Parser, error::ErrorKind};
use std::path::PathBuf;

#[derive(Parser)]
struct Args {
    /// Run the in-process network/process guard checks, without loading Unity.
    #[arg(long)]
    self_test: bool,
    /// Main-thread Lua probe; coroutine.yield() waits for the next pump callback.
    #[arg(long)]
    script: Option<PathBuf>,
    #[arg(long, default_value = "worker-report.json")]
    report: PathBuf,
    /// Wall-clock limit; above 120 seconds requires a scripted owned worker.
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(2..=300))]
    timeout_seconds: u64,
    /// End only this process after its task report is durably written.
    #[arg(long)]
    owned_process_exit: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if args.timeout_seconds > 120 && (args.script.is_none() || !args.owned_process_exit || args.self_test) {
        clap::Error::raw(
            ErrorKind::ArgumentConflict,
            "timeouts above 120 seconds require --script and --owned-process-exit (without --self-test)",
        )
        .exit();
    }
    #[cfg(windows)]
    {
        il2cpp_bridge::windows::worker::run(
            args.self_test,
            args.script.as_deref(),
            &args.report,
            args.timeout_seconds,
            args.owned_process_exit,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        anyhow::bail!("The supplied client runtime is Windows x64 only")
    }
}
