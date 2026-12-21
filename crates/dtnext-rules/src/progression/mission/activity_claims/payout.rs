use super::{act9d0, default_activity, mission_only};
use crate::{act19side, act20side, act21side, act27side, act29side, act38side, act44side, act46side};
use crate::act42side::{content as gunsmith, economy as pacifier};
use dtnext_rules_core::activity::act25side as lone_trail;
use dtnext_rules_core::mission::MissionDef;
use dtnext_rules_core::prelude::*;
use std::borrow::Cow;

pub(super) fn rewards<'a>(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &'a MissionDef,
    generic_act9d0: bool,
) -> RuleResult<Cow<'a, [RewardBundle]>> {
    if generic_act9d0 {
        return act9d0::claim_rewards(state, pkg, meta).map(Cow::Owned);
    }
    let edition = meta.mission_group.as_str();
    let rerun = match edition {
        crate::default_activity::ID => return Ok(Cow::Owned(default_activity::rewards(meta))),
        mission_only::ID => return mission_only::task_rewards(pkg, meta).map(Cow::Owned),
        crate::act13d5::RERUN => {
            return Ok(Cow::Owned(meta.rewards.iter().cloned()
                .flat_map(|reward| crate::act13d5::rerun_rewards(pkg, state, reward))
                .collect()));
        }
        act19side::ORIGINAL | act19side::RERUN => edition == act19side::RERUN,
        act21side::ORIGINAL | act21side::RERUN => {
            RuleError::internal_if(meta.rewards.is_empty(), "宴会菜单缺少奖励定义")?;
            edition == act21side::RERUN
        }
        lone_trail::ORIGINAL | lone_trail::RERUN => {
            RuleError::internal_if(meta.rewards.is_empty(), "孤星指令目录缺少奖励定义")?;
            edition == lone_trail::RERUN
        }
        act29side::ORIGINAL | act29side::RERUN => edition == act29side::RERUN,
        gunsmith::ORIGINAL | gunsmith::RERUN => {
            RuleError::internal_if(meta.rewards.is_empty(), "哄睡指标缺少奖励定义")?;
            edition == gunsmith::RERUN
        }
        act20side::RERUN | act27side::RERUN | act38side::RERUN | act44side::RERUN | act46side::RERUN => true,
        _ => return Ok(Cow::Borrowed(&meta.rewards)),
    };
    let mut grants = Vec::with_capacity(meta.rewards.len());
    for mut reward in meta.rewards.iter().cloned() {
        resolve_type(pkg, edition, &mut reward)?;
        if rerun && reward.item_type == "FURN" {
            grants.extend(match edition {
                act21side::RERUN => act21side::economy::replicate_furniture(state, pkg, &reward)?,
                lone_trail::RERUN => crate::act25side::replicate_furniture(state, pkg, &reward)?,
                _ => dtnext_rules_core::reward::replicate_furniture(state, pkg, edition, &reward)?,
            });
        } else {
            grants.push(reward);
        }
    }
    Ok(Cow::Owned(grants))
}

// 历史任务表沿用旧物品类型编号，按各期奖励目录还原。
fn resolve_type(pkg: &Package, edition: &str, reward: &mut RewardBundle) -> RuleResult {
    use act21side::economy::{ORIGINAL_COIN, RERUN_COIN};
    let id = reward.id.as_str();
    reward.item_type = match (edition, id) {
        (act19side::ORIGINAL | act19side::RERUN, _) => match id {
            "char_135_halo" => "CHAR".into(),
            _ if id.starts_with("furni_") => "FURN".into(),
            _ => dtnext_rules_core::item::item_type_name(pkg, id)
                .ok_or_else(|| RuleError::internal(format!("绿野幻梦任务奖励定义缺失：{id}")))?,
        },
        (act21side::ORIGINAL | act21side::RERUN, ORIGINAL_COIN | RERUN_COIN)
        | (act29side::ORIGINAL | act29side::RERUN, "act29side_token_erin" | "act29side_token_erin_rep_1")
        | (lone_trail::ORIGINAL | lone_trail::RERUN, lone_trail::ORIGINAL_COIN | lone_trail::RERUN_COIN)
        | (gunsmith::ORIGINAL | gunsmith::RERUN, pacifier::ORIGINAL_COIN | pacifier::RERUN_COIN) => {
            "ACTIVITY_ITEM".into()
        }
        (lone_trail::ORIGINAL | lone_trail::RERUN, "char_1031_slent2")
        | (gunsmith::ORIGINAL | gunsmith::RERUN, "char_4194_rmixer") => "CHAR".into(),
        (lone_trail::ORIGINAL | lone_trail::RERUN | gunsmith::ORIGINAL | gunsmith::RERUN, _) => match id {
            "mod_unlock_token" => "MATERIAL".into(),
            _ if id.starts_with("furni_") => "FURN".into(),
            _ if matches!(edition, lone_trail::ORIGINAL | lone_trail::RERUN) => {
                return Err(RuleError::internal("孤星指令目录奖励类型无效"));
            }
            _ => return Err(RuleError::internal("哄睡指标奖励类型无效")),
        },
        _ => return Ok(()),
    };
    Ok(())
}
