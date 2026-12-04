use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use dtnext_core::ops_stronghold::{Close, MAX_ROOMS, valid_key};
use serde_json::{Value, json};
use std::{net::SocketAddr, path::PathBuf};

#[derive(Parser)]
#[command(
    name = "dtnext-admin",
    version,
    about = "DoctorateNext local administrator CLI"
)]
struct Cli {
    #[arg(long, global = true, default_value = "127.0.0.1:8444")]
    addr: SocketAddr,
    #[arg(long, global = true, default_value = "run/admin-token")]
    token_file: PathBuf,
    /// Output one JSON line instead of indented JSON.
    #[arg(long, global = true)]
    compact: bool,
    #[command(subcommand)]
    group: Group,
}

#[derive(Subcommand)]
enum Group {
    /// Manage cooperative Stronghold rooms.
    Stronghold {
        #[command(subcommand)]
        action: Stronghold,
    },
}

#[derive(Subcommand)]
enum Stronghold {
    /// List cooperative rooms; pass the returned nextCursor as --after.
    Rooms {
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        after: Option<String>,
    },
    /// Inspect a room by ID, including phase and revision.
    Room { id: String },
    /// Find the cooperative room indexed by player UID.
    Player { uid: String },
    /// Cancel one room without settling it or granting rewards.
    Close {
        id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        scene_id: String,
        #[arg(long)]
        reason: String,
        /// Also allow cancellation beyond building/matchmaking.
        #[arg(long)]
        allow_active: bool,
        /// Confirm cancellation of the named room and revision.
        #[arg(long)]
        confirm: bool,
    },
}

impl Stronghold {
    fn request(self) -> Result<(&'static str, String, Option<Value>)> {
        const BASE: &str = "/admin/v1/stronghold";
        let values = match self {
            Self::Rooms { limit, after } => {
                ensure!(
                    (1..=MAX_ROOMS).contains(&limit),
                    "--limit must be between 1 and {MAX_ROOMS}"
                );
                let mut path = format!("{BASE}/rooms?limit={limit}");
                if let Some(id) = after {
                    ensure!(valid_key(&id), "invalid --after cursor");
                    path.push_str(&format!("&after={id}"));
                }
                ("GET", path, None)
            }
            Self::Room { id } => {
                ensure!(valid_key(&id), "invalid room ID");
                ("GET", format!("{BASE}/rooms/{id}"), None)
            }
            Self::Player { uid } => {
                ensure!(valid_key(&uid), "invalid player UID");
                ("GET", format!("{BASE}/players/{uid}"), None)
            }
            Self::Close {
                id,
                revision,
                scene_id,
                reason,
                allow_active,
                confirm,
            } => {
                ensure!(
                    confirm,
                    "close requires --confirm; inspect the room and pass its current --revision and --scene-id first"
                );
                ensure!(valid_key(&id), "invalid room ID");
                ensure!(valid_key(&scene_id), "invalid scene ID");
                let edit = Close {
                    revision,
                    scene_id,
                    reason,
                    allow_active,
                };
                ensure!(
                    edit.valid(),
                    "reason must be nonempty, single-line and at most 240 UTF-8 bytes"
                );
                (
                    "POST",
                    format!("{BASE}/rooms/{id}/close"),
                    Some(json!(edit)),
                )
            }
        };
        Ok(values)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let Group::Stronghold { action } = cli.group;
    let (method, path, body) = action.request()?;
    let response =
        dtnext_manage::client::request(cli.addr, &cli.token_file, method, &path, body).await?;
    if cli.compact {
        println!("{}", serde_json::to_string(&response)?);
    } else {
        println!("{}", serde_json::to_string_pretty(&response)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_command_requires_confirmation() {
        let cli = Cli::try_parse_from([
            "dtnext-admin",
            "stronghold",
            "close",
            "ac-team-1",
            "--revision",
            "3",
            "--scene-id",
            "ac-scene-1",
            "--reason",
            "stuck",
        ])
        .unwrap();
        let Group::Stronghold { action } = cli.group;
        assert!(action.request().is_err());
    }

    #[test]
    fn pagination_is_bounded_and_close_carries_revision() {
        assert!(
            Stronghold::Rooms {
                limit: 51,
                after: None
            }
            .request()
            .is_err()
        );
        let (_, path, _) = Stronghold::Rooms {
            limit: 7,
            after: Some("ac-room".into()),
        }
        .request()
        .unwrap();
        assert_eq!(path, "/admin/v1/stronghold/rooms?limit=7&after=ac-room");
        let (method, _, body) = Stronghold::Close {
            id: "ac-room".into(),
            revision: 7,
            scene_id: "ac-scene-1".into(),
            reason: "stuck".into(),
            allow_active: false,
            confirm: true,
        }
        .request()
        .unwrap();
        assert_eq!(method, "POST");
        assert_eq!(body.unwrap()["revision"], 7);
    }
}
