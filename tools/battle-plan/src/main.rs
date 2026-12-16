fn main() -> anyhow::Result<()> {
    dtnext_planner::cli::run_from(std::env::args_os())
}
