use super::*;

impl Room {
    pub(super) fn queue_beacon_gift(
        &mut self,
        sender: usize,
        source_item: i32,
        data: &AutoChessData,
        season: &Value,
        args: &Value,
    ) -> RuleResult {
        let peers: Vec<_> = teammates(&self.seats, sender)
            .map(|(index, _)| index)
            .collect();
        RuleError::reject_if(peers.is_empty(), "信标没有仍在作战的队友")?;
        let from = &self.seats[sender].run;
        let carrier = args["charChessInstId"]
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(|id| from.economy.characters.get(&id))
            .or_bad_request("卫戍协议干员实例不存在")?;
        let chess_id = carrier.chess_id.as_str();
        let normal = normal_id(season, chess_id);
        let a = &from.squad[normal];
        const NATIVE_FIELDS: &[&str] = &[
            "chessId",
            "charId",
            "tmplId",
            "skillIndex",
            "currentEquip",
            "cultivateEffect",
            "potentialRank",
            "bonds",
            "skin",
            "type",
        ];
        if !season["diyChessDict"][normal].is_null()
            || (chess_id != normal
                && season["charChessDataDict"][normal]["upgradeChessId"] != chess_id)
            || a["chessId"] != normal
            || text(a, "charId").is_empty()
            || a["banned"] == true
            || peers.iter().any(|&index| {
                let b = &self.seats[index].run.squad[normal];
                b["banned"] == true || NATIVE_FIELDS.iter().any(|&field| a[field] != b[field])
            })
        {
            return Err(RuleError::bad_request(
                "信标需要存活队友棋库内已登记同配置的非自编干员",
            ));
        }
        let due_round = from
            .round
            .checked_add(1)
            .filter(|round| {
                from.rounds.contains_key(round)
                    && peers
                        .iter()
                        .all(|&index| self.seats[index].run.rounds.contains_key(round))
            })
            .or_bad_request("信标无法在最后一回合赠送")?;
        let (recipient, selection) = if let [only] = peers.as_slice() {
            (Some(*only), None)
        } else {
            // 目录要求匹配盟约人数最多，同数随机。多盟约的合并计数方式未确认。
            let bonds = from.economy.character_bond_ids(season, carrier);
            RuleError::reject_if(bonds.len() != 1, "多个存活队友时，信标需使用单一盟约的干员")?;
            let bond = bonds.into_iter().next().expect("one bond").to_owned();
            (None, Some(BeaconSelection { bond, seats: peers }))
        };
        let code = data.shared["broadcastList"]
            .array_items()
            .find(|row| row["id"] == "comment_char_gift" && row["type"] == 5)
            .and_then(|row| row["idCode"].as_i64())
            .and_then(|code| i16::try_from(code).ok())
            .or_bad_request("当前资源缺少信标赠送的客户端消息")?;
        RuleError::reject_if(
            self.pending_beacon_gifts.len() >= 32,
            "待发放的信标赠送已满",
        )?;
        let gift = BeaconGift {
            sender,
            recipient,
            selection,
            source_item,
            due_round,
            code,
            chess_id: chess_id.to_owned(),
        };
        let (context, effects, economy) = self.seats[sender].run.effect_parts(data, season);
        effects.use_team_beacon(&context, economy, args)?;
        self.pending_beacon_gifts.push(gift);
        Ok(())
    }

    pub(super) fn deliver_beacon_gifts(&mut self, data: &AutoChessData, season: &Value) -> RuleResult {
        self.delivered_beacon_gifts.clear();
        let mut gifts = std::mem::take(&mut self.pending_beacon_gifts);
        let current_round = self.active_round();
        // 所有席位进入休整后再统一选定目标，避免前一笔赠送改变棋盘。
        for gift in &mut gifts {
            if current_round.is_some_and(|round| round >= gift.due_round) {
                if let Some(selection) = gift.selection.take() {
                    gift.recipient = self.pick_beacon_receiver(gift, &selection);
                }
            }
        }
        gifts.retain(|gift| {
            gift.selection.is_some()
                || gift
                    .recipient
                    .is_some_and(|index| self.seats.get(index).is_some_and(Seat::alive))
        });
        self.pending_beacon_gifts = gifts;
        self.retry_beacon_gifts(data, season, None)
    }

    pub(super) fn retry_beacon_gifts(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        recipient: Option<usize>,
    ) -> RuleResult {
        let mut cursor = 0;
        while cursor < self.pending_beacon_gifts.len() {
            let gift = &self.pending_beacon_gifts[cursor];
            let Some(index) = gift.recipient.filter(|&index| {
                recipient.is_none_or(|target| target == index)
                    && self
                        .seats
                        .get(index)
                        .is_some_and(|seat| seat.alive() && seat.run.round >= gift.due_round)
            }) else {
                cursor += 1;
                continue;
            };
            Self::refresh_character_stock(&mut self.seats, index, season);
            Self::refresh_equipment_stock(&mut self.seats, index);
            let (context, effects, economy) = self.seats[index].run.effect_parts(data, season);
            if effects.receive_team_beacon(&context, economy, &gift.chess_id)? {
                self.delivered_beacon_gifts
                    .push(self.pending_beacon_gifts.remove(cursor));
                // 后到的赠送可能触发晋升并腾出空位。每次回查前队列都已缩短。
                cursor = 0;
            } else {
                cursor += 1;
            }
        }
        Ok(())
    }

    fn pick_beacon_receiver(
        &self,
        gift: &BeaconGift,
        selection: &BeaconSelection,
    ) -> Option<usize> {
        let mut best = None;
        let mut tied = Vec::new();
        for &index in &selection.seats {
            let Some(seat) = self.seats.get(index).filter(|seat| seat.alive()) else {
                continue;
            };
            let count = seat
                .run
                .economy
                .bonds
                .get(&selection.bond)
                .map_or(0, |bond| bond.char_cnt);
            if best.is_none_or(|value| count > value) {
                best = Some(count);
                tied.clear();
            }
            if best == Some(count) {
                tied.push(index);
            }
        }
        if tied.is_empty() {
            return None;
        }
        // 赠送使用独立于商店的随机序列，保证首次交付前重载仍选中同一接收者。
        let seed = self.seed
            ^ (u64::from(gift.source_item as u32) << 16)
            ^ (u64::from(gift.due_round) << 8)
            ^ gift.sender as u64
            ^ 0x6368_6769_6674;
        Some(tied[StdRng::seed_from_u64(seed).gen_range(0..tied.len())])
    }
}
