//! V080 captured standard and Core transfers: two one-time character guarantees,
//! separate from the shared six-star rarity counter.
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    avail_chars, char_rarity, fresh_origin_v3, per_char_entry, string_list, GachaTables, PoolInfo,
    Rng, SIX_STAR,
};
use crate::RuleError;

const PRIVATE: &str = "kernelTargetV1";

#[derive(Debug)]
pub(super) struct Rule {
    up: [String; 2],
    first_threshold: i64,
    second_threshold: i64,
}

/// A matching capture supplies the UP pair. Core also declares it in the native table.
/// Read the thresholds from capture text, not the banner ID or window.
pub(super) fn from_capture(package: &Package, pool: &PoolInfo, detail: &Value) -> Option<Rule> {
    let (name, family) = match pool.rule_type.as_str() {
        "DOUBLE" => ("标准选调", "标准寻访"),
        "CLASSIC_DOUBLE" => ("中坚选调", "中坚寻访"),
        _ => return None,
    };
    let native = package.record(super::GACHA_TABLE, "GachaPoolClient", &pool.pool_id)?;
    if native.str("GuaranteeName") != Some(name) {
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
    let number_between = super::guarantee::number_between;
    let first_threshold = number_between(
        &text,
        &format!("【{name}】在本期【{family}】中，累计寻访"),
        "次后，则下次招募到的六星干员必定为本期出率上升的六星干员之一（仅限一次）",
    )?;
    let second_threshold = number_between(
        &text,
        "累计寻访",
        "次后，则下次招募到的六星干员必定为本期出率上升的另一名六星干员（仅限一次）",
    )?;
    if first_threshold >= second_threshold
        || !text.contains(&format!("该累计次数会在本期【{family}】的结束时清零"))
    {
        return None;
    }
    let row = per_char_entry(detail, SIX_STAR)?;
    let up: [String; 2] = string_list(row.get("charIdList")).try_into().ok()?;
    let avail = avail_chars(detail, SIX_STAR);
    if row["count"].as_i64() != Some(2)
        || up[0] == up[1]
        || up.iter().any(|id| char_rarity(package, id) != Some(SIX_STAR) || !avail.contains(id))
        || (pool.rule_type == "CLASSIC_DOUBLE"
            && (pool.main_6_rarity_char_id == pool.sub_6_rarity_char_id
                || !up.contains(&pool.main_6_rarity_char_id)
                || !up.contains(&pool.sub_6_rarity_char_id)))
    {
        return None;
    }
    Some(Rule { up, first_threshold, second_threshold })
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
            && self.first.as_ref().is_none_or(|id| count > rule.first_threshold && rule.up.contains(id))
            && (!self.second_used || (self.first.is_some() && count > rule.second_threshold))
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
    if !(0..rule.first_threshold).contains(&count)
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
            None if self.ledger.last_count >= self.rule.first_threshold => Hint::Either,
            Some(first) if self.ledger.last_count >= self.rule.second_threshold => self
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
                        return Err(RuleError::internal("首次双UP选调结果不在当期双UP中"));
                    }
                    self.ledger.first = Some(char_id.to_string());
                }
                Hint::Other(id) => {
                    if id != char_id {
                        return Err(RuleError::internal("第二次双UP选调结果不是剩余目标"));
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
            .map_err(|_| RuleError::internal("双UP选调显示计数溢出"))?;
        let private = serde_json::to_value(&self.ledger)
            .map_err(|error| RuleError::internal(format!("双UP选调账本编码失败：{error}")))?;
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
