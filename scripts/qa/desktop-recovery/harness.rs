use anyhow::{Context, Result, bail, ensure};
use dtnext_data::resources::sha256;
use dtnext_state::PlayerState;
use dtnext_store::{PlayerStore, committed_local_backup, committed_local_player};
use serde_json::{Value, json};
use std::{env, fs::{self, OpenOptions}, io::{self, Write}, path::{Path, PathBuf}, thread, time::Duration};

#[path = "../../crates/dtnext-bin/src/desktop_recovery.rs"]
mod desktop_recovery;
mod fault;

const DB: &str = "state/logs/shard-0/state.redb";
const MAXED_DB: &str = "accounts/players/shard-0/state.redb";
const CACHE: usize = 2 * 1024 * 1024;
const RELEASE: &str = "synthetic-only-2026-12-17";
const PACK: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LIVE_ID: &str = "0123456789abcdef0123456789abcdef";

fn data_dir(maxed: bool) -> PathBuf {
    env::current_dir().unwrap().join(if maxed { MAXED_DB } else { DB })
}

fn synthetic(seed: u64, label: &str) -> Result<PlayerState> {
    PlayerState::from_save_json(&serde_json::to_vec(&json!({
        "status":{"uid":"1","level":seed,"nickName":label},
        "inventory":{"4001":seed*100+7},
        "dungeon":{"stages":{"qa-fixture-only":{"state":3,"completeTimes":11}}},
        "qa":{"label":label,"marker":seed,"private":false}
    }))?)
}

fn seed(seq: u64, label: &str, maxed: bool, live: bool, stamp: bool) -> Result<()> {
    let db = data_dir(maxed);
    fs::create_dir_all(db.parent().unwrap())?;
    let s = synthetic(seq, label)?;
    let store = PlayerStore::redb(&db, CACHE)?;
    let rows = s.snapshot_partitions(true);
    if live {
        let live = synthetic(7, "早一版在线备份·Synthetic-old")?.storage_bytes();
        let index = serde_json::to_vec(&json!([{
            "id":LIVE_ID,"size":live.len(),"createdAt":7,"packageHash":PACK,"checksum":sha256(&live)
        }]))?;
        store.save_player_and_aux_durable("1", seq, &rows, &[],
            &[("ops-backup-index:1".to_string(), index), (format!("ops-backup:{LIVE_ID}:1"), live)])?;
        store.aux_set_durable("other-subsystem:fixture-untouched", b"stay-put")?;
    } else {
        store.save_player_durable("1", seq, &rows, &[])?;
    }
    store.flush_durable(seq)?;
    drop(store);
    if stamp {
        desktop_recovery::stamp(&env::current_dir()?.canonicalize()?, maxed, RELEASE, PACK)?;
    }
    println!("{}",json!({"action":"seed", "db":db, "seq":seq, "label":label, "pack":PACK, "live":live}));
    Ok(())
}

fn examine(maxed: bool) -> Result<Value> {
    let db = data_dir(maxed);
    let (seq, rows) = committed_local_player(&db)?.context("missing committed fixture player")?;
    let checksum = sha256(&fs::read(&db)?);
    let aux = committed_local_backup(&db, None)?.is_some();
    let raw = PlayerState::from_parts(rows)?.storage_bytes();
    let data: Value = dtnext_json::from_slice(&raw)?;
    Ok(json!({"seq":seq,"content":data,"db_sha256":checksum,"playersha":sha256(&raw),"has_live_index":aux,
        "work":env::current_dir()?.canonicalize()?,"db":db}))
}

fn hold(name: &str) -> Result<()> {
    ensure!(matches!(name, "host.lock" | "launcher.lock"), "unexpected lock fixture");
    let f=OpenOptions::new().read(true).write(true).create(true).truncate(false).open(Path::new(name))?;
    f.try_lock()?;
    println!("fixture_lock_held:{name}");
    io::stdout().flush()?;
    thread::sleep(Duration::from_secs(15));
    Ok(())
}

fn main() -> Result<()> {
    // Never let an accidentally invoked seed/examine command point at a live profile.
    let binary = env::current_exe()?.canonicalize()?;
    let base = binary.ancestors().nth(3).context("missing fixture root")?;
    ensure!(base.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.starts_with("dtnext-recovery-qa."))
        && fs::read_to_string(base.join(".dtnext-recovery-qa"))?.trim()=="DTNext Linux synthetic recovery QA"
        && env::current_dir()?.canonicalize()?.starts_with(base.join("tmp")),
        "run this tool from a disposable QA fixture only");
    let args: Vec<_> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--desktop-snapshot") => desktop_recovery::run(args.get(2).context("missing request")?),
        Some("seed") => seed(args.get(2).context("missing seq")?.parse()?,
            args.get(3).context("missing label")?, args.iter().any(|a| a=="--maxed"),
            args.iter().any(|a| a=="--live"), !args.iter().any(|a| a=="--unstamped")),
        Some("examine") => { println!("{}", examine(args.iter().any(|a| a=="--maxed"))?); Ok(()) }
        Some("hold") => hold(args.get(2).context("missing fixture lock")?),
        Some(command) if command.starts_with("fault-") => fault::run(&args),
        _ => bail!("usage: --desktop-snapshot JSON | seed SEQ LABEL | examine | hold LOCK"),
    }
}
