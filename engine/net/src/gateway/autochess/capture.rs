//! Explicitly opted in, offline-only capture of accepted solo round settlements.
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::Mutex,
};

use dtnext_rules::autochess::data::is_regulation_version;
use serde_json::{json, Value};

pub(super) struct Capture(Mutex<File>);

impl Capture {
    pub(super) fn open(loopback: bool) -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("DTNEXT_STRONGHOLD_NATIVE_CAPTURE") else {
            return Ok(None);
        };
        if !loopback {
            return Err(io::Error::other(
                "native capture requires a loopback-bound listener",
            ));
        }
        if !Path::new(&path).is_absolute() {
            return Err(io::Error::other(
                "native capture requires an absolute output path",
            ));
        }
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map(|file| Some(Self(Mutex::new(file))))
    }

    pub(super) fn record(&self, old: &Value, new: &Value, report: &Value) -> io::Result<()> {
        let Some(round) = report["round"]
            .as_u64()
            .filter(|round| (1..=3).contains(round))
        else {
            return Ok(());
        };
        if old["modeId"] != "mode_single_funny"
            || !old["versionId"].as_str().is_some_and(is_regulation_version)
            || old["phase"] != "battle"
            || old["round"].as_u64() != Some(round)
            || report["fromRejoin"] != false
            || new["sceneId"] != old["sceneId"]
            || !(new["phase"] == "finished" || new["passRound"].as_u64() == Some(round))
            || new == old
        {
            return Ok(());
        }
        let Some(plan) = old["enemyPlan"].as_array() else {
            return Ok(());
        };
        let wave: Vec<_> = plan
            .iter()
            .filter(|row| row["round"].as_u64() == Some(round))
            .collect();
        // Do not persist a whole snapshot: it also contains identity, profile and room information.
        let record = json!({
            "schema": "dtnext-stronghold-accepted-solo-round-v1",
            "source": "accepted-loopback-client-report",
            "activity": "act3autochess", "version": old["versionId"], "mode": old["modeId"],
            "contentHash": old["contentHash"], "stage": old["stageId"],
            "stageSeed": old["stageSeed"], "band": old["bandId"], "round": round,
            "hpBefore": old["hp"], "hpAfter": new["hp"], "orderedWave": wave,
            "board": {
                "positions": old["economy"]["positions"],
                "characters": old["economy"]["characters"],
                "equipment": old["economy"]["equipment"],
            },
            "outcomes": {"killed":report["killed"],"escaped":report["escaped"],
                "escapedTokens": report["escapedTokens"]},
        });
        let mut bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
        bytes.push(b'\n');
        self.0
            .lock()
            .map_err(|_| io::Error::other("native capture file lock poisoned"))?
            .write_all(&bytes)
    }
}
