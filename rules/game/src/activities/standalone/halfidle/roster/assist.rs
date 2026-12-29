use super::recruit::{eligible_char, pools};
use super::*;

fn remove_assist(
    troop: &mut Troop,
    recruit: &Recruit,
    owned: &OwnedInstances,
    package: &Package,
    char_id: &str,
) {
    let mobile = troop.npc.iter().any(|id| id == char_id);
    let owned = owned.contains_key(char_id);
    let keep_appointment = recorded(recruit, char_id)
        || mobile
        || (owned && initial_operator(package, char_id));
    let Some((key, operator)) = troop
        .chars
        .iter_mut()
        .find(|(_, operator)| operator.is_assist && operator.char_id == char_id)
    else {
        return;
    };
    if !keep_appointment {
        let key = key.clone();
        troop.chars.remove(&key);
        return;
    }
    operator.is_assist = false;
    if !owned && !mobile {
        operator.level = 1;
        operator.evolve_phase = 0;
        operator.skill_lvl = i64::from(char_rarity(package, char_id).is_some_and(|rarity| rarity >= 2));
        operator.default_skill_id.clear();
        operator.default_equip_id.clear();
    }
}

pub(in super::super) fn set_assist(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
    index: i64,
    assist_friend: &Value,
) -> RuleResult<Value> {
    let slots = super::super::tech::assist_slots(&progress.tech, content)?;
    let index = usize::try_from(index)
        .ok().filter(|index| *index < slots).or_bad_request("次生预案助战槽位尚未解锁")?;
    let selected = if assist_friend.is_null() {
        None
    } else {
        let assist = &assist_friend["assistChar"];
        let id = assist_id(assist).or_bad_request("次生预案助战干员缺少编号")?;
        Some((id, assist))
    };
    let owned = owned(player);
    let troop = &mut progress.troop;
    let recruit = &mut progress.recruit;
    let old = assist_id(&troop.assist[index]).map(str::to_owned);
    if let Some((id, assist)) = selected {
        let is_appointed = appointed(troop, recruit, id);
        let is_pack = pools(content)
            .filter(|pool| PoolKind::read(*pool) == Some(PoolKind::Pack))
            .any(|pool| strings(pool.list("CharData")).any(|char_id| char_id == id));
        if strings(content.constants.list("ForbiddenAssistCharIds")).any(|char_id| char_id == id)
            || is_pack
            || !content.detail.dict_record("GachaCharData", id)
                .is_some_and(|row| eligible_char(row, &owned, id))
            || troop.npc.iter().any(|npc| npc == id)
            || (!troop.extra_assist && !is_appointed)
            || (is_appointed && owned.contains_key(id) && !troop.has_assist(id))
        {
            return Err(RuleError::bad_request("该干员无法加入助战"));
        }
        add_operator(&mut troop.chars, package, id, true)?;
        if is_appointed && !recorded(recruit, id) {
            // 导入存档可能只在活动编队中保存随机任命记录。
            if let Some((pool, _)) = entries(content.detail.list("GachaPoolData"))
                .find(|(_, pool)| PoolKind::read(*pool) == Some(PoolKind::Normal))
            {
                recruit
                    .pool_gain
                    .entry(pool.to_owned())
                    .or_default()
                    .push(id.to_owned());
            }
        }
        for slot in &mut troop.assist {
            if assist_id(slot) == Some(id) {
                *slot = Value::Null;
            }
        }
        troop.assist[index] = assist.clone();
    } else {
        troop.assist[index] = Value::Null;
    }
    if let Some(old) = old.filter(|id| !troop.has_assist(id)) {
        remove_assist(troop, recruit, &owned, package, &old);
    }
    Ok(json!({}))
}
