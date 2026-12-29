use std::collections::BTreeMap;
use std::time::Instant;

use rand::{rngs::OsRng, RngCore};
use serde_json::Value;

use super::{Game, Player, Waiting};
use crate::gateway::arkhub::duel_round::{
    DuelConfig, DuelStage, Lineup, RoundResult, BATTLE, LOADING, PREPARE, SETTLE,
};
use crate::gateway::arkhub::Context;

impl Game {
    pub(super) fn new(
        context: &Context,
        config: DuelConfig,
        mut info: Value,
        entries: Vec<Waiting>,
    ) -> Self {
        let battle_id = (OsRng.next_u64() & ((1 << 40) - 1)) | (1 << 51);
        let players = entries
            .iter()
            .map(|entry| {
                (
                    entry.uid.clone(),
                    Player {
                        lineup: Lineup::from_player(&entry.player, config.character_limit),
                        started: false,
                        loaded: false,
                        prepared: false,
                        report: None,
                        finished: false,
                    },
                )
            })
            .collect();
        info["players"] = Value::Array(entries.into_iter().map(|entry| entry.player).collect());
        let seed = u64::from(OsRng.next_u32() & i32::MAX as u32);
        Self {
            info,
            id: format!("arkhub:{battle_id}"),
            battle_id,
            stage: DuelStage::loading(context, seed, config.loading_ms),
            config,
            players,
            rounds: Vec::new(),
            winner: None,
            terminated: false,
        }
    }

    pub(super) fn advance(&mut self, context: &Context) {
        let expired = Instant::now() >= self.stage.deadline;
        match self.stage.kind {
            LOADING if self.players.values().all(|player| player.loaded) => {
                self.stage.change(context, PREPARE, self.config.prepare_ms);
            }
            PREPARE if expired || self.players.values().all(|player| player.prepared) => {
                self.stage.change(context, BATTLE, self.config.battle_ms);
            }
            BATTLE if self.players.values().all(|player| player.report.is_some()) => {
                self.resolve_reports(context, expired);
            }
            LOADING | BATTLE if expired => self.terminate(context),
            _ => {}
        }
    }

    fn resolve_reports(&mut self, context: &Context, expired: bool) {
        let mut claims = self
            .players
            .values()
            .filter_map(|player| player.report.as_ref().and_then(Option::as_ref));
        let winner = claims.next().cloned();
        if claims.any(|claim| Some(claim) != winner.as_ref()) {
            if expired {
                self.terminate(context);
            }
            return;
        }
        self.finish_round(context, winner);
    }

    pub(super) fn terminate(&mut self, context: &Context) {
        self.terminated = true;
        self.stage.change(context, SETTLE, 300_000);
    }

    pub(super) fn lineups(&self) -> impl Iterator<Item = (&str, &Lineup)> {
        self.players.iter().map(|(uid, player)| (uid.as_str(), &player.lineup))
    }

    fn finish_round(&mut self, context: &Context, winner: Option<String>) {
        let result = RoundResult::new(winner, self.lineups());
        self.rounds.push(result);
        let max_rounds = self.config.max_rounds;
        let lead = self.leader();
        if self.stage.round >= max_rounds || lead.is_some_and(|(_, wins)| wins > max_rounds / 2) {
            self.winner = lead.map(|(uid, _)| uid.to_owned());
            self.stage.change(context, SETTLE, 300_000);
        } else {
            self.stage.round += 1;
            for player in self.players.values_mut() {
                player.prepared = false;
                player.lineup.next_round();
                player.report = None;
            }
            self.stage.change(context, PREPARE, self.config.prepare_ms);
        }
    }

    fn leader(&self) -> Option<(&str, u64)> {
        let mut wins = BTreeMap::<&str, u64>::new();
        for winner in self
            .rounds
            .iter()
            .filter_map(|round| round.winner.as_deref())
        {
            *wins.entry(winner).or_default() += 1;
        }
        let mut ranks = wins.into_iter().collect::<Vec<_>>();
        ranks.sort_unstable_by_key(|&(_, wins)| std::cmp::Reverse(wins));
        ranks
            .first()
            .copied()
            .filter(|&(_, wins)| ranks.get(1).is_none_or(|&(_, second)| wins > second))
    }
}
