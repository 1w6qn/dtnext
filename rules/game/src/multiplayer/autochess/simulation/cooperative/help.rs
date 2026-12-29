use super::*;

impl HelpRound {
    pub(super) fn done(&self, index: usize) -> bool {
        self.reports.contains_key(&index) || self.scene_lost.contains(&index)
    }

    fn reported_enemy(&self, value: &Value) -> Option<&HelpEnemy> {
        self.enemies.iter().find(|enemy| {
            value["instanceId"].as_i64() == Some(i64::from(enemy.instance_id))
                && value["ownerIndex"].as_u64() == Some(enemy.owner_index as u64)
                && value["enemyId"].as_str() == Some(enemy.enemy_id.as_str())
                && value["token"].as_bool() == Some(enemy.token)
        })
    }

    pub(super) fn read_escaped(&self, raw: &Value) -> RuleResult<Vec<i32>> {
        let mut ids = BTreeSet::new();
        for value in raw.as_array().or_bad_request("缺少卫戍协议联防战报")? {
            self.reported_enemy(value)
                .filter(|enemy| ids.insert(enemy.instance_id))
                .or_bad_request("无效的卫戍协议联防漏怪实例")?;
        }
        Ok(ids.into_iter().collect())
    }

    pub(super) fn record_kills(
        &mut self,
        reporter: usize,
        raw: &Value,
        escaped: &[i32],
        seats: &[Seat],
        track_titles: bool,
    ) {
        let mut known_attackers = BTreeMap::new();
        let mut deployed_attackers = BTreeMap::new();
        let mut offset = 0i32;
        for &index in &self.defenders {
            let economy = &seats[index].run.economy;
            let ids = economy
                .characters
                .keys()
                .chain(economy.equipment.keys())
                .chain(economy.positions.keys());
            for id in ids.clone() {
                known_attackers.insert(id.saturating_add(offset), index);
            }
            for (&id, position) in &economy.positions {
                if economy.board_cells.battlefield.contains(&position.position) {
                    deployed_attackers.insert(id.saturating_add(offset), index);
                }
            }
            // 与 SeatBoard::rebase_instances 一致，第二块联防棋盘的实例号接在第一块之后。
            offset = offset.saturating_add(ids.copied().max().unwrap_or(0));
        }
        let mut title_owners = BTreeMap::new();
        let mut bounty_owners = BTreeMap::new();
        for record in raw.array_items() {
            let killer = some_or!(
                record["killerIndex"]
                    .as_u64()
                    .and_then(|id| usize::try_from(id).ok()),
                continue
            );
            let enemy = some_or!(self.reported_enemy(&record["enemy"]), continue);
            let attacker = some_or!(
                record["attackerInstanceId"]
                    .as_i64()
                    .and_then(|id| i32::try_from(id).ok()),
                continue
            );
            if !self.defenders.contains(&killer)
                || record["enemy"]["special"]
                    .as_bool()
                    .is_some_and(|special| special != enemy.special)
                || escaped.binary_search(&enemy.instance_id).is_ok()
            {
                continue;
            }
            let source = record["damageSource"].as_u64();
            let record_owner = |owners: &mut BTreeMap<i32, Option<usize>>| {
                let owner = owners.entry(enemy.instance_id).or_insert(Some(killer));
                if *owner != Some(killer) {
                    *owner = None;
                }
            };
            if track_titles
                && matches!((source, attacker), (Some(1 | 2), 1..) | (Some(3), -1..))
                && known_attackers
                    .get(&attacker)
                    .is_none_or(|&owner| owner == killer)
            {
                record_owner(&mut title_owners);
            }
            // 称号允许无法映射到棋子的伤害来源，发放赏金则必须确认部署实例。
            if !enemy.token
                && attacker > 0
                && matches!(source, Some(0..=3))
                && deployed_attackers.get(&attacker) == Some(&killer)
            {
                record_owner(&mut bounty_owners);
            }
        }
        if track_titles {
            bounty_owners
                .retain(|id, killer| title_owners.get(id).is_none_or(|owner| owner == killer));
            let mut totals = BTreeMap::new();
            for killer in title_owners.into_values().flatten() {
                *totals.entry(killer).or_default() += 1;
            }
            self.kill_totals.insert(reporter, totals);
        }
        let kills: BTreeMap<_, _> = help_bounties(seats)
            .filter_map(|(id, _)| {
                bounty_owners
                    .get(&id)
                    .copied()
                    .flatten()
                    .map(|killer| (id, killer))
            })
            .collect();
        if !kills.is_empty() {
            self.bounty_kills.insert(reporter, kills);
        }
    }
}

pub(super) fn help_bounties(seats: &[Seat]) -> impl Iterator<Item = (i32, i32)> + '_ {
    seats
        .iter()
        .enumerate()
        .filter(|(_, seat)| !seat.run.bounties.is_empty())
        .flat_map(|(origin, seat)| {
            spawn_ids(&seat.run, origin).filter_map(move |(id, _, spawn)| {
                let effect = spawn.bounty(&seat.run.bounties)?;
                (!effect.reward_on_victory).then_some((id, i32::from(effect.coin)))
            })
        })
}

pub(super) fn missed_bounty_value(
    season: &Value,
    run: &Run,
    index: usize,
    escaped: &BTreeSet<i32>,
    selected: &BTreeSet<i32>,
) -> u64 {
    let values: BTreeMap<_, _> = run
        .bounties
        .iter()
        .filter(|row| selected.contains(&row.effect_instance_id) && row.active(run.round))
        .filter_map(|row| {
            Some((
                row.effect_instance_id,
                season["effectInfoDataDict"][&row.effect.effect_id]["enemyPrice"].as_u64()?,
            ))
        })
        .collect();
    spawn_ids(run, index)
        .filter(|(id, _, _)| escaped.contains(id))
        .filter_map(|(_, _, spawn)| values.get(&spawn.effect_instance_id))
        .sum()
}

pub(super) fn spawn_ids(run: &Run, index: usize) -> impl Iterator<Item = (i32, i32, &EnemyPlan)> {
    let base = enemy_instance_offset(index);
    round_enemy_ranges(&run.enemy_plan, run.round)
        .flat_map(move |(range, row)| range.map(move |id| (base + id, id, row)))
}

pub(super) fn enemy_instance_offset(index: usize) -> i32 {
    2048 * index as i32
}
