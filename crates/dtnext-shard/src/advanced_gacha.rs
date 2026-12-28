use dtnext_rules::gacha::{self, Draw};
use dtnext_rules::{CharGetOutcome, RuleError};
use serde_json::{json, to_vec, Value};

use super::{Package, PlayerState, ShardError, ShardReply, ShardResult, ShardWorker, response};
use crate::persist::{OP_GACHA_ADVANCED, OP_GACHA_TEN_ADVANCED};

const HISTORY_PATH: &[&str] = &["dnExt", "gacha", "localDrawHistory"];
const MAX_HISTORY_PULLS: usize = 2_000;

pub(super) fn read_history(state: &mut PlayerState) -> Result<Vec<Value>, RuleError> {
    match state.get(HISTORY_PATH) {
        None => Ok(Vec::new()),
        Some(Value::Array(rows)) => Ok(rows),
        Some(_) => Err(RuleError::internal("本地寻访记录不是数组")),
    }
}

fn append_history(state: &mut PlayerState, entry: Value) -> ShardResult<()> {
    // 管理面响应上限为 256 KiB，按完整的一次寻访截断。
    const MAX_BYTES: usize = 240 * 1024;
    let mut rows = read_history(state)?;
    rows.push(entry);
    let mut pulls = 0;
    let mut bytes = 2; // JSON 数组的方括号
    let mut encoded = Vec::new();
    let mut first = rows.len();
    for row in rows.iter().rev() {
        let chars = row["chars"].as_array().filter(|chars| !chars.is_empty())
            .ok_or_else(|| ShardError::internal("本地寻访记录缺少干员"))?;
        pulls += chars.len();
        if pulls > MAX_HISTORY_PULLS {
            break;
        }
        encoded.clear();
        serde_json::to_writer(&mut encoded, row)?;
        bytes += encoded.len() + usize::from(first < rows.len());
        if bytes > MAX_BYTES {
            break;
        }
        first -= 1;
    }
    rows.drain(..first);
    state.set_value(HISTORY_PATH, Value::Array(rows)).map_err(RuleError::from)?;
    Ok(())
}

fn history_entry(package: &Package, now: i64, pool_id: &str, draws: &[CharGetOutcome]) -> Value {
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
    let chars: Vec<_> = draws.iter().map(|item| {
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

impl ShardWorker {
    pub(super) fn draw_advanced(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        use_tkt: i64,
        draw: Draw<'_>,
    ) -> ShardResult {
        self.require_purchase_allowed(uid, pool_id, true)?;
        let tables = self.resources.gacha.clone();
        let operation = match draw {
            Draw::Single(_) => OP_GACHA_ADVANCED,
            Draw::Ten(_) => OP_GACHA_TEN_ADVANCED,
        };
        self.request(uid, now, operation).commit_events(|staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let before = staged.player.fork();
            let chars = gacha::draw(
                &mut staged.player, package, tables.as_deref(), now, pool_id, use_tkt, draw, rand::random(),
            )?;
            append_history(&mut staged.player, history_entry(package, now, pool_id, &chars))?;
            let amounts = dtnext_rules::shop_buy::net_debits(before, &mut staged.player, Some(pool_id));
            dtnext_rules::journey_receipts::record(&mut staged.player, dtnext_rules::journey_receipts::Receipt {
                at: now,
                kind: "draw".into(),
                subject: pool_id.to_owned(),
                action: format!("寻访 {} 次", chars.len()),
                amounts,
                gifts: chars.iter().map(|c| (c.char_id.clone(), 1)).collect(),
                ..Default::default()
            })?;
            let delta = staged.take_delta_part();
            let body = match draw {
                Draw::Single(_) => {
                    let item = &chars[0];
                    tracing::info!(pool = pool_id, char_id = %item.char_id, "advancedGacha");
                    response::advanced_gacha_body(0, &to_vec(item)?, delta.as_bytes())
                }
                Draw::Ten(_) => {
                    tracing::info!(pool = pool_id, count = chars.len(), "tenAdvancedGacha");
                    response::ten_advanced_gacha_body(0, &to_vec(&chars)?, delta.as_bytes())
                }
            };
            Ok(ShardReply::plain(body))
        })
    }
}
