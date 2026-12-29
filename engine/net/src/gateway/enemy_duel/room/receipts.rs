use super::*;

impl Room {
    pub(super) fn save_receipt(&mut self, uid: &str, early_quit: bool) {
        let Some(game) = &self.game else { return };
        let Some(seat) = game.seats.get(uid).filter(|seat| !seat.npc && seat.entered) else {
            return;
        };
        let rank_list = game.rank_list(&self.mode, &self.members, uid);
        // 无多数的轮次仍保留在回放中，贡献积分只按已结算轮次的原表下标计算。
        let round_indices: Vec<_> = game
            .sides
            .iter()
            .enumerate()
            .filter_map(|(index, &side)| (side != 0).then_some(index))
            .take(usize::from(seat.standing.rounds))
            .collect();
        let data = json!({
            "activityId":self.mode.activity_id,"sceneId":game.id,"modeId":self.mode.mode_id,
            "rankList":rank_list,"choiceCnt":seat.standing.choices,"choices":seat.choices,
            "bestStreak":seat.standing.best_streak,"correct":seat.standing.correct,
            "round":seat.standing.rounds,"roundIndices":round_indices,"earlyQuit":early_quit,
            "forcedAllInWin":seat.forced_all_in_win,"allInEliminated":seat.all_in_eliminated
        });
        let now = Instant::now();
        self.receipts
            .entry((game.id.clone(), uid.to_owned()))
            .or_insert(Receipt {
                data,
                retry: Some(now),
                expires: now + Duration::from_secs(600),
            });
    }

    pub fn outcome(&self, scene: &str, uid: &str) -> Option<Value> {
        self.receipts
            .get(&(scene.to_owned(), uid.to_owned()))
            .map(|receipt| receipt.data.clone())
    }

    pub fn pending_outcomes(&mut self) -> impl Iterator<Item = Outcome> + '_ {
        let now = Instant::now();
        let room_id = &self.id;
        self.receipts
            .iter_mut()
            .filter_map(move |((scene, uid), receipt)| {
                if !receipt.retry.is_some_and(|retry| retry <= now) {
                    return None;
                }
                receipt.retry = None;
                Some(Outcome {
                    room_id: room_id.clone(),
                    scene_id: scene.clone(),
                    uid: uid.clone(),
                    data: receipt.data.clone(),
                })
            })
    }

    pub fn complete_outcome(&mut self, scene: &str, uid: &str, saved: bool) {
        let key = (scene.to_owned(), uid.to_owned());
        if saved {
            self.receipts.remove(&key);
        } else if let Some(receipt) = self.receipts.get_mut(&key) {
            receipt.retry = Some(Instant::now() + Duration::from_secs(5));
        }
    }
}
