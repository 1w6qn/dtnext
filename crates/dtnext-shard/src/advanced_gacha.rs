use dtnext_rules::gacha::{GachaPityRecord, GachaV3Outcome};
use dtnext_rules::{GachaTables, RuleError};
use dtnext_store::wal::Record;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Package, PlayerState, ShardError, ShardResult, ShardWorker, response};
use crate::persist::{OP_GACHA_ADVANCED, OP_GACHA_TEN_ADVANCED};

pub(super) const VERSION: u64 = 4;

#[derive(Serialize, Deserialize)]
enum Tickets {
    #[serde(rename = "itemId")]
    Single(Option<String>),
    #[serde(rename = "itemList")]
    Ten(Value),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdvancedGachaRecord {
    gacha_version: u64,
    pool_id: String,
    use_tkt: i64,
    #[serde(flatten)]
    tickets: Tickets,
    char_ids: Vec<String>,
    pity: GachaPityRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<Value>,
}

const HISTORY_PATH: &[&str] = &["dnExt", "gacha", "localDrawHistory"];
const MAX_HISTORY_PULLS: usize = 2_000;

pub(super) fn read_history(state: &mut PlayerState) -> Value {
    state
        .get(HISTORY_PATH)
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]))
}

fn append_history(state: &mut PlayerState, entry: Value) -> Result<(), RuleError> {
    let mut rows = match state.get(HISTORY_PATH) {
        Some(Value::Array(rows)) => rows,
        _ => Vec::new(),
    };
    rows.push(entry);
    let mut pulls = 0;
    let retained = rows
        .iter()
        .rev()
        .take_while(|row| {
            pulls += row["chars"].as_array().map_or(0, Vec::len).max(1);
            pulls <= MAX_HISTORY_PULLS
        })
        .count();
    rows.drain(..rows.len() - retained);
    // Keep the authenticated management projection below its 256 KiB response limit.
    const MAX_BYTES: usize = 240 * 1024;
    let mut bytes = serde_json::to_vec(&rows)
        .map_err(|error| RuleError::internal(error.to_string()))?.len();
    let mut discard = 0;
    while bytes > MAX_BYTES && discard < rows.len() {
        let len = serde_json::to_vec(&rows[discard])
            .map_err(|error| RuleError::internal(error.to_string()))?.len();
        bytes = bytes.saturating_sub(len + usize::from(discard + 1 < rows.len()));
        discard += 1;
    }
    rows.drain(..discard);
    state.set_value(HISTORY_PATH, Value::Array(rows))?;
    Ok(())
}

fn history_entry(package: &Package, now: i64, pool_id: &str, outcome: &GachaV3Outcome) -> Value {
    let pool_name = package
        .record("gacha_table", "GachaPoolClient", pool_id)
        .and_then(|row| row.str("GachaPoolName"))
        .unwrap_or(pool_id);
    let chars: Vec<_> = outcome.chars.iter().map(|item| {
        let definition = package.record("character_table", "Characters", &item.char_id);
        json!({
            "id": item.char_id,
            "name": definition.as_ref().and_then(|row| row.str("Name")).unwrap_or(&item.char_id),
            "stars": definition.and_then(|row| row.i64("Rarity")).map(|rank| rank + 1),
            "isNew": item.is_new,
        })
    }).collect();
    json!({"ts":now, "poolId":pool_id, "poolName":pool_name, "chars":chars})
}

impl Tickets {
    fn op(&self) -> u16 {
        match self {
            Self::Single(_) => OP_GACHA_ADVANCED,
            Self::Ten(_) => OP_GACHA_TEN_ADVANCED,
        }
    }

    fn draw(
        &self,
        state: &mut PlayerState,
        package: &Package,
        tables: Option<&GachaTables>,
        now: i64,
        pool_id: &str,
        use_tkt: i64,
        frozen: Option<&AdvancedGachaRecord>,
        seed: u64,
    ) -> Result<GachaV3Outcome, RuleError> {
        let chars = frozen.map(|record| record.char_ids.as_slice());
        let pity = frozen.map(|record| &record.pity);
        match self {
            Self::Single(item_id) => dtnext_rules::gacha::advanced_gacha_v3(
                state,
                package,
                tables,
                now,
                pool_id,
                use_tkt,
                item_id.as_deref(),
                chars,
                pity,
                seed,
            ),
            Self::Ten(item_list) => dtnext_rules::gacha::ten_advanced_gacha_v3(
                state,
                package,
                tables,
                now,
                pool_id,
                use_tkt,
                &item_pairs(item_list),
                chars,
                pity,
                seed,
            ),
        }
    }
}

impl ShardWorker {
    pub(super) fn gacha_advanced(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        use_tkt: i64,
        item_id: Option<&str>,
    ) -> ShardResult {
        self.draw_advanced(
            uid,
            now,
            pool_id,
            use_tkt,
            Tickets::Single(item_id.map(str::to_owned)),
        )
    }

    pub(super) fn gacha_ten_advanced(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        use_tkt: i64,
        item_list: &Value,
    ) -> ShardResult {
        self.draw_advanced(uid, now, pool_id, use_tkt, Tickets::Ten(item_list.clone()))
    }

    fn draw_advanced(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        use_tkt: i64,
        tickets: Tickets,
    ) -> ShardResult {
        self.require_purchase_allowed(uid, pool_id, true)?;
        let tables = self.resources.gacha.clone();
        self.commit_staged_request(
            uid,
            |staged, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
                let outcome = tickets.draw(
                    &mut staged.player,
                    package,
                    tables.as_deref(),
                    now,
                    pool_id,
                    use_tkt,
                    None,
                    rand::random(),
                )?;
                let history = history_entry(package, now, pool_id, &outcome);
                append_history(&mut staged.player, history.clone())?;
                let delta = staged.take_delta_part();
                let encode = |value: Value| {
                    serde_json::to_vec(&value)
                        .map_err(|error| ShardError::internal(error.to_string()))
                };
                let body = match &tickets {
                    Tickets::Single(_) => {
                        let item = outcome
                            .chars
                            .first()
                            .ok_or_else(|| ShardError::internal("寻访未返回干员"))?;
                        tracing::info!(pool = pool_id, char_id = %item.char_id, "advancedGacha");
                        response::advanced_gacha_body(
                            0,
                            &encode(Self::char_get_json(item))?,
                            delta.as_bytes(),
                        )
                    }
                    Tickets::Ten(_) => {
                        tracing::info!(
                            pool = pool_id,
                            count = outcome.chars.len(),
                            "tenAdvancedGacha"
                        );
                        let items =
                            Value::Array(outcome.chars.iter().map(Self::char_get_json).collect());
                        response::ten_advanced_gacha_body(0, &encode(items)?, delta.as_bytes())
                    }
                };
                let record = AdvancedGachaRecord {
                    gacha_version: VERSION,
                    pool_id: pool_id.to_owned(),
                    use_tkt,
                    tickets,
                    char_ids: outcome.chars.into_iter().map(|item| item.char_id).collect(),
                    pity: outcome.pity,
                    history: Some(history),
                };
                Ok((Self::tower_bytes(body)?, record))
            },
            |worker, _, (reply, record)| {
                worker.append_optional_checked_json(uid, now, record.tickets.op(), &record)?;
                Ok(reply)
            },
        )
    }
}

pub(super) fn replay(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    frame: &Record,
) -> Result<(), RuleError> {
    let record: AdvancedGachaRecord = dtnext_json::from_slice(&frame.payload)
        .map_err(|error| RuleError::bad_request(format!("无效的寻访日志：{error}")))?;
    if record.gacha_version != VERSION || record.tickets.op() != frame.op {
        return Err(RuleError::bad_request("寻访日志与操作或版本不匹配"));
    }
    record.tickets.draw(
        state,
        package,
        tables,
        frame.ts,
        &record.pool_id,
        record.use_tkt,
        Some(&record),
        0,
    )?;
    if let Some(entry) = record.history {
        append_history(state, entry)?;
    }
    Ok(())
}

/// 支付接受道具行、计数字典和单个道具 ID。WAL 保存请求中的原始形状。
fn item_pairs(value: &Value) -> Vec<(String, i64)> {
    match value {
        Value::Array(list) => list
            .iter()
            .filter_map(|row| {
                Some((
                    row.get("id")?.as_str()?.to_owned(),
                    row.get("count").and_then(Value::as_i64).unwrap_or(0),
                ))
            })
            .collect(),
        Value::Object(map) => map
            .iter()
            .map(|(id, count)| (id.clone(), count.as_i64().unwrap_or(0)))
            .collect(),
        Value::String(id) => vec![(id.clone(), 1)],
        _ => Vec::new(),
    }
}
