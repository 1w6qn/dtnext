use super::*;

impl BoardCells {
    pub fn single_normal() -> Self {
        // 26-11-13 官方 battle_misc_table 中 AUTOCHESS.mapSettings.areaRect 的席位 0。
        Self {
            battlefield: cells(2..=6, 2..=10),
            character_bench: (-9..=0).collect(),
            equipment_bench: (-4..=0).collect(),
        }
    }
}

pub(super) fn solo_boss_cells(first_row: i32) -> BTreeSet<i32> {
    let mut battlefield = cells(first_row..=first_row + 4, 2..=10);
    battlefield.insert(((first_row - 1) << 16) + 3);
    battlefield
}

fn cells(
    rows: std::ops::RangeInclusive<i32>,
    columns: std::ops::RangeInclusive<i32>,
) -> BTreeSet<i32> {
    rows.flat_map(|row| columns.clone().map(move |column| (row << 16) + column))
        .collect()
}

impl Economy {
    pub fn use_solo_boss_board(&mut self, legacy_season: bool) -> bool {
        let normal = BoardCells::single_normal();
        let relative = solo_boss_cells(3);
        let absolute = solo_boss_cells(SOLO_BOSS_FIRST_ROW);
        let (target, shift) = if legacy_season {
            (relative.clone(), 1)
        } else if self.board_cells.battlefield == relative {
            (absolute, 14)
        } else {
            (absolute, 15)
        };
        if self.board_cells.battlefield == target {
            return false;
        }
        if self.board_cells.battlefield == normal.battlefield
            || (!legacy_season && self.board_cells.battlefield == relative)
        {
            for position in self.positions.values_mut().chain(&mut self.token_positions) {
                if self.board_cells.battlefield.contains(&position.position) {
                    position.position += shift << 16;
                }
            }
        }
        self.board_cells = BoardCells {
            battlefield: target,
            ..normal
        };
        true
    }

    pub fn use_solo_normal_board(&mut self, legacy_season: bool) -> bool {
        let normal = BoardCells::single_normal();
        let changed = self.board_cells.battlefield != normal.battlefield;
        let first_boss_row = if legacy_season {
            3
        } else {
            SOLO_BOSS_FIRST_ROW
        };
        let boss = solo_boss_cells(first_boss_row);
        if self.board_cells.battlefield == boss {
            let move_to_normal = |position: &mut Position| {
                if !boss.contains(&position.position) {
                    return true;
                }
                // 首领战专属格在普通棋盘上没有对应位置。
                let target = position.position - ((first_boss_row - 2) << 16);
                if !normal.battlefield.contains(&target) {
                    return false;
                }
                position.position = target;
                true
            };
            self.positions
                .retain(|_, position| move_to_normal(position));
            self.token_positions.retain_mut(move_to_normal);
        }
        self.board_cells = normal;
        self.fill_bench();
        changed
    }

    pub fn deployment_count(&self) -> usize {
        self.deployed_character_count() + self.token_positions.len()
    }

    pub(super) fn deployed_character_count(&self) -> usize {
        self.positions
            .values()
            .filter(|position| self.board_cells.battlefield.contains(&position.position))
            .count()
    }

    pub(in super::super) fn max_deployment(&self, season: &Value) -> usize {
        self.deployment_limit
            .max(
                season["constData"]["maxBattleChessCnt"]
                    .as_u64()
                    .and_then(|value| u8::try_from(value).ok())
                    .unwrap_or_default(),
            )
            .into()
    }

    pub(in super::super) fn increase_deployment(
        &mut self,
        season: &Value,
        count: u8,
    ) -> RuleResult {
        RuleError::reject_if(
            self.max_deployment(season) >= usize::from(count),
            "卫戍协议部署上限已达到",
        )?;
        self.deployment_limit = count;
        Ok(())
    }

    pub(super) fn reserve_count(&self, season: &Value) -> usize {
        let characters = self.characters.len() - self.deployed_character_count();
        if season.get("baseRewardDataList").is_some() {
            characters + self.equipment.len() - self.equipped_count()
        } else {
            characters
        }
    }

    pub(in super::super) fn deployed(&self) -> impl Iterator<Item = &Character> {
        self.characters
            .values()
            .filter(move |unit| self.is_deployed(unit.inst_id))
    }

    pub(in super::super) fn is_deployed(&self, inst_id: i32) -> bool {
        self.positions
            .get(&inst_id)
            .is_some_and(|position| self.board_cells.battlefield.contains(&position.position))
    }

    pub(in super::super) fn in_reserve(&self, inst_id: i32) -> bool {
        self.positions.get(&inst_id).is_some_and(|position| {
            self.board_cells
                .character_bench
                .contains(&position.position)
        })
    }

    pub(super) fn fill_bench(&mut self) {
        self.token_positions.retain(|token| {
            self.positions
                .get(&token.inst_id)
                .is_some_and(|host| self.board_cells.battlefield.contains(&host.position))
        });
        self.fill_missing_bench();
    }

    pub(super) fn fill_missing_bench(&mut self) {
        let missing_characters: Vec<_> = self
            .characters
            .keys()
            .filter(|id| !self.positions.contains_key(id))
            .copied()
            .collect();
        let equipped = self.equipped_ids();
        let missing_equipment: Vec<_> = self
            .equipment
            .keys()
            .filter(|id| !self.positions.contains_key(id) && !equipped.contains(id))
            .copied()
            .collect();
        let occupied: BTreeSet<_> = self
            .positions
            .values()
            .map(|position| (position.chess_type, position.position))
            .collect();
        for (inst_ids, bench, chess_type) in [
            (missing_characters, &self.board_cells.character_bench, CHAR),
            (missing_equipment, &self.board_cells.equipment_bench, EQUIP),
        ] {
            let free = bench
                .iter()
                .rev()
                .filter(|cell| !occupied.contains(&(chess_type, **cell)));
            for (inst_id, position) in inst_ids.into_iter().zip(free) {
                self.positions.insert(
                    inst_id,
                    Position {
                        inst_id,
                        position: *position,
                        direction: 1,
                        chess_type,
                    },
                );
            }
        }
    }
}
