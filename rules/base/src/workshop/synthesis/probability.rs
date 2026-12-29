use super::cost::cost_targets_match;
use super::*;

/// `workshop_formula_drop` 规则：「产出 T{档} 品质的副产品时，副产品必定为 {物品名}」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForcedDrop {
    pub tier: i64,
    pub item_name: String,
}

fn tag_text_after<'a>(text: &'a str, anchor: &str) -> Option<&'a str> {
    let rest = &text[text.find(anchor)? + anchor.len()..];
    let end = rest.find("</>")?;
    Some(rest[..end].trim())
}

pub fn forced_drop_from_buffs(buffs: &[ActiveBuff], formula_type: &str) -> Option<ForcedDrop> {
    for buff in buffs {
        let desc = buff.description.as_str();
        if !desc.contains("品质的副产品时") || !desc.contains("必定为") {
            continue;
        }
        if !targets_match(buff, formula_type) {
            continue;
        }
        let tier_tag = some_or!(tag_text_after(desc, "产出<@cc.kw>"), continue);
        let tier = some_or!(tier_tag.strip_prefix('T').and_then(|digits| digits.parse::<i64>().ok()), continue);
        let item_name = some_or!(tag_text_after(desc, "必定为<@cc.kw>"), continue);
        if item_name.is_empty() {
            continue;
        }
        return Some(ForcedDrop {
            tier,
            item_name: item_name.to_string(),
        });
    }
    None
}

/// F_* 配方类型（由 BuffType 的 W_ 前缀推导，真实数据一一对应）。
pub(super) fn formula_type(formula: &WorkshopFormula) -> String {
    match formula.buff_type.strip_prefix("W_") {
        Some(rest) => format!("F_{rest}"),
        None => formula.buff_type.clone(),
    }
}

pub(super) fn targets_match(buff: &ActiveBuff, formula_type: &str) -> bool {
    buff.targets.is_empty()
        || buff
            .targets
            .iter()
            .any(|target| target.eq_ignore_ascii_case(formula_type))
}

pub fn ws_bonus_threshold(bonus_id: &str) -> i64 {
    bonus_id
        .rsplit(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(16)
}

pub(crate) struct ChargeSkill {
    pub id: &'static str,
    pub group: &'static str,
    pub ap: std::ops::RangeInclusive<i64>,
}

pub(super) const CHARGE_SKILLS: &[ChargeSkill] = &[
    ChargeSkill {
        id: "ws_bonus1_40", group: "workshop_formula_bonus1", ap: 1..=4 * AP_PER_POINT,
    },
    ChargeSkill {
        id: "ws_bonus2_80", group: "workshop_formula_bonus2", ap: 8 * AP_PER_POINT..=8 * AP_PER_POINT,
    },
];

pub(crate) fn charge_skill(id: &str) -> Option<&'static ChargeSkill> {
    CHARGE_SKILLS.iter().find(|skill| skill.id == id)
}

pub(super) fn first_tag_number(text: &str) -> Option<f64> {
    crate::skill_text::skill_values(text, 0).next()?.raw.parse().ok()
}

pub(super) fn first_tag_number_after(text: &str, anchor: &str) -> Option<f64> {
    let start = text.find(anchor)? + anchor.len();
    first_tag_number(&text[start..])
}

fn resource_tag_after(text: &str) -> Option<&str> {
    crate::skill_text::cc_terms(text).next()
}

fn percent_after(text: &str, anchor: &str) -> Option<f64> {
    let start = text.find(anchor)? + anchor.len();
    parse_percent_values(&text[start..]).first().copied()
}

fn keyword_name(text: &str) -> Option<&str> {
    let at = text.rfind("<@cc.kw>")?;
    let rest = &text[at + "<@cc.kw>".len()..];
    let end = rest.find("</>")?;
    Some(rest[..end].trim())
}

fn dorm_mood_threshold(desc: &str) -> i64 {
    let (_, rest) = some_or!(desc.split_once("宿舍内每有"), return 4);
    let (_, rest) = some_or!(rest.split_once("心情"), return 4);
    first_tag_number(rest)
        .map(|value| value.round() as i64)
        .filter(|value| *value > 0)
        .unwrap_or(4)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkshopProbContext {
    pub dorm_aps: Vec<f64>,
    pub dorm_names: HashSet<String>,
    pub resource_points: HashMap<String, i64>,
    pub dorm_mood_threshold_inclusive: bool,
}

impl WorkshopProbContext {
    pub fn dorm_low_mood(&self, threshold_points: i64) -> i64 {
        let threshold = threshold_points.saturating_mul(MOOD_AP_PER_POINT) as f64;
        self.dorm_aps
            .iter()
            .filter(|ap| {
                if self.dorm_mood_threshold_inclusive {
                    **ap <= threshold
                } else {
                    **ap < threshold
                }
            })
            .count() as i64
    }

    pub fn point(&self, id: &str) -> i64 {
        self.resource_points.get(id).copied().unwrap_or(0)
    }
}

pub(super) fn dorm_context(state: &mut PlayerState, names: &CharNameIndex) -> WorkshopProbContext {
    let mut ctx = WorkshopProbContext {
        dorm_mood_threshold_inclusive: workshop_dorm_threshold_fix_enabled(state),
        ..WorkshopProbContext::default()
    };
    for slot in crate::room::slot_ids(state, crate::room::DORMITORY_ROOM) {
        if crate::construction::completed_room_level(state, &slot, crate::room::DORMITORY_ROOM)
            .is_none_or(|level| level <= 0)
        {
            continue;
        }
        for inst in crate::room::room_members(state, &slot) {
            let key = inst.to_string();
            ctx.dorm_aps.push(read_building_ap(state, &key).unwrap_or(MAX_AP as f64));
            if let Some(name) = state.get_str(&["troop", "chars", &key, "charId"])
                .and_then(|id| names.name_of(&id))
            {
                ctx.dorm_names.insert(name.to_owned());
            }
        }
    }
    ctx
}

pub fn workshop_prob_context(
    state: &mut PlayerState,
    names: &CharNameIndex,
    package: Option<&Package>,
) -> RuleResult<WorkshopProbContext> {
    let mut ctx = dorm_context(state, names);
    // 资源点：优先用技能产出汇总（生产端 + 转化）；没有内容包时回退到官方存档存量。
    if let Some(package) = package {
        ctx.resource_points = crate::resource_points::resource_pool_from_state(state, package)?;
    } else if let Some(room_types) = state.object_keys(&["building", "rooms"]) {
        for room_type in room_types {
            for slot in state.object_keys(&["building", "rooms", &room_type]).unwrap_or_default() {
                let path = ["building", "rooms", &room_type, &slot, "buff", "point"];
                if let Some(Value::Object(points)) = state.get(&path) {
                    for (id, value) in points {
                        if let Some(amount) = value.as_i64() {
                            *ctx.resource_points.entry(id).or_insert(0) += amount;
                        }
                    }
                }
            }
        }
    }
    Ok(ctx)
}

fn resource_prob_extra(segment: &str, ctx: &WorkshopProbContext) -> Option<f64> {
    let (_, rest) = segment.split_once('每')?;
    if let Some(points) = crate::resource_points::resource_point_scaled_percent(segment, &ctx.resource_points) {
        return Some(points / 100.0);
    }
    let step = first_tag_number(rest).filter(|step| *step > 0.0)?;
    let points = ctx.point(resource_tag_after(rest)?).max(0) as f64;
    Some((points / step).floor() * percent_after(rest, "额外提升")?)
}

fn conditional_prob_extras(desc: &str, ctx: &WorkshopProbContext) -> f64 {
    let mut extra = 0.0;
    for segment in desc.split(['；', ';']) {
        if segment.contains("宿舍内每有") {
            continue;
        }
        if let Some(rate) = resource_prob_extra(segment, ctx) {
            extra += rate;
        }
        let Some((_, rest)) = segment.split_once("达到") else { continue };
        let Some(need) = first_tag_number(rest) else { continue };
        if resource_tag_after(segment).is_some_and(|point| ctx.point(point) >= need as i64) {
            extra += percent_after(rest, "额外提升").unwrap_or_default();
        }
    }
    if let Some((head, rest)) = desc.split_once("进驻在宿舍") {
        if keyword_name(head).is_some_and(|name| ctx.dorm_names.contains(name)) {
            extra += percent_after(rest, "额外提升").unwrap_or_default();
        }
    }
    extra
}

pub(crate) fn probability_factor(desc: &str, ctx: &WorkshopProbContext) -> Option<f64> {
    let (_, tail) = desc.split_once("副产品的产出概率")?;
    let clause = tail.split(['，', ',', '；', ';', '。']).next()?;
    let percent = crate::skill_text::percentages(clause).next()?;
    let extra = if desc.contains("宿舍内每有") {
        percent * ctx.dorm_low_mood(dorm_mood_threshold(desc)) as f64
    } else {
        percent + conditional_prob_extras(desc, ctx)
    };
    (extra > 0.0).then_some(1.0 + extra)
}

/// 副产物倍率在同一技能组内取最高值，不同组之间相乘。
pub fn extra_outcome_multiplier(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
) -> f64 {
    extra_outcome_multiplier_with_fix(buffs, formula, ctx, true)
}

pub(super) fn extra_outcome_multiplier_with_fix(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
    fixed: bool,
) -> f64 {
    let formula_type = formula_type(formula);
    let mut best: BTreeMap<String, f64> = BTreeMap::new();
    for buff in buffs {
        if !skill_matches_item(buff, formula) || (fixed && !cost_targets_match(buff, formula)) {
            continue;
        }
        if !targets_match(buff, &formula_type) {
            continue;
        }
        let desc = buff.description.as_str();
        if desc.contains("原始心情消耗为") {
            let need = some_or!(first_tag_number_after(desc, "原始心情消耗为"), continue);
            if (need * AP_PER_POINT as f64).round() as i64 != formula.ap_cost {
                continue;
            }
        }
        let factor = some_or!(probability_factor(desc, ctx), continue);
        let key = buff_group_key(&buff.buff_id).to_string();
        let entry = best.entry(key).or_insert(0.0);
        if factor > *entry {
            *entry = factor;
        }
    }
    best.values().fold(1.0, |acc, value| acc * value)
}

pub fn forced_drop_item(item_id: &str, forced: Option<&ForcedDrop>, items: &ItemCatalog) -> String {
    let forced = some_or!(forced, return item_id.to_string());
    // item_table 的 Rarity 从零开始，技能文本的 T3 对应 2。
    if items.rarity(item_id).map(|rarity| rarity + 1) != Some(forced.tier) {
        return item_id.to_string();
    }
    match items.id_by_name(&forced.item_name) {
        Some(forced_id) => forced_id.to_string(),
        None => item_id.to_string(),
    }
}
