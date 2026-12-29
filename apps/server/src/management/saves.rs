use anyhow::{ensure, Context, Result};
use dtnext_ops::save_overview::{self, SquadAccess};
use serde_json::{json, Value};
use std::path::Path;

mod catalog;
mod replay;
mod snapshot;
mod template;

pub use catalog::print_display_catalog;
pub use replay::{decode_replay_stdin, export_replay};
pub use snapshot::print_snapshot;
pub use template::print_maxed_template;

fn validate_snapshot(path: &Path, uid: &str) -> Result<()> {
    ensure!(
        path.is_absolute() && path.is_file(),
        "请选择已有的本地存档快照"
    );
    ensure!(
        !uid.is_empty()
            && uid.len() <= 64
            && uid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "存档 UID 无效"
    );
    Ok(())
}

fn snapshot_scope(path: &Path) -> Result<String> {
    path.canonicalize()?
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("存档路径无效"))
}

fn decode_partition(name: &str, bytes: &[u8]) -> Result<Value> {
    dtnext_json::from_slice(bytes).with_context(|| format!("无法读取 {name} 分区"))
}

enum Source<'a> {
    Snapshot { uid: &'a str, seq: u64 },
    MaxedTemplate,
}

impl Source<'_> {
    fn project(self, status: &Value, troop: &Value, inventory: &Value) -> Value {
        let (source, uid, seq) = match self {
            Self::Snapshot { uid, seq } => ("snapshot", uid, Some(seq)),
            Self::MaxedTemplate => ("template", "1", None),
        };
        let mut view = save_overview::project(status, troop, inventory);
        view["source"] = source.into();
        view["snapshotSeq"] = seq.into();
        view["uid"] = uid.into();
        view["replays"] = json!([]);
        let saved = troop["squads"].as_object().filter(|rows| !rows.is_empty());
        let defaults = (troop.is_object() && saved.is_none()).then(dtnext_state::standard_squads);
        view["squadDefaults"] = defaults.is_some().into();
        view["squads"] = saved.or(defaults.as_ref()).map(|rows| {
            save_overview::squads(Some(rows), &troop["chars"], SquadAccess::ReadOnly)
        }).into();
        view
    }
}

const _: () = assert!(dtnext_state::STANDARD_SQUAD_SLOTS == dtnext_ops::squad::SQUAD_SLOTS);
