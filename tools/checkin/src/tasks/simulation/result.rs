use super::{combat::Counters, Action, Battle};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn rounded(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn output(damage: f64) -> f64 {
    if damage > 0.0 {
        -rounded(damage)
    } else {
        0.0
    }
}

impl Battle<'_> {
    fn operations(&self) -> Vec<Value> {
        self.executed
            .iter()
            .map(|(time, order)| {
                let member = &self.roster[order.member];
                let kind = match order.kind {
                    Action::Deploy => "deploy",
                    Action::Skill => "skill",
                    Action::Retreat => "retreat",
                    Action::Reset => "reset",
                    Action::Usage => "skillusage",
                };
                json!({
                    "kind":kind, "time":time, "charId":member.id, "charInstId":member.inst,
                    "row":order.cell.0, "col":order.cell.1, "direction":order.direction, "cost":order.cost,
                    "skillUsage":order.usage, "skillTimes":order.times,
                })
            })
            .collect()
    }

    pub(super) fn report(&self, begin_ts: i64, notes: Vec<String>) -> Value {
        let mut char_stats = Vec::new();
        let mut enemy_stats = Vec::new();
        let mut skill_stats = Vec::new();
        let mut char_list = json!({});
        let mut enemy_list = json!({});
        let mut extra = json!({});
        let mut chars = Vec::new();
        let mut enemies = Vec::new();
        let mut totals = BTreeMap::<&str, Counters>::new();
        let mut casts = BTreeMap::<(&str, &str), i64>::new();
        let mut damage = 0.0;
        let mut healing = 0.0;
        let mut summons = Vec::new();
        let mut attributed = self.stats.clone();
        for (member, stat) in self.roster.iter().zip(&self.stats) {
            let Some(token) = member.token else { continue };
            if stat.spawns == 0 {
                continue;
            }
            summons.push(json!({
                "tokenId":member.id, "instance":member.inst, "owner":token.owner.map(|i| self.roster[i].inst),
                "automatic":token.automatic, "spawns":stat.spawns, "deaths":stat.deaths, "withdraws":stat.withdrawals,
                "kills":stat.kills,"damage":rounded(stat.damage),"heal":rounded(stat.heal),
            }));
            if let Some(owner) = token.owner {
                attributed[owner].kills += stat.kills;
                attributed[owner].damage += stat.damage;
                attributed[owner].heal += stat.heal;
            } else {
                damage += rounded(stat.damage);
                healing += rounded(stat.heal);
            }
        }
        let mut members: Vec<_> = self
            .roster
            .iter()
            .zip(&attributed)
            .filter(|(member, _)| member.token.is_none())
            .collect();
        members.sort_by(|(a, _), (b, _)| a.id.cmp(&b.id).then(a.inst.cmp(&b.inst)));
        for (member, stat) in members {
            let id = member.id.as_str();
            let counters = totals.entry(id).or_default();
            counters.spawns += stat.spawns;
            counters.deaths += stat.deaths;
            counters.withdrawals += stat.withdrawals;
            counters.kills += stat.kills;
            counters.damage += stat.damage;
            damage += rounded(stat.damage);
            healing += rounded(stat.heal);
            if stat.casts > 0 && !member.skill.id.is_empty() {
                *casts.entry((id, &member.skill.id)).or_default() += stat.casts;
            }
            chars.push(json!({
                "charInstId":member.inst,"charId":id,"spawns":stat.spawns,"deaths":stat.deaths,
                "withdraws":stat.withdrawals,"kills":stat.kills,"damage":rounded(stat.damage),
                "heal":rounded(stat.heal),"skillTriggers":stat.casts,"firstDeployTime":rounded(stat.first),
            }));
            if stat.spawns == 0 {
                continue;
            }
            let attr = member.stats;
            let deployed = begin_ts + stat.first.max(0.0).round() as i64;
            char_list[member.inst.to_string()] = json!([
                output(stat.damage),
                0,
                [
                    deployed,
                    attr.hp,
                    attr.atk,
                    attr.def,
                    attr.res,
                    member.cost,
                    member.block,
                    attr.speed,
                    attr.interval,
                    member.level,
                    [],
                    [],
                    []
                ],
                [
                    member.phase,
                    member.level,
                    0,
                    0,
                    0,
                    attr.speed,
                    member.equip,
                    0
                ],
                [rounded(stat.heal), 0, 0, 0, 0],
                [0, 0, 0, 0]
            ]);
        }
        for (id, counter) in totals {
            for (kind, value) in [
                ("SPAWN", counter.spawns),
                ("DEAD", counter.deaths),
                ("WITHDRAW", counter.withdrawals),
            ] {
                if value > 0 {
                    char_stats.push(json!({"Key":{"charId":id,"counterType":kind},"Value":value}));
                }
            }
            if counter.kills > 0 {
                extra[format!("KILL_COUNT,{id}")] = json!(counter.kills);
            }
            if counter.damage > 0.0 {
                extra[format!("OUTPUT_DAMAGE_TOTAL,{id}")] = json!(output(counter.damage));
            }
        }
        for ((id, skill), count) in casts {
            skill_stats.push(json!({"Key":{"charId":id,"skillId":skill},"Value":count}));
        }
        let mut types: Vec<_> = self.stage.enemies.iter().zip(&self.enemy_stats).collect();
        types.sort_by_key(|(enemy, _)| enemy.id);
        for (enemy, stat) in types {
            let id = enemy.id;
            let attr = enemy.stats;
            enemies.push(json!({"enemyId":id,"variant":enemy.variant,"encounters":stat.encounters,"kills":stat.kills}));
            for (kind, value) in [("ENCOUNTER", stat.encounters), ("HP_ZERO", stat.kills)] {
                if value > 0 {
                    enemy_stats
                        .push(json!({"Key":{"enemyId":id,"counterType":kind,"isInvalidKilled":0},"Value":value}));
                }
            }
            if stat.kills > 0 {
                extra[format!("SIMPLE,{id},killed")] = json!(stat.kills);
            }
            enemy_list[id] = json!([[
                attr.hp,
                attr.atk,
                attr.def,
                attr.res,
                attr.speed,
                attr.interval,
                enemy.move_speed
            ]]);
        }
        let complete = if self.deployment.replay {
            self.stage.horizon.ceil()
        } else {
            (self.time + 2.0).ceil().min(self.stage.horizon)
        };
        let stats = json!({
            "charStats":char_stats, "enemyStats":enemy_stats, "skillTrigStats":skill_stats,
            "charList":char_list, "enemyList":enemy_list, "extraBattleInfo":extra,
            "totalDamage":rounded(damage), "totalHeal":rounded(healing),
        });
        json!({
            "win":self.win(), "perfectClear":self.perfect(), "killedEnemies":self.kills, "missedEnemies":self.missed,
            "remainingLife":self.life, "simulatedCharCount":chars.len(), "completeTime":complete.max(1.0) as i64,
            "chars":chars, "enemies":enemies, "summons":summons, "totalDamage":rounded(damage), "totalHeal":rounded(healing),
            "statsBeginTs":begin_ts, "stats":stats, "events":self.events, "warnings":notes,
            "strategy":self.deployment.label, "ops":self.operations(), "skippedActions":self.skipped,
            "pendingActions":self.deployment.actions.len() - self.action_cursor,
        })
    }
}
