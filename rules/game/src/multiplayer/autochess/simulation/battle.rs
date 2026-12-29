use super::*;

fn is_perfect_report(args: &Value, no_leaks: bool) -> bool {
    no_leaks
        && args["fromRejoin"] != true
        && args["escapedTokens"].as_array().is_none_or(Vec::is_empty)
}

const INVALID_ESCAPE: &str = "无效的卫戍协议漏怪实例";

pub(super) struct BattleReport {
    pub(super) escaped: Vec<i32>,
    pub(super) tokens: Vec<i32>,
    has_enemies: bool,
    life_loss: i64,
}

impl BattleReport {
    pub(super) fn read(
        run: &Run,
        data: &AutoChessData,
        args: &Value,
        seat: Option<usize>,
    ) -> RuleResult<Self> {
        RuleError::reject_if(
            int(args, "round") != i64::from(run.round),
            "卫戍协议战报回合不匹配",
        )?;
        let mut count = 0;
        let mut treasures = BTreeSet::new();
        for (ids, spawn) in round_enemy_ranges(&run.enemy_plan, run.round) {
            count = ids.end - 1;
            if spawn.is_treasure() {
                treasures.extend(ids);
            }
        }
        let invalid = if seat.is_some() {
            INVALID_ESCAPE
        } else {
            "卫戍协议战报敌方单位不匹配"
        };
        let raw = args["escaped"]
            .as_array()
            .or_bad_request("缺少卫戍协议战报")?;
        let escaped = read_escaped(raw, invalid, |id| (1..=count).contains(&id))?;
        let tokens = escaped_tokens(data, args, seat.unwrap_or(0), escaped.len())?;
        let life_loss = tokens.len() + escaped.iter().filter(|&id| !treasures.contains(id)).count();
        Ok(Self {
            escaped,
            tokens,
            has_enemies: count > 0,
            life_loss: life_loss as i64,
        })
    }

    pub(super) fn apply(&self, run: &mut Run, season: &Value, args: &Value) -> RuleResult<bool> {
        let escaped: BTreeSet<_> = self.escaped.iter().copied().collect();
        let mut killed: BTreeSet<_> = args["killed"]
            .array_items()
            .filter_map(|id| i32::try_from(id.as_i64()?).ok())
            .collect();
        // 漏怪仍可能进入联防，不能在各自行动阶段重复领取击杀赏金。
        killed.retain(|id| !escaped.contains(id));
        settle_treasures(run, |id| killed.contains(&id) || escaped.contains(&id))?;
        let perfect = is_perfect_report(args, self.life_loss == 0);
        let mut rewarded = BTreeSet::new();
        for (instances, spawn) in round_enemy_ranges(&run.enemy_plan, run.round) {
            let effect = some_or!(spawn.bounty(&run.bounties), continue);
            let count = if effect.reward_on_victory {
                i32::from(perfect && rewarded.insert(spawn.effect_instance_id))
            } else {
                instances.filter(|id| killed.contains(id)).count() as i32
            };
            run.effects
                .credit_next_round(i32::from(effect.coin) * count)?;
        }
        run.effects
            .record_self_battle_survivors(season, &mut run.economy, &args["characters"])?;
        Ok(self.has_enemies && perfect)
    }
}

fn escaped_tokens(
    data: &AutoChessData,
    args: &Value,
    seat: usize,
    ordinary: usize,
) -> RuleResult<Vec<i32>> {
    let Some(tokens) = args["escapedTokens"]
        .as_array()
        .filter(|tokens| !tokens.is_empty())
    else {
        return Ok(Vec::new());
    };
    let total = ordinary + tokens.len();
    let mut ordinals = BTreeSet::new();
    let identifiers: BTreeSet<_> = rows(&data.shared, "randomEnemyAttributeDict")?
        .values()
        .filter_map(|row| row["extraEnemyIdentifier"].as_i64().filter(|&id| id > 0))
        .collect();
    // 高 16 位是衍生敌人标识，低两字节分别是漏怪序号和原席。
    read_escaped(tokens, INVALID_ESCAPE, |id| {
        let ordinal = ((id >> 8) & 255) as usize;
        (id & 255) as usize == seat
            && total <= 255
            && (1..=total).contains(&ordinal)
            && identifiers.contains(&i64::from(id >> 16))
            && ordinals.insert(ordinal)
    })
}

fn read_escaped(
    raw: &[Value],
    invalid: &str,
    mut known: impl FnMut(i32) -> bool,
) -> RuleResult<Vec<i32>> {
    let mut ids = BTreeSet::new();
    raw.iter()
        .map(|value| {
            value
                .as_i64()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|&id| known(id) && ids.insert(id))
                .or_bad_request(invalid)
        })
        .collect()
}

pub(super) fn credit_boss_treasures(run: &mut Run, boss: &BossSimulation, instance_offset: i32) -> RuleResult {
    settle_treasures(run, |id| {
        boss.enemy_finished.contains(&(id + instance_offset))
    })
}

fn settle_treasures(run: &mut Run, disappeared: impl Fn(i32) -> bool) -> RuleResult {
    for (mut instances, spawn) in round_enemy_ranges(&run.enemy_plan, run.round) {
        if !spawn.is_treasure() {
            continue;
        }
        if let Some(row) = run
            .bounties
            .iter_mut()
            .find(|row| row.effect_instance_id == spawn.effect_instance_id && row.active(run.round))
        {
            row.removed = instances.any(&disappeared);
            if !row.removed {
                run.effects.credit_next_round(i32::from(row.effect.coin))?;
            }
        }
    }
    Ok(())
}

pub(super) fn round_enemy_ranges(
    plan: &[EnemyPlan],
    round: u8,
) -> impl Iterator<Item = (std::ops::Range<i32>, &EnemyPlan)> {
    plan.iter()
        .filter(move |spawn| spawn.round == round)
        .scan(1, |next_id, spawn| {
            let end = *next_id + i32::from(spawn.count);
            let instances = *next_id..end;
            *next_id = end;
            Some((instances, spawn))
        })
}

// Original V3_1 scene plans also use types 8 and 9. They occur in
// ordinary waves as well as boss rounds and must retain their wire IDs.
fn valid_native_enemy_type(version: &str, enemy_type: u8) -> bool {
    enemy_type <= 7 || (super::super::data::is_regulation_version(version) && matches!(enemy_type, 8 | 9))
}

pub(super) fn load_enemies(run: &mut Run, args: &Value) -> RuleResult {
    let plan = Vec::<EnemyPlan>::deserialize(&args["roundEnemies"])
        .map_err(|_| RuleError::bad_request("错误的卫戍协议敌波清单"))?;
    let mut actions = BTreeSet::new();
    let mut counts = BTreeMap::<u8, u32>::new();
    if plan.len() > 1024
        || plan.iter().any(|spawn| {
            let total = counts.entry(spawn.round).or_default();
            *total += u32::from(spawn.count);
            spawn.effect_instance_id != 0
                || spawn.replaced_enemy_key.is_some()
                || spawn.is_treasure()
                || !valid_native_enemy_type(&run.version_id, spawn.enemy_type)
                || spawn.enemy_key.len() > 128
                || spawn.enemy_key.is_empty()
                || spawn.count == 0
                || *total > 1024
                || !run.rounds.contains_key(&spawn.round)
                || !actions.insert((
                    spawn.round,
                    spawn.action_index,
                    spawn.enemy_type,
                    spawn.enemy_key.as_str(),
                ))
        })
    {
        return Err(RuleError::bad_request("卫戍协议敌波清单超出范围"));
    }
    run.enemy_plan = plan;
    Ok(())
}

pub(super) fn remaining_life(hp: i64, life_loss: i64) -> i64 {
    hp.saturating_sub(life_loss).max(0)
}

// 战报只按客户端负载去重，不把重连时变化的时钟、观战视角或聊天游标算进去。
pub(super) fn battle_report_key(args: &Value) -> RuleResult<String> {
    let round = args["round"]
        .as_u64()
        .filter(|&n| n > 0)
        .or_bad_request("卫戍协议战报回合不匹配")?;
    Ok(dtnext_data::resources::sha256(&serde_json::to_vec(&(
        round,
        &args["fromRejoin"],
        &args["escaped"],
        &args["escapedTokens"],
        &args["killed"],
        &args["characters"],
    ))?))
}

// 终局后发送步号已复位。只读核对该席位已收的原动作，不再推进规则或重新结算。
pub(super) fn finished_boss_round(boss: &BossSimulation, run: &Run) -> u8 {
    // 普通领袖获胜后可能已进入隐秘休整，round 已前进，胜利回执仍属于 pass_round。
    if boss.hp == 0 {
        run.pass_round
    } else {
        run.round
    }
}

pub(super) fn finished_boss_replay(boss: &BossSimulation, seat: u8, round: u8, args: &Value) -> bool {
    if args["frameRound"].as_u64() != Some(u64::from(round))
        || args["playerIndex"].as_u64() != Some(u64::from(seat))
    {
        return false;
    }
    let seq = some_or!(
        args["sequence"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok()),
        return false
    );
    let actions = some_or!(boss.receipt(seat, seq), return false);
    Vec::<StepAction>::deserialize(&args["actions"]).is_ok_and(|incoming| incoming == actions)
}

pub(super) fn end_round(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    args: &Value,
    time: RunTime,
) -> RuleResult<bool> {
    let now = time.phase;
    let report = BattleReport::read(run, data, args, None)?;
    let life_loss = report.life_loss;
    // The Regulation cap applies to both sequence I versions; keep the full
    // reported escapes for bounty and native report processing.
    let charged = if run.is_regulation() {
        let cap = season["constData"]["costPlayerHpLimit"]
            .as_i64()
            .filter(|&value| value > 0)
            .or_internal("missing or invalid AutoChess costPlayerHpLimit")?;
        life_loss.min(cap)
    } else {
        life_loss
    };
    run.charge_round(charged);
    let perfect = report.apply(run, season, args)?;
    run.effects.finish_battle(season, &mut run.economy)?;
    if run.hp == 0 {
        if !data.is_legacy() {
            // 失败回合不会增加 pass_round，需单独记住最后一份已受理战报。
            run.terminal_self_report = Some(battle_report_key(args)?);
        }
        finish(run, time, 2);
        return Ok(false);
    }
    run.next_round()?;
    begin_round(run, data, season, now)?;
    Ok(perfect)
}

pub(super) fn record_boss_outcome(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    time: RunTime,
) -> RuleResult {
    let now = time.phase;
    let boss = some_or!(run.boss.as_ref(), return Ok(()));
    run.hp = i64::from(boss.team_hp);
    if !boss.finished() {
        return Ok(());
    }
    let victory = boss.hp == 0;
    let boss = run.boss.take().expect("checked boss phase");
    credit_boss_treasures(run, &boss, 0)?;
    run.boss = Some(boss);
    run.effects.finish_battle(season, &mut run.economy)?;
    if victory {
        let id = &run.rounds[&run.round].boss_id;
        let hidden = season["bossInfoDict"][id]["isHidingBoss"] == true;
        run.record_boss_win(hidden);
        let layers = i64::from(super::super::effects::active_bond_layers(&run.economy));
        if !hidden && can_enter_hidden(run, season, false, layers, run.hp) {
            run.round += 1;
            begin_round(run, data, season, now)?;
            return Ok(());
        }
    }
    finish_after_boss(run, time, 2);
    Ok(())
}

pub(super) fn finish_after_boss(run: &mut Run, time: RunTime, fallback: i64) {
    finish(
        run,
        time,
        if run.boss_record.is_empty() {
            fallback
        } else {
            3
        },
    );
}

pub(super) fn can_enter_hidden(run: &Run, season: &Value, coop: bool, layers: i64, hp: i64) -> bool {
    run.round
        .checked_add(1)
        .and_then(|round| run.rounds.get(&round))
        .is_some_and(|next| season["bossInfoDict"][&next.boss_id]["isHidingBoss"] == true)
        && run.hidden_boss_gate.eligible(coop, layers, hp)
}
