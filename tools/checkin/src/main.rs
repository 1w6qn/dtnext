mod config;
mod data;
mod protocol;
mod run;
mod tasks;
mod web;

fn main() -> anyhow::Result<()> {
    run::main()
}
