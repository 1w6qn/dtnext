use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const MAGIC: &[u8; 8] = b"DTPS\x01\0\0\0";
const HEADER: usize = 21;

#[derive(Clone, Copy)]
#[repr(u8)]
enum PartitionKind {
    Generic = 0,
    Inventory = 1,
    Status = 2,
    Extensions = 3,
}

impl PartitionKind {
    fn for_name(name: &str) -> Self {
        match name {
            "inventory" => Self::Inventory,
            "status" => Self::Status,
            "dnExt" => Self::Extensions,
            _ => Self::Generic,
        }
    }
}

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
    wallet: [Option<i64>; WALLET_FIELDS.len()],
    profile: Map<String, Value>,
}

// 还原存档时必须区分缺失字段与显式 null。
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
    let value = match value {
        Field::Absent => return Ok(()),
        Field::Null => Value::Null,
        Field::Value(value) => encode(value)?,
    };
    map.insert(key.into(), value);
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
        put(&mut map, "battleId", self.battle_id, |v| Ok(v.into()))?;
        put(&mut map, "stageId", self.stage_id, |v| Ok(v.into()))?;
        put(&mut map, "ts", self.started_at, |v| Ok(v.into()))?;
        put(&mut map, "settled", self.settlement, |v| Ok(v.into()))?;
        put(&mut map, "entry", self.entry, |v| Ok(v.into()))?;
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

// 种子可携带服务端战斗记录。首次写入 WAL 前须确认它也能进入分区快照。
pub fn validate_snapshot_extensions(value: &Value) -> Result<()> {
    let domains = value.as_object().context("extensions must be an object")?;
    if let Some(ledger) = domains.get("battle").filter(|value| !value.is_null()) {
        BattleLedger::project(ledger.clone())?;
    }
    Ok(())
}

fn encode(name: &str, json: &[u8]) -> Result<Vec<u8>> {
    let kind = PartitionKind::for_name(name);
    let mut bytes = Vec::with_capacity(HEADER + json.len());
    bytes.extend_from_slice(MAGIC);
    bytes.push(kind as u8);
    bytes.resize(HEADER, 0);
    match kind {
        PartitionKind::Inventory => {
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
            serde_json::to_writer(&mut bytes, &Inventory { balances })?
        }
        PartitionKind::Status => {
            let mut profile = object(dtnext_json::from_slice(json)?, "status")?;
            let mut wallet = [None; WALLET_FIELDS.len()];
            for (slot, field) in wallet.iter_mut().zip(WALLET_FIELDS) {
                *slot = profile.remove(field).map(integer).transpose()?;
            }
            serde_json::to_writer(&mut bytes, &Status { wallet, profile })?
        }
        PartitionKind::Extensions => {
            let mut domains = object(dtnext_json::from_slice(json)?, "extensions")?;
            let battles = take(&mut domains, "battle", BattleLedger::project)?;
            serde_json::to_writer(&mut bytes, &Extensions { battles, domains })?
        }
        PartitionKind::Generic => {
            dtnext_json::from_slice::<serde::de::IgnoredAny>(json)?;
            bytes.extend_from_slice(json);
        }
    }
    let (header, payload) = bytes.split_at_mut(HEADER);
    header[9..17].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    header[17..21].copy_from_slice(&crc32fast::hash(payload).to_le_bytes());
    Ok(bytes)
}

fn payload<'a>(name: &str, kind: PartitionKind, bytes: &'a [u8]) -> Result<&'a [u8]> {
    ensure!(
        bytes.len() >= HEADER && &bytes[..8] == MAGIC,
        "unsupported player partition schema: {name}"
    );
    ensure!(
        bytes[8] == kind as u8,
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
    Ok(payload)
}

fn decode_payload(name: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    let kind = PartitionKind::for_name(name);
    let payload = payload(name, kind, bytes)?;
    let value = match kind {
        PartitionKind::Inventory => {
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
        PartitionKind::Status => {
            let stored: Status = dtnext_json::from_slice(payload)?;
            let mut map = stored.profile;
            for (field, value) in WALLET_FIELDS.into_iter().zip(stored.wallet) {
                ensure!(
                    !map.contains_key(field),
                    "wallet field leaked into profile: {field}"
                );
                if let Some(value) = value {
                    map.insert(field.into(), value.into());
                }
            }
            Value::Object(map)
        }
        PartitionKind::Extensions => {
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
        PartitionKind::Generic => {
            dtnext_json::from_slice::<serde::de::IgnoredAny>(payload)?;
            return Ok(payload.to_vec());
        }
    };
    Ok(serde_json::to_vec(&value)?)
}

pub(super) fn decode(name: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    decode_payload(name, bytes).with_context(|| format!("decode player partition {name}"))
}

pub(super) fn decode_part(name: &str, bytes: &[u8]) -> Result<(String, Vec<u8>)> {
    Ok((name.to_owned(), decode(name, bytes)?))
}

pub(super) fn encode_parts(parts: &[(String, Vec<u8>)]) -> Result<Vec<(&str, Vec<u8>)>> {
    parts
        .iter()
        .map(|(name, bytes)| {
            Ok((
                name.as_str(),
                encode(name, bytes).with_context(|| format!("encode player partition {name}"))?,
            ))
        })
        .collect()
}
