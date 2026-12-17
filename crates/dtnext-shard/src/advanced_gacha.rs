use dtnext_rules::gacha::GachaV3Outcome;
use dtnext_rules::{GachaTables, RuleError};


use serde_json::{Value, json};

use super::{Package, PlayerState, ShardError, ShardReply, ShardResult, ShardWorker, response};
use crate::persist::{OP_GACHA_ADVANCED, OP_GACHA_TEN_ADVANCED};

enum Tickets { Single(Option<String>), Ten(Value) }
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
        .or_else(|| {
            // 新人表的 GachaPoolName 是带样式的保证说明，标题在详情首行。
            let row = package.record("gacha_table", "NewbeeGachaPoolClient", pool_id)?;
            let heading = row.str("GachaPoolDetail")?.lines().next()?;
            let (_, title) = heading.split_once('【')?;
            let (name, _) = title.split_once('】')?;
            (!name.is_empty()).then_some(name)
        })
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
        seed: u64,
    ) -> Result<GachaV3Outcome, RuleError> {
        match self {
            Self::Single(item_id) => dtnext_rules::gacha::advanced_gacha_v3(
                state,
                package,
                tables,
                now,
                pool_id,
                use_tkt,
                item_id.as_deref(),
                None,
                None,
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
                None,
                None,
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
        self.commit_event_request(
            uid,
            now,
            tickets.op(),
            |staged, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
                let wallet = |state: &mut PlayerState| {
                    [("合成玉", "diamondShard"), ("寻访券", "gachaTicket"),
                     ("十连券", "tenGachaTicket"), ("中坚寻访券", "classicGachaTicket"),
                     ("中坚十连券", "classicTenGachaTicket")]
                        .map(|(name, key)| (name, state.get_i64(&["status", key]).unwrap_or(0)))
                };
                let before = wallet(&mut staged.player);
                let outcome = tickets.draw(
                    &mut staged.player,
                    package,
                    tables.as_deref(),
                    now,
                    pool_id,
                    use_tkt,
                    rand::random(),
                )?;
                let history = history_entry(package, now, pool_id, &outcome);
                append_history(&mut staged.player, history.clone())?;
                let amounts = before.into_iter().zip(wallet(&mut staged.player))
                    .filter_map(|((name, a), (_, b))| (a != b).then(|| (name.to_owned(), a, b))).collect();
                dtnext_rules::battle::journey::record(&mut staged.player, dtnext_rules::battle::journey::Receipt {
                    at: now, kind: "draw".into(), subject: pool_id.to_owned(),
                    action: format!("寻访 {} 次", outcome.chars.len()), amounts,
                    gifts: outcome.chars.iter().map(|c| (c.char_id.clone(),1)).collect(),
                    ..Default::default()
                })?;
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
                Ok(ShardReply::plain(body))
            },
        )
    }
}

/// 支付接受道具行、计数字典和单个道具 ID。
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
