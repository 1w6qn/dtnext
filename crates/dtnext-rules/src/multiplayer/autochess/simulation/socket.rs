mod battle;
mod pause;
mod preparation;
mod team;

use super::*;

struct Action<'a> {
    name: &'a str,
    args: &'a Value,
    time: RunTime,
}

enum Outcome {
    Reply(Value),
    Unchanged,
    Changed(Option<SceneNotice>),
}

impl Outcome {
    fn from_change(changed: bool) -> Self {
        if changed {
            Self::Changed(None)
        } else {
            Self::Unchanged
        }
    }
}

fn invalid_action() -> RuleError {
    RuleError::bad_request("当前卫戍协议相位不接受该操作")
}

pub fn socket_command(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    let time = RunTime::socket(args, now);
    let (mut run, team) = run_for_ticket(state, args)?;
    run.refresh_equipment_stock(EquipmentStock::default());
    RuleError::reject_if(!team && run.phase.is_lobby(), "卫戍协议场景尚未开启")?;
    let season = run.season(data)?;
    run.refresh_solo_diy_bonds(package, data, season);
    let corrected_boss_board = run.correct_boss_board(data);
    if !matches!(action, "connect" | "tick" | "leave" | "quit")
        && run.deadline > 0
        && now >= run.deadline
        && run.tick_phase(package, data, season, time)?
    {
        run.save(state)?;
        let mut view = run.view_with_merges(team, package, data, season);
        view["phaseExpired"] = json!(true);
        return Ok(view);
    }

    let request = Action {
        name: action,
        args,
        time,
    };
    let outcome = match (team, action, run.phase) {
        (true, "connect", Phase::Briefing) if run.deadline == 0 || run.opening_bonds.is_none() => {
            run.connect_briefing(package, data, season, time)?
        }
        (true, "backTeam", _) | (_, "connect" | "tick", _) => {
            Outcome::from_change(run.tick_phase(package, data, season, time)?)
        }
        (true, _, _) => run.team_action(state, package, data, season, request)?,
        (false, "quit", phase) if phase != Phase::Finished => {
            finish(&mut run, time, 1);
            Outcome::Changed(None)
        }
        (false, "quit", Phase::Finished) if !data.is_legacy() && run.game_code == 1 => {
            Outcome::Unchanged
        }
        (false, "pause", _) => run.pause(data, now)?,
        (false, "resume", _) => run.resume(data, season, now)?,
        (false, "addBondLayers" | "selfBattleFinish" | "bossActions" | "bossAdvance", _) => {
            run.battle_action(data, season, request)?
        }
        (false, _, _) => run.preparation_action(package, data, season, request)?,
    };
    let (changed, notice) = match outcome {
        Outcome::Reply(view) => return Ok(view),
        Outcome::Unchanged => (false, None),
        Outcome::Changed(notice) => (true, notice),
    };
    if changed || corrected_boss_board {
        run.save(state)?;
    }
    let mut view = run.view_with_merges(team, package, data, season);
    attach_scene_notice(&mut view, data, notice);
    Ok(view)
}

impl Run {
    fn correct_boss_board(&mut self, data: &AutoChessData) -> bool {
        !data.is_legacy()
            && matches!(
                self.phase,
                Phase::Preparation | Phase::SpecialPreparation | Phase::Paused | Phase::Battle
            )
            && self
                .rounds
                .get(&self.round)
                .is_some_and(|round| !round.boss_id.is_empty())
            && set_round_board(self, true, false)
    }

    fn tick_phase(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        time: RunTime,
    ) -> RuleResult<bool> {
        let previous = self.phase;
        tick(self, package, data, season, time)?;
        Ok(previous != self.phase)
    }

    fn view_with_merges(
        &mut self,
        team: bool,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
    ) -> Value {
        let mut view = solo_view(self, team, package, data, season);
        attach_golden_char_broadcasts(
            &mut view,
            data,
            self.economy
                .take_character_merges()
                .into_iter()
                .map(|merge| (0, merge)),
        );
        view
    }
}
