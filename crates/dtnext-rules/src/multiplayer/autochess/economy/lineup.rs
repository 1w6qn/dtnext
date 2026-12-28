use super::*;

impl Economy {
    pub(in super::super) fn swap_local_owned_lineup(
        &mut self,
        context: &EffectContext<'_>,
        board: i32,
        reserve: i32,
    ) -> RuleResult {
        if !self.has_local_lineup_board() || self.token_positions.iter().any(|p| p.inst_id == board)
        {
            return Err(RuleError::bad_request(
                "lineup swap requires an ordinary field unit without active tokens",
            ));
        }
        let board_pos = self.positions.get(&board).copied().filter(|p| {
            p.chess_type == CHAR
                && self.board_cells.battlefield.contains(&p.position)
                && p.direction < 4
                && self.characters.contains_key(&board)
        });
        let reserve_pos = self.positions.get(&reserve).copied().filter(|p| {
            p.chess_type == CHAR
                && self.board_cells.character_bench.contains(&p.position)
                && self.characters.contains_key(&reserve)
        });
        let (Some(a), Some(b)) = (board_pos, reserve_pos) else {
            return Err(RuleError::bad_request("invalid owned lineup swap"));
        };
        let mut positions = self.token_positions.clone();
        positions.push(Position {
            inst_id: reserve,
            ..a
        });
        positions.push(Position {
            inst_id: board,
            ..b
        });
        let mut candidate = self.clone();
        candidate.apply_to_candidate(
            context,
            "changePosition",
            &json!({"positions": positions}),
        )?;
        if !self.positions.keys().eq(candidate.positions.keys()) {
            return Err(RuleError::bad_request(
                "lineup swap requires a complete native layout",
            ));
        }
        *self = candidate;
        Ok(())
    }

    pub(super) fn has_local_lineup_board(&self) -> bool {
        let normal = BoardCells::single_normal();
        self.board_cells.battlefield == normal.battlefield
            && self.board_cells.character_bench == normal.character_bench
    }

    pub(in super::super) fn local_lineup(
        &self,
        season: &Value,
        package: &dtnext_data::Package,
    ) -> Vec<Value> {
        if !self.has_local_lineup_board() {
            return Vec::new();
        }
        self.characters
            .values()
            .filter_map(|unit| {
                let position = self
                    .positions
                    .get(&unit.inst_id)
                    .filter(|p| p.chess_type == CHAR)?;
                let deployed = self.board_cells.battlefield.contains(&position.position);
                if deployed
                    && (position.direction >= 4
                        || self
                            .token_positions
                            .iter()
                            .any(|p| p.inst_id == unit.inst_id))
                {
                    return None;
                }
                (deployed
                    || self
                        .board_cells
                        .character_bench
                        .contains(&position.position))
                .then(|| {
                    let row = &season["charChessDataDict"][&unit.chess_id];
                    let name = row["charId"]
                        .as_str()
                        .and_then(|id| package.character(id))
                        .and_then(|record| record.str("Name"))
                        .or_else(|| row["name"].as_str())
                        .unwrap_or(&unit.chess_id);
                    json!({"id":unit.inst_id,"label":name,"deployed":deployed})
                })
            })
            .collect()
    }

    pub(super) fn change_positions(
        &mut self,
        shop: &Shop<'_>,
        args: &Value,
        native_local_layout: bool,
    ) -> RuleResult {
        let mut positions = Vec::<Position>::deserialize(&args["positions"])
            .map_err(|_| RuleError::bad_request("无效的卫戍协议棋子站位"))?;
        let legacy_season = shop.data.is_legacy();

        if !legacy_season && self.board_cells.battlefield == solo_boss_cells(SOLO_BOSS_FIRST_ROW) {
            self.translate_boss_positions(&mut positions);
        }
        let protect_shared_cells = !native_local_layout;
        let legacy_limits = if legacy_season {
            Some(self.legacy_limits(shop.season, positions.len())?)
        } else {
            None
        };

        let mut updated = BTreeSet::new();
        let mut tokens = Vec::new();
        for position in positions {
            let id = position.inst_id;
            let cell = &position.position;
            let owned = match position.chess_type {
                CHAR | TOKEN => self.characters.contains_key(&id),
                EQUIP => self.equipment.contains_key(&id),
                _ => false,
            };
            RuleError::reject_if(!owned, "卫戍协议站位引用了无效实例")?;
            if position.chess_type == TOKEN && !legacy_season && *cell <= 0 {
                // 客户端会重新生成整备区召唤物。
                continue;
            }
            if protect_shared_cells {
                let allowed = self.allows_position(&position, legacy_season);
                RuleError::reject_if(
                    !allowed || (position.chess_type != TOKEN && !updated.insert(id)),
                    "卫戍协议棋子或站位不可用",
                )?;
            }
            if position.chess_type == TOKEN {
                tokens.push(position);
            } else {
                self.positions.insert(id, position);
            }
        }

        // 所有干员移动完毕后，根据宿主最终位置丢弃同一包中已撤退的召唤物。
        tokens.retain(|token| {
            self.positions.get(&token.inst_id).is_some_and(|host| {
                host.chess_type == CHAR
                    && if native_local_layout {
                        host.position > 0
                    } else {
                        self.board_cells.battlefield.contains(&host.position)
                    }
            })
        });
        if protect_shared_cells {
            self.check_occupancy(&tokens)?;
        }
        let deployed = self.deployed_character_count();
        if let Some((max_deployed, max_bench)) = legacy_limits {
            if self.reserve_count(shop.season) > max_bench
                || deployed > max_deployed
                || i32::try_from(deployed).ok() != Some(argument(args, "deployCount")?)
            {
                return Err(RuleError::bad_request("卫戍协议部署数量不符或超限"));
            }
        } else {
            // 规程召唤物的占位由客户端计入 deployCount，本地阵容编辑只提供站位。
            let occupied = args["deployCount"]
                .as_u64()
                .map_or(deployed + tokens.len(), |count| deployed.max(count as usize));
            RuleError::reject_if(
                occupied > self.max_deployment(shop.season),
                "卫戍协议部署数量超限",
            )?;
        }
        tokens.sort_unstable_by_key(|token| token.position);
        self.token_positions = tokens;
        Ok(())
    }

    fn translate_boss_positions(&self, positions: &mut [Position]) {
        // ReqMoveChess 在首领战中仍使用普通棋盘坐标。
        for position in positions
            .iter_mut()
            .filter(|position| matches!(position.chess_type, CHAR | TOKEN) && position.position > 0)
        {
            if let Some(cell) = position
                .position
                .checked_add(SOLO_BOSS_MOVE_OFFSET)
                .filter(|cell| self.board_cells.battlefield.contains(cell))
            {
                position.position = cell;
            }
        }
    }

    fn legacy_limits(&self, season: &Value, count: usize) -> RuleResult<(usize, usize)> {
        let deployed = limit(season, "maxBattleChessCnt")?.max(usize::from(self.deployment_limit));
        let bench = limit(season, "maxDeckChessCnt")?;
        let equipment = if season.get("baseRewardDataList").is_some() {
            0
        } else {
            limit(season, "maxDeckEquipmentChessCnt")?
        };
        RuleError::reject_if(
            count > deployed + bench + equipment,
            "卫戍协议棋子站位个数超限",
        )?;

        Ok((deployed, bench))
    }

    fn allows_position(&self, position: &Position, legacy_season: bool) -> bool {
        let cell = &position.position;
        match position.chess_type {
            CHAR => {
                self.board_cells.character_bench.contains(cell)
                    || (self.board_cells.battlefield.contains(cell)
                        && (!legacy_season || position.direction < 4))
            }
            TOKEN => !legacy_season && self.board_cells.battlefield.contains(cell),
            EQUIP => {
                self.equipment_on_bench(position.inst_id)
                    && self.board_cells.equipment_bench.contains(cell)
            }
            _ => false,
        }
    }

    fn check_occupancy(&self, tokens: &[Position]) -> RuleResult {
        let mut cells = BTreeSet::new();
        if self.positions.values().chain(tokens).any(|position| {
            let layer = if position.chess_type == TOKEN {
                CHAR
            } else {
                position.chess_type
            };
            !cells.insert((layer, position.position))
        }) {
            return Err(RuleError::bad_request("卫戍协议站位冲突"));
        }

        Ok(())
    }
}
