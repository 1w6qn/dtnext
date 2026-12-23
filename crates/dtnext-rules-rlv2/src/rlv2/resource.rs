use super::{effect, random, recruit, runtime, topic};
use dtnext_data::record::key_values;
use dtnext_rules_core::{ext, prelude::*, tables::RLV2_TABLE};

const TYPES: &[&str] = &[
    "NONE",
    "HP",
    "HPMAX",
    "GOLD",
    "POPULATION",
    "EXP",
    "SQUAD_CAPACITY",
    "RECRUIT_TICKET",
    "UPGRADE_TICKET",
    "RELIC",
    "BP_POINT",
    "GROW_POINT",
    "BAND",
    "ACTIVE_TOOL",
    "CAPSULE",
    "POOL",
    "RL_BP",
    "RL_GP",
    "KEY_POINT",
    "SAN_POINT",
    "DICE_POINT",
    "DICE_TYPE",
    "SHIELD",
    "LOCKED_TREASURE",
    "CUSTOM_TICKET",
    "TOTEM",
    "TOTEM_EFFECT",
    "FEATURE",
    "VISION",
    "CHAOS",
    "CHAOS_PURIFY",
    "CHAOS_LEVEL",
    "EXPLORE_TOOL",
    "FRAGMENT",
    "MAX_WEIGHT",
    "DISASTER",
    "DISASTER_TYPE",
    "ABSTRACT_DISASTER",
    "PILL",
    "BIGPILL",
    "COPPER",
    "COPPER_BUFF",
    "DIVINATION_KIT",
    "WRATH",
    "SPECIAL_ZONE_AP",
    "COPPER_DRAW_NUM",
    "STASH_RECRUIT_LIMIT",
    "NODE_BUOY",
    "SCRAP",
    "LEGACY",
    "CHARACTER",
];

pub(super) fn detail<'a>(s: &mut PlayerState, p: &'a Package) -> RuleResult<Record<'a>> {
    p.record(RLV2_TABLE, "Details", &runtime::theme(s)?)
        .or_internal("缺少集成战略主题定义")
}

pub(super) fn item_type(d: Record<'_>, id: &str) -> RuleResult<&'static str> {
    d.dict_record("Items", id)
        .and_then(|item| item.native_enum_i32("Type").or_else(|| item.i64("Type")))
        .and_then(|n| TYPES.get(n as usize))
        .copied()
        .ok_or_else(|| RuleError::internal(format!("集成战略物品定义缺失或类型无效 {id}")))
}

pub(super) fn next_instance(s: &mut PlayerState, prefix: &str) -> RuleResult<String> {
    let key = &["rlv2", "run", "nextItem"];
    let n = ext::ext_get_i64(s, key).or_internal("单局缺少物品序号")?;
    ext::ext_set_i64(s, key, n + 1)?;
    Ok(format!("{prefix}_{n}"))
}

pub(super) fn held(s: &mut PlayerState) -> std::collections::BTreeSet<String> {
    s.object_rows(&["rlv2", "current", "inventory", "relic"])
        .into_iter()
        .flatten()
        .filter_map(|(_, v)| Some(v.get_str("id")?.into_owned()))
        .collect()
}

pub(super) fn draw(s: &mut PlayerState, p: &Package, pool: &str) -> RuleResult<String> {
    let d = detail(s, p)?;
    let owned = held(s);
    let theme = runtime::theme(s)?;
    let fragment = p
        .record(RLV2_TABLE, "Modules", &theme)
        .and_then(|m| m.table("Fragment"));
    let mut candidates = Vec::new();
    for (id, item) in key_values(d.list("Items")) {
        let ty = item.i64_or_zero("Type");
        let rarity = item.i64_or_zero("Rarity");
        let sub = item.i64_or_zero("SubType");
        let eligible = match pool {
            "relic" | "pool_meide_challenge" | "pool_small_gift" | "pool_treasure" => {
                ty == 9
                    && sub == 0
                    && (2..=4).contains(&rarity)
                    && !owned.contains(id)
                    && (pool != "pool_small_gift" || rarity == 2)
                    && (pool != "pool_treasure" || rarity >= 3)
            }
            "recruit_ticket"
            | "pool_recruit_1"
            | "pool_init_recruit_random_sp"
            | "pool_init_recruit_random_vip" => {
                ty == 7
                    && recruit::PROFESSIONS.iter().any(|job| {
                        let suffix = match pool {
                            "pool_init_recruit_random_sp" => "_sp",
                            "pool_init_recruit_random_vip" => "_vip",
                            _ => "",
                        };
                        id == format!("{theme}_recruit_ticket_{job}{suffix}")
                    })
            }
            "totem_R" => ty == 25 && sub == 4,
            "totem_G" => ty == 25 && sub == 8,
            "pool_all_totem" => ty == 25 && matches!(sub, 4 | 8),
            "pool_fragment_3" | "pool_fragment_4" | "pool_fragment_5" => {
                ty == 33
                    && fragment
                        .and_then(|m| m.dict_record("FragmentData", id))
                        .and_then(|f| f.i64("Type"))
                        == Some(match pool {
                            "pool_fragment_3" => 1,
                            "pool_fragment_4" => 2,
                            _ => 3,
                        })
            }
            "pool_scrap_3" | "pool_scrap_7" | "pool_scrap_8" | "pool_scrap_9" | "pool_scrap_18" => {
                ty == 48 && !owned.contains(id)
            }
            "pool_remix_band" => ty == 12 && !owned.contains(id),
            _ => return Err(RuleError::internal(format!("未绑定奖励池 {theme}/{pool}"))),
        };
        if eligible {
            candidates.push(id);
        }
    }
    RuleError::internal_if(candidates.is_empty(), &format!("奖励池为空 {theme}/{pool}"))?;
    Ok(candidates[random::below(s, "resource", pool, candidates.len())?].to_owned())
}

fn change_number(
    s: &mut PlayerState,
    kind: &str,
    id: &str,
    delta: i64,
    exact: bool,
) -> RuleResult<bool> {
    let path: &[&str] = match kind {
        "HP" => &["rlv2", "current", "player", "property", "hp", "current"],
        "HPMAX" => &["rlv2", "current", "player", "property", "hp", "max"],
        "GOLD" => &["rlv2", "current", "player", "property", "gold"],
        "POPULATION" => &["rlv2", "current", "player", "property", "population", "max"],
        "SQUAD_CAPACITY" => &["rlv2", "current", "player", "property", "capacity"],
        "SHIELD" => &["rlv2", "current", "player", "property", "shield"],
        "KEY_POINT" | "DIVINATION_KIT" => &["rlv2", "current", "inventory", "consumable", id],
        "STASH_RECRUIT_LIMIT" => &["rlv2", "current", "inventory", "stashRecruitLimit"],
        _ => return Ok(false),
    };
    let old = s.get_i64(path).unwrap_or_default();
    let floor = match kind {
        "HPMAX" => 1,
        "POPULATION" => s
            .get_i64(&[
                "rlv2",
                "current",
                "player",
                "property",
                "population",
                "cost",
            ])
            .unwrap_or_default(),
        _ => 0,
    };
    RuleError::reject_if(exact && old + delta < floor, "局内资源不足")?;
    let mut amount = (old + delta).max(floor);
    if kind == "HP" {
        let cap = s
            .get_i64(&["rlv2", "current", "player", "property", "hp", "max"])
            .or_internal("缺少生命上限")?;
        if cap > 0 {
            amount = amount.min(cap);
        }
    }
    s.set_i64(path, amount)?;
    if kind == "HPMAX" {
        let current =
            s.get_i64_or_zero(&["rlv2", "current", "player", "property", "hp", "current"]);
        change_number(s, "HP", "", (amount - old).max(1 - current), false)?;
    }
    Ok(true)
}

pub(super) fn pay(s: &mut PlayerState, p: &Package, id: &str, count: i64) -> RuleResult {
    RuleError::reject_if(count < 0, "负数支付")?;
    let kind = item_type(detail(s, p)?, id)?;
    if !change_number(s, kind, id, -count, true)? {
        topic::grant(s, p, 0, kind, id, -count, &mut Vec::new())?;
    }
    if kind == "GOLD" {
        fact(s, "goldSpent", None, count)?;
    }
    if runtime::theme(s)? == "rogue_2" {
        super::scene::mission::spent(s, id, count)?;
    }
    Ok(())
}

pub(super) fn lose(s: &mut PlayerState, p: &Package, id: &str, count: i64) -> RuleResult {
    let kind = item_type(detail(s, p)?, id)?;
    if !change_number(s, kind, id, -count, false)? {
        let k = match kind {
            "SAN_POINT" => Some(("san", "sanity")),
            "DICE_POINT" => Some(("dice", "count")),
            "VISION" => Some(("vision", "value")),
            "CHAOS" => Some(("chaos", "value")),
            _ => None,
        };
        let loss = match k {
            Some((m, key)) => count.min(
                s.get_i64(&["rlv2", "current", "module", m, key])
                    .or_internal("缺少主题资源")?,
            ),
            None => count,
        };
        topic::grant(s, p, 0, kind, id, -loss, &mut Vec::new())?;
    }
    Ok(())
}

fn add_exp(s: &mut PlayerState, d: Record<'_>, amount: i64) -> RuleResult {
    let path = &["rlv2", "current", "player", "property"];
    let row = s.object_row(path).or_internal("缺少局内属性")?;
    let mut level = row.get_i64("level").or_internal("缺少局内等级")?;
    let limit = row.get_i64("maxLevel").or_internal("缺少等级上限")?;
    let mut exp = row.get_i64("exp").unwrap_or(0) + amount;
    let table = d.table("DetailConst").or_internal("缺少等级配置")?;
    while level < limit {
        let next = table
            .records("PlayerLevelTable")
            .find(|v| v.i64("Key") == Some(level + 1))
            .and_then(|v| v.table("Value"))
            .or_internal("缺少升级经验表")?;
        let need = next.i64("Exp").or_internal("缺少升级经验")?;
        if exp < need {
            break;
        }
        exp -= need;
        level += 1;
        for (key, kind) in [
            ("PopulationUp", "POPULATION"),
            ("SquadCapacityUp", "SQUAD_CAPACITY"),
            ("MaxHpUp", "HPMAX"),
        ] {
            let n = next.i64_or_zero(key);
            if n != 0 {
                change_number(s, kind, "", n, false)?;
            }
        }
    }
    s.set_i64(&["rlv2", "current", "player", "property", "level"], level)?;
    s.set_i64(&["rlv2", "current", "player", "property", "exp"], exp)?;
    Ok(())
}

pub(super) fn fact(s: &mut PlayerState, key: &str, id: Option<&str>, n: i64) -> RuleResult {
    let path: &[&str] = match id {
        Some(id) => &["rlv2", "run", "facts", key, id],
        None => &["rlv2", "run", "facts", key],
    };
    let old = ext::ext_get_i64(s, path).unwrap_or_default();
    ext::ext_set_i64(s, path, old + n)?;
    Ok(())
}

pub(super) fn record_item(s: &mut PlayerState, key: &str, id: &str) -> RuleResult {
    let path = &["rlv2", "run", "record", key];
    let mut items: Vec<String> = ext::ext_read(s, path)?.unwrap_or_default();
    items.push(id.into());
    ext::ext_write(s, path, &items)?;
    Ok(())
}

pub(super) fn grant(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    id: &str,
    count: i64,
    source: &str,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    RewardFlow::default().grant(s, p, now, id, count, source, pushes)
}

#[derive(Default)]
pub(super) struct RewardFlow {
    active: Vec<String>,
}
impl RewardFlow {
    pub(super) fn grant(
        &mut self,
        s: &mut PlayerState,
        p: &Package,
        now: i64,
        id: &str,
        count: i64,
        source: &str,
        pushes: &mut Vec<Value>,
    ) -> RuleResult {
        if count > 0 && self.active.iter().any(|ancestor| ancestor == id) {
            return Err(RuleError::internal(format!(
                "即时奖励递归 {} → {id} ({source})",
                self.active.join(" → ")
            )));
        }
        self.active.push(id.to_owned());
        let result = self.apply(s, p, now, id, count, source, pushes);
        self.active.pop();
        result
    }
    fn apply(
        &mut self,
        s: &mut PlayerState,
        p: &Package,
        now: i64,
        id: &str,
        count: i64,
        source: &str,
        pushes: &mut Vec<Value>,
    ) -> RuleResult {
        if count < 0 {
            return lose(s, p, id, -count);
        }
        if count == 0 {
            return Ok(());
        }
        let d = detail(s, p)?;
        if d.dict_record("Items", id).is_none() {
            for _ in 0..count {
                let result = draw(s, p, id)?;
                self.grant(s, p, now, &result, 1, source, pushes)?;
                if item_type(d, &result)? == "RELIC" {
                    pushes.push(json!({"path":"rlv2GotRandRelic","payload":{"idList":[result]}}));
                }
            }
            return Ok(());
        }
        let kind = item_type(d, id)?;
        let n = effect::reward_count(s, p, id, count, source)?;
        fact(s, "items", Some(id), n)?;
        match kind {
            "EXP" => fact(s, "expGained", None, n)?,
            "GOLD" => fact(s, "goldGained", None, n)?,
            _ => {}
        }
        if change_number(s, kind, id, n, false)? {
            return super::settle::refresh_inner(s, p);
        }
        match kind {
            "EXP" => add_exp(s, d, n)?,
            "SAN_POINT" => {
                let path = &["rlv2", "current", "module", "san", "sanity"];
                let previous = s.get_i64_or_zero(path);
                topic::grant(s, p, now, kind, id, n, pushes)?;
                let actual = s.get_i64_or_zero(path) - previous;
                if actual > 0 {
                    super::scene::mission::san(s, actual)?;
                }
            }
            "RECRUIT_TICKET" | "UPGRADE_TICKET" | "CUSTOM_TICKET" => {
                recruit::issue(s, p, now, id, n, source)?;
            }
            "RELIC" | "BAND" | "FEATURE" => {
                for _ in 0..n {
                    let index = next_instance(s, "r")?;
                    let mut item = json!({"index":index,"id":id,"count":1,"ts":now});
                    if let Some(layer) = effect::initial_layer(d, id) {
                        item["layer"] = json!(layer);
                    }
                    s.set_value(&["rlv2", "current", "inventory", "relic", &index], item)?;
                    if kind == "RELIC" {
                        record_item(s, "relicList", id)?;
                    }
                    effect::acquire_in(self, s, p, now, "Relics", id, pushes)?;
                    effect::refresh_layers(s, p)?;
                }
            }
            "ACTIVE_TOOL" => {
                s.set_value(
                    &["rlv2", "current", "inventory", "trap"],
                    json!({"id":id,"count":n,"ts":now}),
                )?;
                record_item(s, "activeToolList", id)?;
            }
            "CAPSULE" => {
                s.set_value(
                    &["rlv2", "current", "buff", "capsule"],
                    json!({"id":id,"ts":now}),
                )?;
                record_item(s, "capsuleList", id)?;
            }
            _ => topic::grant(s, p, now, kind, id, n, pushes)?,
        }
        super::settle::refresh_inner(s, p)
    }
}
