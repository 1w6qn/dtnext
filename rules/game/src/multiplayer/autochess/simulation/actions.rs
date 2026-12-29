use super::preparation::add_bounty;
use super::*;

pub(super) fn operate_economy(
    run: &mut Run,
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    action: &str,
    args: &Value,
) -> RuleResult<Option<SceneNotice>> {
    let mut specialist = false;
    if action == "shopBuy" {
        let request_id = integer_arg(args, "requestId", "卫戍协议购买请求号无效")?;
        let purchase = Purchase {
            slot_id: integer_arg(args, "slotId", "卫戍协议商品槽位无效")?,
            is_special: args["isSpecial"] == true,
        };
        if let Some(previous) = run.purchases.get(&request_id) {
            if previous == &purchase {
                return Ok(None);
            }
            return Err(RuleError::bad_request("重复卫戍购买请求不一致"));
        }
        RuleError::reject_if(run.purchases.len() >= 256, "本回合卫戍协议购买次数超过限制")?;
        if data.is_legacy() {
            let goods = if purchase.is_special {
                &run.economy.special_goods
            } else {
                &run.economy.goods
            };
            if let Some(good) = goods.get(&i32::from(purchase.slot_id)) {
                let id = normal_id(season, &good.chess_id);
                let slot = &run.squad[id];
                specialist = super::super::chess_pool::definition(
                    package,
                    text(slot, "charId"),
                    text(slot, "tmplId"),
                )
                .and_then(|row| record_profession(package, &row))
                    == Some("SPECIAL");
            }
        }
        run.purchases.insert(request_id, purchase);
    }
    let (context, effects, economy) = run.effect_parts(data, season);
    let before = economy.shop_level;
    effects.operate_economy(&context, economy, action, args)?;
    let notice = (action == "shopUpgrade" && economy.shop_level > before)
        .then_some(SceneNotice::ShopLevel(i64::from(economy.shop_level)));
    if specialist {
        run.specialist_acquisitions = run.specialist_acquisitions.saturating_add(1);
    }
    Ok(notice)
}

pub(super) fn submit_boss_actions(
    boss: &mut BossSimulation,
    args: &Value,
    step: i32,
    seat: Option<usize>,
    active: impl Fn(u8) -> bool,
) -> RuleResult<Option<(SceneNotice, Vec<StepAction>)>> {
    let (player, invalid_seq, invalid_actions) = match seat {
        Some(index) => (
            index as u8,
            "无效的卫戍协议动作序号",
            "无效的卫戍协议领袖动作",
        ),
        None => (
            integer_arg(args, "playerIndex", "卫戍协议领袖席位无效")?,
            "卫戍协议领袖动作序号无效",
            "卫戍协议领袖动作无效",
        ),
    };
    let sequence = integer_arg(args, "sequence", invalid_seq)?;
    let mut actions = Vec::<StepAction>::deserialize(&args["actions"])
        .map_err(|_| RuleError::bad_request(invalid_actions))?;
    let damage = |boss: &BossSimulation| match seat {
        Some(_) => boss.damage_by_seat(player),
        None => boss.initial_hp.saturating_sub(boss.hp).max(0) as u64,
    };
    let before = damage(boss);
    let applied = some_or!(
        boss.apply(player, sequence, step, &actions, active)?,
        return Ok(None)
    );
    actions.truncate(applied);
    let notice = SceneNotice::BossDamage {
        before,
        after: damage(boss),
        total: boss.initial_hp,
    };
    Ok(Some((notice, actions)))
}

pub(super) fn apply_boss_bonds(run: &mut Run, season: &Value, actions: &[StepAction]) -> RuleResult {
    for action in actions
        .iter()
        .filter(|a| a.operation == super::super::boss::ADD_BOND_LAYER)
    {
        // 操作 12 已按领袖帧去重。按 339 的 isTemp 口径处理分桶，并核对变化后的总数。
        let args = &action.params;
        let change = BondLayerChange {
            bond_identifier: args[1] as u8,
            temporary: args[2] == 1,
            add_count: args[3] as i16,
            total_count: args[4] as i16,
        };
        let mut bonds = run.economy.bonds.clone();
        super::super::effects::apply_bond_changes(season, &run.economy, &mut bonds, args[0], &[change])?;
        run.economy.bonds = bonds;
        run.record_battle_bond_peaks();
    }
    Ok(())
}

pub(super) fn apply_bond_packet(run: &mut Run, season: &Value, args: &Value) -> RuleResult<bool> {
    let source = integer_arg(args, "source", "无效的盟约来源")?;
    let sequence = integer_arg(args, "sequence", "无效的盟约回报序号")?;
    let changes = Vec::<BondLayerChange>::deserialize(&args["changes"])
        .map_err(|_| RuleError::bad_request("无效的盟约回报"))?;
    let changed =
        run.effects
            .apply_bond_packet(season, &mut run.economy, source, sequence, &changes)?;
    if changed {
        run.record_battle_bond_peaks();
    }
    Ok(changed)
}

pub(super) fn apply_directive_choice(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    args: &Value,
) -> RuleResult {
    let (context, effects, economy) = run.effect_parts(data, season);
    effects.pick_directive(&context, economy, args)
}

pub(super) fn skill_target(args: &Value) -> RuleResult<(u8, Vec<i32>)> {
    let target = integer_arg(args, "targetType", "无效的卫戍协议策略目标")?;
    let params = Vec::<i32>::deserialize(&args["params"])
        .map_err(|_| RuleError::bad_request("无效的卫戍协议策略参数"))?;
    Ok((target, params))
}

pub(super) fn apply_player_skill(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    args: &Value,
) -> RuleResult {
    let (target, params) = skill_target(args)?;
    let (context, effects, economy) = run.effect_parts(data, season);
    let directive = effects.directive_id(season, context.band_id, context.round, economy);
    if season["skillInfoDataDict"][directive]["bandId"] != "band_treasure" {
        return effects.use_skill_with_context(&context, economy, target, &params);
    }
    let (enemy_id, position, coin) =
        effects.use_treasure_skill(&context, economy, target, &params)?;
    let effect = BountyEffect {
        effect_id: directive.to_owned(),
        enemy_id,
        count: 1,
        coin,
        rounds: 0,
        reward_on_victory: false,
    };
    add_bounty(run, effect, Some(position));
    Ok(())
}
