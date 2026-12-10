//! Versioned internal save projections. HTTP partition JSON is only a boundary format.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const MAGIC: &[u8; 8] = b"DTPS\x01\0\0\0";
const HEADER: usize = 21;
const GENERIC: u8 = 0;
const INVENTORY: u8 = 1;
const STATUS: u8 = 2;
const EXTENSIONS: u8 = 3;
const WALLET_FIELDS: [&str; 16] = [
    "gold",
    "androidDiamond",
    "iosDiamond",
    "diamondShard",
    "hggShard",
    "lggShard",
    "classicShard",
    "socialPoint",
    "practiceTicket",
    "recruitLicense",
    "instantFinishTicket",
    "gachaTicket",
    "tenGachaTicket",
    "classicGachaTicket",
    "classicTenGachaTicket",
    "ap",
];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemBalance {
    item: String,
    quantity: i64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    balances: Vec<ItemBalance>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Status {
    wallet: [Option<i64>; 16],
    profile: Map<String, Value>,
}

// Explicit absence/null distinction avoids manufacturing fields when a record is projected back.
#[derive(Serialize, Deserialize)]
enum Field<T> {
    Absent,
    Null,
    Value(T),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BattleRecord {
    battle_id: Field<String>,
    stage_id: Field<String>,
    started_at: Field<i64>,
    settlement: Field<i64>,
    entry: Field<String>,
    facts: Map<String, Value>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    stage: String,
    recording: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BattleLedger {
    pending: Field<BattleRecord>,
    last: Field<BattleRecord>,
    recordings: Field<Vec<Replay>>,
    metadata: Map<String, Value>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Extensions {
    battles: Field<BattleLedger>,
    domains: Map<String, Value>,
}

fn object(value: Value, label: &str) -> Result<Map<String, Value>> {
    match value {
        Value::Object(map) => Ok(map),
        _ => anyhow::bail!("{label} must be an object"),
    }
}
fn take<T>(
    map: &mut Map<String, Value>,
    key: &str,
    parse: impl FnOnce(Value) -> Result<T>,
) -> Result<Field<T>> {
    Ok(match map.remove(key) {
        None => Field::Absent,
        Some(Value::Null) => Field::Null,
        Some(value) => Field::Value(parse(value)?),
    })
}
fn put<T>(
    map: &mut Map<String, Value>,
    key: &str,
    value: Field<T>,
    encode: impl FnOnce(T) -> Result<Value>,
) -> Result<()> {
    ensure!(
        !map.contains_key(key),
        "reserved save field duplicated: {key}"
    );
    match value {
        Field::Absent => {}
        Field::Null => {
            map.insert(key.into(), Value::Null);
        }
        Field::Value(value) => {
            map.insert(key.into(), encode(value)?);
        }
    }
    Ok(())
}
fn text(value: Value) -> Result<String> {
    match value {
        Value::String(value) => Ok(value),
        _ => anyhow::bail!("battle identifier must be text"),
    }
}
fn integer(value: Value) -> Result<i64> {
    value
        .as_i64()
        .context("save balance/counter must be an i64 integer")
}

impl BattleRecord {
    fn project(value: Value) -> Result<Self> {
        let mut facts = object(value, "battle record")?;
        Ok(Self {
            battle_id: take(&mut facts, "battleId", text)?,
            stage_id: take(&mut facts, "stageId", text)?,
            started_at: take(&mut facts, "ts", integer)?,
            settlement: take(&mut facts, "settled", integer)?,
            entry: take(&mut facts, "entry", text)?,
            facts,
        })
    }
    fn materialize(self) -> Result<Value> {
        let mut map = self.facts;
        put(&mut map, "battleId", self.battle_id, |value| {
            Ok(value.into())
        })?;
        put(&mut map, "stageId", self.stage_id, |value| Ok(value.into()))?;
        put(&mut map, "ts", self.started_at, |value| Ok(value.into()))?;
        put(&mut map, "settled", self.settlement, |value| {
            Ok(value.into())
        })?;
        put(&mut map, "entry", self.entry, |value| Ok(value.into()))?;
        Ok(Value::Object(map))
    }
}
impl BattleLedger {
    fn project(value: Value) -> Result<Self> {
        let mut metadata = object(value, "battle ledger")?;
        Ok(Self {
            pending: take(&mut metadata, "pendingBattle", BattleRecord::project)?,
            last: take(&mut metadata, "lastBattle", BattleRecord::project)?,
            recordings: take(&mut metadata, "replays", |value| {
                object(value, "battle recordings")?
                    .into_iter()
                    .map(|(stage, value)| {
                        Ok(Replay {
                            stage,
                            recording: text(value)?,
                        })
                    })
                    .collect()
            })?,
            metadata,
        })
    }
    fn materialize(self) -> Result<Value> {
        let mut map = self.metadata;
        put(
            &mut map,
            "pendingBattle",
            self.pending,
            BattleRecord::materialize,
        )?;
        put(&mut map, "lastBattle", self.last, BattleRecord::materialize)?;
        put(&mut map, "replays", self.recordings, |recordings| {
            let mut rows = Map::new();
            for row in recordings {
                ensure!(
                    rows.insert(row.stage, row.recording.into()).is_none(),
                    "duplicate recorded stage"
                );
            }
            Ok(Value::Object(rows))
        })?;
        Ok(Value::Object(map))
    }
}

fn frame(tag: u8, payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER + payload.len());
    bytes.extend_from_slice(MAGIC);
    bytes.push(tag);
    bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&crc32fast::hash(&payload).to_le_bytes());
    bytes.extend_from_slice(&payload);
    bytes
}
fn expected_tag(name: &str) -> u8 {
    match name {
        "inventory" => INVENTORY,
        "status" => STATUS,
        "dnExt" => EXTENSIONS,
        _ => GENERIC,
    }
}

pub(crate) fn encode(name: &str, json: &[u8]) -> Result<Vec<u8>> {
    let tag = expected_tag(name);
    let payload = match tag {
        INVENTORY => {
            let map = object(dtnext_json::from_slice(json)?, "inventory")?;
            let balances = map
                .into_iter()
                .map(|(item, value)| {
                    Ok(ItemBalance {
                        item,
                        quantity: integer(value)?,
                    })
                })
                .collect::<Result<_>>()?;
            serde_json::to_vec(&Inventory { balances })?
        }
        STATUS => {
            let mut profile = object(dtnext_json::from_slice(json)?, "status")?;
            let mut wallet = [None; 16];
            for (index, field) in WALLET_FIELDS.iter().enumerate() {
                wallet[index] = profile.remove(*field).map(integer).transpose()?;
            }
            serde_json::to_vec(&Status { wallet, profile })?
        }
        EXTENSIONS => {
            let mut domains = object(dtnext_json::from_slice(json)?, "extensions")?;
            let battles = take(&mut domains, "battle", BattleLedger::project)?;
            serde_json::to_vec(&Extensions { battles, domains })?
        }
        _ => {
            dtnext_json::from_slice::<serde::de::IgnoredAny>(json)?;
            json.to_vec()
        }
    };
    Ok(frame(tag, payload))
}

pub(crate) fn decode(name: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        bytes.len() >= HEADER && &bytes[..8] == MAGIC,
        "unsupported player partition schema: {name}"
    );
    let tag = bytes[8];
    ensure!(
        tag == expected_tag(name),
        "player partition kind mismatch: {name}"
    );
    let length = u64::from_le_bytes(bytes[9..17].try_into()?);
    let payload = &bytes[HEADER..];
    ensure!(
        length == payload.len() as u64,
        "invalid player partition length: {name}"
    );
    let checksum = u32::from_le_bytes(bytes[17..21].try_into()?);
    ensure!(
        crc32fast::hash(payload) == checksum,
        "player partition checksum mismatch: {name}"
    );
    let value = match tag {
        INVENTORY => {
            let stored: Inventory = dtnext_json::from_slice(payload)?;
            let mut map = Map::new();
            for row in stored.balances {
                ensure!(
                    map.insert(row.item, row.quantity.into()).is_none(),
                    "duplicate inventory item"
                );
            }
            Value::Object(map)
        }
        STATUS => {
            let stored: Status = dtnext_json::from_slice(payload)?;
            let mut map = stored.profile;
            for (index, field) in WALLET_FIELDS.iter().enumerate() {
                ensure!(
                    !map.contains_key(*field),
                    "wallet field leaked into profile: {field}"
                );
                if let Some(value) = stored.wallet[index] {
                    map.insert((*field).into(), value.into());
                }
            }
            Value::Object(map)
        }
        EXTENSIONS => {
            let stored: Extensions = dtnext_json::from_slice(payload)?;
            let mut domains = stored.domains;
            put(
                &mut domains,
                "battle",
                stored.battles,
                BattleLedger::materialize,
            )?;
            Value::Object(domains)
        }
        _ => {
            dtnext_json::from_slice::<serde::de::IgnoredAny>(payload)?;
            return Ok(payload.to_vec());
        }
    };
    Ok(serde_json::to_vec(&value)?)
}

pub(crate) fn encode_parts(parts: &[(String, Vec<u8>)]) -> Result<Vec<(String, Vec<u8>)>> {
    parts
        .iter()
        .map(|(name, bytes)| {
            Ok((
                name.clone(),
                encode(name, bytes).with_context(|| format!("encode player partition {name}"))?,
            ))
        })
        .collect()
}
pub(crate) fn decode_parts(parts: Vec<(String, Vec<u8>)>) -> Result<Vec<(String, Vec<u8>)>> {
    parts
        .into_iter()
        .map(|(name, bytes)| {
            let json =
                decode(&name, &bytes).with_context(|| format!("decode player partition {name}"))?;
            Ok((name, json))
        })
        .collect()
}
