use anyhow::{ensure, Context};
use dtnext_net::multiplay::{read_authority_secret, run_authority};
use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf};

const HELP: &str = "dtnext-match-authority --listen IP:PORT --control LOOPBACK:PORT --state ABSOLUTE_REDB_PATH --secret-env ENV [--frozen-time UNIX_SECONDS]";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut options = BTreeMap::new();
    while let Some(key) = args.next() {
        match key.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" | "-V" => {
                println!("dtnext-match-authority {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--listen" | "--control" | "--state" | "--secret-env" | "--frozen-time" => {
                let value = args
                    .next()
                    .with_context(|| format!("missing value for {key}"))?;
                ensure!(options.insert(key, value).is_none(), "duplicate option");
            }
            _ => anyhow::bail!("unknown option; see --help"),
        }
    }
    let required = |key| {
        options
            .get(key)
            .with_context(|| format!("missing {key}; see --help"))
    };
    let native: SocketAddr = required("--listen")?.parse()?;
    let control: SocketAddr = required("--control")?.parse()?;
    let path = PathBuf::from(required("--state")?);
    let secret = read_authority_secret(required("--secret-env")?)?;
    let frozen_time = options
        .get("--frozen-time")
        .map(|v| v.parse())
        .transpose()?;
    run_authority(native, control, &path, secret, frozen_time).await
}
