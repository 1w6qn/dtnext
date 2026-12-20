//! Linux-only synthetic Redb/DTL3 fixture. Never opens a game/server slot.
use anyhow::{Context, Result, ensure};
use dtnext_data::resources::sha256;
use dtnext_state::PlayerState;
use dtnext_store::{PlayerStore, wal::{AppendDurability, RecoveryPlan, WalWriter, frame_prefix_len,
    pending_records, validate_directory_format, validate_directory_records}};
use serde_json::{Value, json};
use std::{fs, io::{self, Write}, path::{Path, PathBuf}, thread, time::Duration};

const CACHE: usize = 2 * 1024 * 1024;
const OP: u16 = 32000;

fn store_path() -> PathBuf { PathBuf::from("store").join("state.redb") }
fn wal_path() -> &'static Path { Path::new("wal") }
fn open() -> Result<PlayerStore> { PlayerStore::redb(&store_path(), CACHE) }

fn fixture_root() -> Result<()> {
    let work = std::env::current_dir()?.canonicalize()?;
    ensure!(work.parent().and_then(Path::file_name).and_then(|v| v.to_str())
        .is_some_and(|v| v.starts_with("PrivateFaultMount.")),
        "fault fixture must live directly under the disposable private test mount");
    ensure!(fs::read_to_string(".dtnext-fault-synthetic")?.as_str() == "DTNEXT SYNTHETIC FAULT FIXTURE\n",
        "fault fixture is not a disposable synthetic directory");
    Ok(())
}

fn load(store: &PlayerStore, uid: &str) -> Result<(u64, PlayerState)> {
    let (seq, rows) = store.load_player(uid)?.context("missing synthetic player")?;
    Ok((seq, PlayerState::from_parts(rows)?))
}
fn checkpoint(store: &PlayerStore) -> Result<u64> {
    Ok(dtnext_store::decode_seq(store.meta_get("snapshot_seq")?.as_deref())?
        .context("missing snapshot checkpoint")?)
}
fn row(store: &PlayerStore, uid: &str) -> Result<Value> {
    let (seq,mut s)=load(store,uid)?;
    Ok(json!({"uid":uid, "seq":seq,
        "amount":s.get_i64(&["inventory","4001"]).context("missing amount")?,
        "label":s.get_str(&["qa","marker"]).context("missing marker")?}))
}
fn state() -> Result<Value> {
    let store=open()?;
    Ok(json!({"snapshot_seq":checkpoint(&store)?, "players":[row(&store,"1")?,row(&store,"2")?]}))
}
fn snapshot() -> Result<(u64,u64)> {
    let store=open()?;
    Ok((checkpoint(&store)?,store.max_player_seq()?))
}

fn seed() -> Result<()> {
    ensure!(!store_path().exists() && !wal_path().exists(),"fixture already exists");
    fs::create_dir("store")?;
    fs::create_dir(wal_path())?;
    let store=open()?;
    for (uid, n) in [("1",100),("2",200)] {
        let s=PlayerState::from_save_json(&serde_json::to_vec(&json!({
            "status":{"uid":uid},"inventory":{"4001":n},"qa":{"marker":"checkpoint-12"}
        }))?)?;
        store.save_player_durable(uid,12,&s.snapshot_partitions(true),&[])?;
    }
    store.flush_durable(12)?;
    println!("{}",json!({"seeded":true,"state":state_after_drop(store)?}));
    Ok(())
}

fn state_after_drop(store: PlayerStore) -> Result<Value> { drop(store); state() }

fn push(w: &mut WalWriter,uid:&str, amount:u64, label:&str, pad:usize) -> Result<(u64,usize)> {
    let seq=w.seq();
    let value=json!({"uid":uid,"amount":amount,"label":label,"scratch":"x".repeat(pad)});
    let mut frame=vec![0;frame_prefix_len(uid)?];
    frame.extend_from_slice(&serde_json::to_vec(&value)?);
    w.append_frame(42,uid,OP,&mut frame,AppendDurability::Sync)?;
    Ok((seq,frame.len()))
}
fn confirmation(seq:u64,len:usize,uid:&str,amount:u64) -> Result<()> {
    println!("{}",json!({"confirmed":true,"seq":seq,"uid":uid,"amount":amount,"bytes":len}));
    io::stdout().flush()?;
    Ok(())
}

fn decode(record: &dtnext_store::wal::Record) -> Result<Value> {
    ensure!(record.op==OP, "unexpected synthetic operation");
    let body: Value = dtnext_json::from_slice(&record.payload)?;
    ensure!(body["uid"].as_str()==Some(record.uid.as_str()) && matches!(record.uid.as_str(),"1"|"2")
        && body["amount"].as_i64().is_some() && body["label"].as_str().is_some(),
        "not a known synthetic fixture record");
    Ok(body)
}

fn wal_writer(mode:&str) -> Result<()> {
    let (base,max)=snapshot()?;
    let mut r=RecoveryPlan::scan(wal_path(),base,max)?.activate()?;
    let w=&mut r.wal;
    match mode {
        "accept" | "kill" => {
            ensure!(w.seq()==12, "unexpected initial action number");
            let (s,n)=push(w,"1",121,"confirmed-first",0)?;
            confirmation(s,n,"1",121)?;
            if mode=="kill" {
                let (s,n)=push(w,"2",219,"confirmed-before-SIGKILL",0)?;
                confirmation(s,n,"2",219)?;
                println!("before-redb-checkpoint:paused");
                io::stdout().flush()?;
                thread::sleep(Duration::from_secs(20));
            }
        },
        "enospc" => {
            let before=w.seq();
            let e=push(w,"2",999,"must-not-confirm-enospc",48*1024)
                .err().context("disk-full fixture unexpectedly succeeded")?;
            let os=e.chain().find_map(|e| e.downcast_ref::<io::Error>())
                .and_then(io::Error::raw_os_error);
            ensure!(os==Some(28) && before==w.seq(),"{}: unexpected queue position {}",e,w.seq());
            let poisoned=push(w,"2",998,"refused-after-failed-append",0)
                .err().context("failed writer accepted another operation")?;
            ensure!(format!("{poisoned:#}").contains("wal writer is closed"),"unexpected writer state");
            println!("{}",json!({"confirmed":false,"errno":os,"seq_before":before,"seq_after":w.seq(),
                "closed_after_error":true}));
            return Ok(());
        },
        "partial" => {
            println!("before-limited-append:paused");
            io::stdout().flush()?;
            let mut instruction = String::new();
            io::stdin().read_line(&mut instruction)?;
            ensure!(instruction == "go\n", "not instructed to start the disposable write");
            let (s,n)=push(w,"2",999,"must-not-confirm-torn-frame",16*1024)?;
            confirmation(s,n,"2",999)?;
        },
        "next" => {
            let (s,n)=push(w,"2",231,"confirmed-after-recovery",0)?;
            confirmation(s,n,"2",231)?;
        },
        _ => anyhow::bail!("unknown synthetic mode"),
    }
    w.close()?;
    Ok(())
}

fn inspect(activate: bool) -> Result<()> {
    let previous=state()?;
    let (base,max)=snapshot()?;
    validate_directory_format(wal_path())?;
    validate_directory_records(wal_path(),|r|{decode(r)?;Ok(())})?;
    let plan=RecoveryPlan::scan(wal_path(), base,max)?;
    let mut uids: Vec<String>=plan.pending_uids().cloned().collect();
    uids.sort();
    if !activate {
        println!("{}",json!({"repaired":false,"pending":uids,"state":previous}));
        return Ok(());
    }
    let mut r=plan.activate()?;
    let mut applied=Vec::new();
    let store=open()?;
    for uid in uids {
        let (seq, mut s)=load(&store,&uid)?;
        let mut after=seq;
        let list=r.pending.get(&uid).context("lost pending uid")?;
        for next in pending_records(&uid,list,seq) {
            let rec=next?;
            let body=decode(&rec)?;
            let amount=body["amount"].as_i64().unwrap();
            s.inventory_set("4001",amount)?;
            s.set_value(&["qa","marker"],body["label"].clone())?;
            after=rec.seq+1;
            applied.push(json!({"seq":rec.seq,"uid":uid,"amount":amount}));
        }
        store.save_player_durable(&uid,after,&s.snapshot_partitions(true),&[])?;
    }
    let next_seq = r.wal.seq();
    store.flush_durable(next_seq)?;
    r.wal.checkpoint(next_seq)?;
    r.wal.close()?;
    println!("{}",json!({"repaired":true,"next_seq":next_seq,"applied":applied,
        "store_sha256":sha256(&fs::read(store_path())?),"reopened":state_after_drop(store)?}));
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    fixture_root()?;
    match args.get(1).map(String::as_str) {
        Some("fault-seed")=>seed(),
        Some("fault-write")=>wal_writer(args.get(2).context("missing fault mode")?),
        Some("fault-inspect")=>inspect(false),
        Some("fault-recover")=>inspect(true),
        _=>anyhow::bail!("unknown synthetic fault command"),
    }
}
