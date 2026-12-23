use super::{
    event, map, random, resource,
    runtime::{ActionContext, Theme},
};
use dtnext_data::record::key_values;
use dtnext_rules_core::{ext, prelude::*, tables::RLV2_TABLE};
mod copper;
mod fragment;
mod sami;
mod scrap;
mod sea;
pub use copper::{copper_command, CopperCommand, CopperResult};
pub use fragment::{
    alchemy, alchemy_reward, lose_fragment, set_troop_carry, upgrade_node, use_inspiration,
};
pub use sami::{confirm_predict, use_totem, UseTotemOutcome};
pub(super) use scrap::apply_legacy;
pub use scrap::{
    scrap_change_vehicle, scrap_discard, scrap_identify, scrap_sacrifice_choice,
    ScrapIdentifyOutcome,
};
pub use sea::dice_choice;

pub(super) fn initial(
    s: &mut PlayerState,
    p: &Package,
    which: Theme,
    t: &str,
    mode: i64,
    grade: i64,
    preset: Option<&str>,
) -> RuleResult<Value> {
    let m = p
        .record(RLV2_TABLE, "Modules", t)
        .or_internal("缺少主题模块")?;
    Ok(match which {
        Theme::Phantom => json!({}),
        Theme::Mizuki => {
            let count = m
                .table("Dice")
                .and_then(|d| {
                    d.records("DicePredefines").find(|r| {
                        r.i64_or_zero("ModeGrade") == grade
                            && r.i64_or_zero("ModeId") == mode
                            && r.nonempty_str("PredefinedId") == preset
                    })
                })
                .map(|r| r.i64_or_zero("InitialDiceCount"))
                .unwrap_or_default();
            json!({"san":{"sanity":100},"dice":{"id":"","count":count}})
        }
        Theme::Sami => sami::init(m, grade)?,
        Theme::Sarkaz => fragment::init(s, m)?,
        Theme::Sui => {
            json!({"copper":{"bag":{},"redrawCost":0,"redrawFreeze":false,"redrawFreezeCnt":0},"wrath":{"wraths":[],"newWrath":0},"sky":{"zones":{}}})
        }
        Theme::Black => {
            json!({"gridZone":{"stepRemain":0,"needConfirmStepZero":false,"zones":{}},"scrap":{"activeVehicle":{"isWalk":true,"instId":null},"inventory":{},"limit":if grade>=7{8}else{10}},"weather":{"currentMain":null,"currentSub":null,"effectArea":{},"weatherStep":0}})
        }
    })
}
pub(super) fn enter(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    let mut ctx = ActionContext::new(s, p, now)?;
    match Theme::parse(&ctx.theme)? {
        Theme::Sami => sami::predict(&mut ctx),
        Theme::Mizuki => sea::enter(&mut ctx),
        Theme::Sui => copper::enter(&mut ctx),
        _ => Ok(()),
    }
}
fn change(s: &mut PlayerState, path: &[&str], delta: i64, cap: i64) -> RuleResult<i64> {
    let n = s
        .get_i64_or_zero(path)
        .checked_add(delta)
        .or_internal("模块数值溢出")?;
    RuleError::reject_if(n < 0, "模块资源不足")?;
    s.set_i64(path, n.min(cap))?;
    Ok(n.min(cap))
}
pub(super) fn grant(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    kind: &str,
    id: &str,
    n: i64,
    _pushes: &mut Vec<Value>,
) -> RuleResult {
    let mut c = ActionContext::new(s, p, now)?;
    let m = c.modules()?;
    match kind {
        "SAN_POINT" => {
            change(s, &["rlv2", "current", "module", "san", "sanity"], n, 100)?;
        }
        "DICE_POINT" => {
            change(
                s,
                &["rlv2", "current", "module", "dice", "count"],
                n,
                i64::MAX,
            )?;
        }
        "DICE_TYPE" => {
            s.set_value(&["rlv2", "current", "module", "dice", "id"], json!(id))?;
        }
        "VISION" => {
            let max = m
                .table("Vision")
                .and_then(|v| v.table("ModuleConsts"))
                .and_then(|v| v.i64("MaxVision"))
                .or_internal("缺少 MaxVision")?;
            let value = change(s, &["rlv2", "current", "module", "vision", "value"], n, max)?;
            s.set_value(
                &["rlv2", "current", "module", "vision", "isMax"],
                json!(value == max),
            )?;
            if s.get_i64_or_zero(&["rlv2", "current", "player", "cursor", "zone"]) > 0 {
                map::project(s, p, false)?;
            }
        }
        "CHAOS" | "CHAOS_LEVEL" | "CHAOS_PURIFY" => sami::chaos(&mut c, kind, n)?,
        "MAX_WEIGHT" => {
            let path = if c.theme == "rogue_6" {
                ["rlv2", "current", "module", "scrap", "limit"]
            } else {
                ["rlv2", "current", "module", "fragment", "limitWeight"]
            };
            change(s, &path, n, i64::MAX)?;
        }
        "SPECIAL_ZONE_AP" if c.theme == "rogue_5" => {
            let z = s
                .get_i64(&["rlv2", "current", "player", "cursor", "zone"])
                .or_internal("天空区域缺失")?
                .to_string();
            change(
                s,
                &["rlv2", "current", "module", "sky", "zones", &z, "ap"],
                n,
                i64::MAX,
            )?;
        }
        "SPECIAL_ZONE_AP" => {
            change(
                s,
                &["rlv2", "current", "module", "gridZone", "stepRemain"],
                n,
                i64::MAX,
            )?;
        }
        "COPPER_DRAW_NUM" => {
            let path = ["rlv2", "run", "drawExtra"];
            let count = ext::ext_get_i64(s, &path).unwrap_or(0);
            ext::ext_set_i64(s, &path, count + n)?;
        }
        "DISASTER_TYPE" => {
            s.set_value(
                &["rlv2", "current", "module", "disaster", "curDisasterId"],
                json!(id),
            )?;
        }
        "WRATH" => {
            s.set_value(
                &["rlv2", "current", "module", "wrath", "wrathId"],
                json!(id),
            )?;
        }
        "EXPLORE_TOOL" => {
            s.set_value(
                &["rlv2", "current", "inventory", "exploreTool", id],
                json!({"id":id,"ts":now}),
            )?;
        }
        "FRAGMENT" if n < 0 => fragment::pay(s, id, -n)?,
        "TOTEM" | "FRAGMENT" | "COPPER" | "SCRAP" => {
            RuleError::reject_if(n < 0, "消耗实例需指定编号")?;
            for _ in 0..n {
                match kind {
                    "TOTEM" => sami::add(&mut c, id)?,
                    "FRAGMENT" => fragment::add(&mut c, id)?,
                    "COPPER" => copper::add(&mut c, id)?,
                    _ => scrap::add(&mut c, id)?,
                }
            }
        }
        "LOCKED_TREASURE" | "NODE_BUOY" | "PILL" | "BIGPILL" | "LEGACY" => {
            change(
                s,
                &["rlv2", "current", "inventory", "consumable", id],
                n,
                i64::MAX,
            )?;
        }
        _ => {
            return Err(RuleError::internal(format!(
                "{} 尚未绑定的模块物品 {kind}/{id}",
                c.theme
            )))
        }
    }
    Ok(())
}
