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
        let gift = self.beacon_gift(sender, source_item, data, season, args)?;
        let (context, effects, economy) = self.seats[sender].run.effect_parts(data, season);
        effects.use_team_beacon(&context, economy, args)?;
        if let Some(gift) = gift {
            self.pending_beacon_gifts.push(gift);
        }
        Ok(())
    }

    fn beacon_gift(
        &self,
        sender: usize,
        source_item: i32,
        data: &AutoChessData,
        season: &Value,
        args: &Value,
    ) -> RuleResult<Option<BeaconGift>> {
        let from = &self.seats[sender].run;
        let Some(due_round) = from.round.checked_add(1).filter(|r| from.rounds.contains_key(r)) else {
            return Ok(None);
        };
        let carrier = args["charChessInstId"]
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(|id| from.economy.characters.get(&id))
            .or_bad_request("卫戍协议干员实例不存在")?;
        let chess_id = carrier.chess_id.as_str();
        let normal = normal_id(season, chess_id);
        let source = &from.squad[normal];
        if (chess_id != normal && season["charChessDataDict"][normal]["upgradeChessId"] != chess_id)
            || source["chessId"] != normal
            || text(source, "charId").is_empty()
            || source["banned"] == true
        {
            return Ok(None);
        }
        let peers: Vec<_> = teammates(&self.seats, sender)
            .filter(|(_, seat)| {
                let target = &seat.run.squad[normal];
                seat.run.rounds.contains_key(&due_round)
                    && target["banned"] != true
                    // 赠送只携带棋子编号，技能、模组和外观取接收者的编队。
                    && ["chessId", "charId", "tmplId"].iter().all(|&field| source[field] == target[field])
            })
            .map(|(index, _)| index)
            .collect();
        let (recipient, selection) = match peers.as_slice() {
            [] => return Ok(None),
            [only] => (Some(*only), None),
            _ => {
                let bonds = from.economy.character_bond_ids(season, carrier);
                let bond = if bonds.len() == 1 {
                    BeaconBonds::Single(bonds.into_iter().next().expect("one bond").to_owned())
                } else {
                    BeaconBonds::Any(bonds.into_iter().map(str::to_owned).collect())
                };
                (None, Some(BeaconSelection { bond, seats: peers }))
            }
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
        Ok(Some(BeaconGift {
            sender,
            recipient,
            selection,
            source_item,
            due_round,
            code,
            chess_id: chess_id.to_owned(),
        }))
    }

    pub(super) fn deliver_beacon_gifts(&mut self, data: &AutoChessData, season: &Value) -> RuleResult {
        self.delivered_beacon_gifts.clear();
        let mut gifts = std::mem::take(&mut self.pending_beacon_gifts);
        let current_round = self.active_round();
        // 所有席位进入休整后再统一选定目标，避免前一笔赠送改变棋盘。
        for gift in &mut gifts {
            if current_round.is_some_and(|round| round >= gift.due_round) {
                if let Some(selection) = gift.selection.take() {
                    gift.recipient = self.pick_beacon_receiver(data, season, gift, &selection);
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
        data: &AutoChessData,
        season: &Value,
        gift: &BeaconGift,
        selection: &BeaconSelection,
    ) -> Option<usize> {
        let mut best = None;
        let mut tied = Vec::new();
        for &index in &selection.seats {
            let Some(seat) = self.seats.get(index).filter(|seat| seat.alive()) else {
                continue;
            };
            let economy = &seat.run.economy;
            let count = match &selection.bond {
                BeaconBonds::Single(id) => economy.bonds.get(id).map_or(0, |bond| bond.char_cnt),
                // 同版文案只说明按人数比较，多个盟约按匹配任一项的不同干员计。
                BeaconBonds::Any(ids) => economy.matching_bond_characters(
                    data, season, &season["modeDataDict"][&seat.run.mode_id], ids,
                ),
            };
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
