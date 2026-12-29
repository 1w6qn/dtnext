use super::*;
mod scene;

struct BattleView<'a> {
    view: &'a Value,
    seats: Vec<&'a Value>,
    own: usize,
    observed: usize,
    own_view: &'a Value,
    selected: &'a Value,
    phase: ScenePhase,
    active_phase: ScenePhase,
    coop: bool,
    legacy_season: bool,
}

fn seat_at<'a>(seats: &[&'a Value], index: usize) -> io::Result<&'a Value> {
    seats
        .get(index)
        .copied()
        .ok_or_else(|| io::Error::other("invalid AutoChess seat"))
}

pub(in super::super) fn battle_status(
    view: &Value,
    kind: BattleProjection<'_>,
    legacy_season: bool,
) -> io::Result<Frame> {
    BattleView::read(view, legacy_season)?.project(kind)
}

impl<'a> BattleView<'a> {
    fn read(view: &'a Value, legacy_season: bool) -> io::Result<Self> {
        let active_phase = room_phase(view)?;
        // 等待只改变重建席的画面。联防中仍须按联防战报判断各席进度。
        let phase = if view["sceneLost"] == true {
            ScenePhase::BattleWaiting
        } else {
            active_phase
        };
        let seats = seat_views(view);
        let coop = view["cooperative"] == true;
        let own = number(view, "seat") as usize;
        let observed = view["observationSeat"]
            .as_u64()
            .map_or(own, |index| index as usize);

        let own_view = seat_at(&seats, own)?;
        let selected = seat_at(&seats, observed)?;
        Ok(Self {
            view,
            seats,
            own,
            observed,
            own_view,
            selected,
            phase,
            active_phase,
            coop,
            legacy_season,
        })
    }

    fn project(&self, kind: BattleProjection<'_>) -> io::Result<Frame> {
        let Self {
            own,
            observed,
            own_view,
            selected,
            active_phase,
            legacy_season,
            ..
        } = *self;
        if let BattleProjection::Frozen(frozen) = kind {
            return Ok(frame(
                codec::message_id::BATTLE_SHOP_FROZEN_DN,
                encode_shop_frozen(own as i8, frozen, legacy_season),
            ));
        }
        let runtime: Vec<_> = self
            .seats
            .iter()
            .enumerate()
            .map(|(index, seat)| runtime_player(seat, index as u8, active_phase))
            .collect();
        if matches!(kind, BattleProjection::PlayerStatus) {
            return Ok(frame(
                codec::message_id::BATTLE_PLAYER_STATUS_DN,
                encode_player_status(&runtime, legacy_season)?,
            ));
        }

        let board = SeatBoard::read(selected, observed as u8);
        let characters = board.characters();
        let preparation = board.preparation(&characters, legacy_season);
        match kind {
            BattleProjection::OwnPreparation => {
                let own_board = SeatBoard::read(own_view, own as u8);
                let own_characters = own_board.characters();
                Ok(frame(
                    codec::message_id::BATTLE_PREPARATION_STATUS_DN,
                    own_board
                        .preparation(&own_characters, legacy_season)
                        .encode(legacy_season)?,
                ))
            }
            BattleProjection::Preparation => Ok(frame(
                codec::message_id::BATTLE_PREPARATION_STATUS_DN,
                preparation.encode(legacy_season)?,
            )),

            BattleProjection::Position(reserve_tokens) => self.position(board, reserve_tokens),
            BattleProjection::Purchase(id) => {
                let own_board = SeatBoard::read(own_view, own as u8);
                let own_characters = own_board.characters();
                let body = PreparationStatus::encode_purchase_response(
                    id,
                    PurchaseResult::Success,
                    Some(&own_board.preparation(&own_characters, legacy_season)),
                    legacy_season,
                )?;
                Ok(frame(codec::message_id::BATTLE_SHOP_BUY_DN, body))
            }

            _ => self.scene(
                matches!(kind, BattleProjection::Phase),
                &runtime,
                preparation,
            ),
        }
    }

    fn position(
        &self,
        board: SeatBoard<'_>,
        reserve_tokens: &[ChessPosition],
    ) -> io::Result<Frame> {
        let mut positions = board.positions;
        if self.observed == self.own {
            // A position reply replaces the client board. Keep its generated bench
            // tokens so it does not recreate them and send another move.
            for &token in reserve_tokens {
                let host_deployed = positions.iter().any(|position| {
                    position.chess_type == 0
                        && position.instance_id == token.instance_id
                        && position.position > 0
                });
                let slot_used = positions.iter().any(|position| {
                    position.chess_type != 1 && position.position == token.position
                });
                if host_deployed && !slot_used {
                    positions.push(token);
                }
            }
        }
        let status = BoardStatus {
            player_index: board.index,
            positions: &positions,
            bonds: &board.bonds,
        };
        Ok(frame(
            codec::message_id::BATTLE_CHANGE_POSITION_DN,
            status.encode(self.legacy_season)?,
        ))
    }

    fn snapshot(&self, scene: &SceneStatus<'_>) -> io::Result<Frame> {
        let seats = &self.seats;
        let Self {
            own,
            view,
            legacy_season,
            ..
        } = *self;
        let squad_bonds: Vec<Vec<_>> = seats
            .iter()
            .map(|seat| {
                values(&seat["squad"])
                    .map(|value| strings(&value["bonds"]))
                    .collect()
            })
            .collect();
        let squads: Vec<_> = seats
            .iter()
            .zip(&squad_bonds)
            .map(|(seat, bonds)| squad_slots(seat, bonds))
            .collect();
        let players: Vec<_> = seats
            .iter()
            .zip(&squads)
            .enumerate()
            .map(|(index, (seat, squad))| StaticPlayer {
                uid: string(seat, "uid"),
                index: index as i8,
                squad,
                band_id: string(seat, "bandId"),
                card: player_card(seat),
                skin_id: string(seat, "skinId"),
                banned_units: banned_units(seat),
            })
            .collect();
        let snapshot = BattleSnapshot {
            mode_id: string(view, "modeId"),
            stage_id: string(view, "stageId"),
            boss_id: string(view, "bossId"),
            hidden_boss_id: string(view, "hiddenBossId"),
            stage_seed: number(view, "stageSeed") as i32,
            player_index: own as u8,
            banned_bonds: &strings(&view["bannedBonds"]),
            players: &players,
            scene,
            enemy_types: &strings(&view["enemyTypes"]),
        };
        Ok(frame(
            codec::message_id::BATTLE_ALL_STATE_SYNC_DN,
            snapshot.encode(legacy_season)?,
        ))
    }
}
