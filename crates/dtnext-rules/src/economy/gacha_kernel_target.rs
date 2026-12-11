//! V080 historically captured Core transfer: two one-time character guarantees,
//! separate from the shared six-star rarity counter.
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    avail_chars, char_rarity, fresh_origin_v3, per_char_entry, string_list, GachaTables, PoolInfo,
    Rng, SIX_STAR, V080_VERIFIED_RULES_PACKAGE,
};
use crate::RuleError;

const FIRST: i64 = 150;
const SECOND: i64 = 300;
const PRIVATE: &str = "kernelTargetV1";

#[derive(Debug)]
pub(super) struct Rule {
    up: [String; 2],
}

/// Require the exact native banner, its original period and the captured
/// description/UP pair. A generated, partial or unrelated pool is not evidence.
pub(super) fn from_capture(package: &Package, pool: &PoolInfo, detail: &Value) -> Option<Rule> {
    if package.content_hash != V080_VERIFIED_RULES_PACKAGE || pool.rule_type != "CLASSIC_DOUBLE" {
        return None;
    }
    let (start, end, expected) = match pool.pool_id.as_str() {
        "CLASSIC_DOUBLE_76_0_1" => (
            1_785_960_000,
            1_787_169_599,
            ["char_416_zumama", "char_430_fartth"],
        ),
        "CLASSIC_DOUBLE_76_0_3" => (
            1_788_379_200,
            1_789_588_799,
            ["char_112_siege", "char_358_lisa"],
        ),
        _ => return None,
    };
    let native = package.record(super::GACHA_TABLE, "GachaPoolClient", &pool.pool_id)?;
    if (pool.open_time, pool.end_time) != (start, end)
        || native.str("GuaranteeName") != Some("中坚选调")
        || !expected.contains(&pool.main_6_rarity_char_id.as_str())
        || !expected.contains(&pool.sub_6_rarity_char_id.as_str())
        || pool.main_6_rarity_char_id == pool.sub_6_rarity_char_id
    {
        return None;
    }
    let text = detail
        .get("gachaObjList")?
        .as_array()?
        .iter()
        .filter(|item| item["gachaObject"] == "TEXT")
        .filter_map(|item| item.get("param").and_then(Value::as_str))
        .map(strip_markup)
        .collect::<Vec<_>>()
        .join("\n");
    // https://ak.hypergryph.com/news/3064.html and the two native capture rows.
    if !text.contains("【中坚选调】在本期【中坚寻访】中，累计寻访150次后，则下次招募到的六星干员必定为本期出率上升的六星干员之一（仅限一次）")
        || !text.contains("累计寻访300次后，则下次招募到的六星干员必定为本期出率上升的另一名六星干员（仅限一次）")
        || !text.contains("该累计次数会在本期【中坚寻访】的结束时清零")
    {
        return None;
    }
    let row = per_char_entry(detail, SIX_STAR)?;
    let up: [String; 2] = string_list(row.get("charIdList")).try_into().ok()?;
    let avail = avail_chars(detail, SIX_STAR);
    if up[0] == up[1]
        || up.iter().any(|id| {
            !expected.contains(&id.as_str())
                || char_rarity(package, id) != Some(SIX_STAR)
                || !avail.contains(id)
        })
    {
        return None;
    }
    Some(Rule { up })
}

fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut tag = false;
    for ch in s.chars() {
        match ch {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag && !ch.is_whitespace() => out.push(ch),
            _ => {}
        }
    }
    out
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Ledger {
    version: u8,
    last_count: i64,
    first: Option<String>,
    second_used: bool,
}

impl Ledger {
    fn valid(&self, rule: &Rule, count: i64) -> bool {
        self.version == 1
            && self.last_count == count
            && count >= 0
            && self.first.as_ref().is_none_or(|id| count > FIRST && rule.up.contains(id))
            && (!self.second_used || (self.first.is_some() && count > SECOND))
    }
}

enum Hint<'a> {
    None,
    Either,
    Other(&'a str),
}

pub(super) struct Draw<'a> {
    rule: &'a Rule,
    ledger: Ledger,
}

pub(super) fn before<'a>(
    state: &mut PlayerState,
    tables: &'a GachaTables,
    pool: &PoolInfo,
    count: i64,
) -> Result<Option<Draw<'a>>, RuleError> {
    let Some(rule) = tables.kernel_target_rules.get(&pool.pool_id) else {
        return Ok(None);
    };
    let id = pool.pool_id.as_str();
    if let Some(raw) = state.get(&["dnExt", "gacha", PRIVATE, id]) {
        // Do not authorize delivery from stale, pre-migration or untrusted data.
        return Ok(serde_json::from_value::<Ledger>(raw)
            .ok()
            .filter(|value| value.valid(rule, count))
            .map(|ledger| Draw { rule, ledger }));
    }
    if !(0..FIRST).contains(&count)
        || !fresh_origin_v3(state)?
        || state.contains(&["gacha", "double", id])
    {
        // A fresh mark cannot establish whether an older >=150 history
        // already consumed a transfer. Preserve imported wire data as-is.
        return Ok(None);
    }
    Ok(Some(Draw {
        rule,
        ledger: Ledger {
            version: 1,
            last_count: count,
            first: None,
            second_used: false,
        },
    }))
}

impl Draw<'_> {
    fn hint(&self) -> Hint<'_> {
        if self.ledger.second_used {
            return Hint::None;
        }
        match self.ledger.first.as_deref() {
            None if self.ledger.last_count >= FIRST => Hint::Either,
            Some(first) if self.ledger.last_count >= SECOND => self
                .rule
                .up
                .iter()
                .find(|id| id.as_str() != first)
                .map(|id| Hint::Other(id.as_str()))
                .unwrap_or(Hint::None),
            _ => Hint::None,
        }
    }

    /// The draw's rarity has already been decided independently.
    pub(super) fn select(&self, rank: i64, rng: &mut Rng) -> Option<String> {
        if rank != SIX_STAR {
            return None;
        }
        match self.hint() {
            Hint::None => None,
            Hint::Either => rng.pick(&self.rule.up).cloned(),
            Hint::Other(id) => Some(id.to_string()),
        }
    }

    pub(super) fn finish(
        mut self,
        state: &mut PlayerState,
        pool: &PoolInfo,
        ordinal: i64,
        rank: i64,
        char_id: &str,
    ) -> Result<(), RuleError> {
        if rank == SIX_STAR {
            match self.hint() {
                Hint::Either => {
                    if !self.rule.up.iter().any(|id| id == char_id) {
                        return Err(RuleError::internal("首次中坚选调结果不在当期双UP中"));
                    }
                    self.ledger.first = Some(char_id.to_string());
                }
                Hint::Other(id) => {
                    if id != char_id {
                        return Err(RuleError::internal("第二次中坚选调结果不是剩余目标"));
                    }
                    self.ledger.second_used = true;
                }
                Hint::None => {}
            }
        }
        self.ledger.last_count = ordinal;
        let (state_value, target) = match self.hint() {
            Hint::None => (0, ""),
            Hint::Either => (1, ""),
            Hint::Other(id) => (2, id),
        };
        let show_cnt = i32::try_from(ordinal)
            .map_err(|_| RuleError::internal("中坚选调显示计数溢出"))?;
        let private = serde_json::to_value(&self.ledger)
            .map_err(|error| RuleError::internal(format!("中坚选调账本编码失败：{error}")))?;
        let id = pool.pool_id.as_str();
        state.set_value(&["dnExt", "gacha", PRIVATE, id], private)?;
        // Client's C# doubleGacha member is serialized under "double".
        // HitCharState reflects the upcoming hint, not a used-claim flag.
        state.set_value(
            &["gacha", "double", id],
            json!({"showCnt":show_cnt,"hitCharState":state_value,"hitCharId":target}),
        )?;
        Ok(())
    }
}
