use super::*;

pub(super) fn actions_at(snapshot: &Value, sequence: i32) -> io::Result<Vec<BattleStepAction>> {
    list(&snapshot["boss"]["history"][sequence.to_string()])
        .map(|action| {
            Ok(BattleStepAction {
                operation: BattleStepOperation::try_from(number(action, "operation") as u8)?,
                params: list(&action["params"])
                    .filter_map(Value::as_i64)
                    .map(|value| value as i32)
                    .collect(),
            })
        })
        .collect()
}

pub(super) fn boss_step(snapshot: &Value, sequence: i32) -> io::Result<Frame> {
    Ok(Frame {
        message_id: wire::BATTLE_BOSS_STEP_DN,
        body: BattleStep {
            sequence,
            duration: BOSS_STEP_MS as i32,
            actions: &actions_at(snapshot, sequence)?,
        }
        .encode()?,
    })
}

pub(super) fn departure(view: &Value) -> Frame {
    team::departure(
        view["kickReason"]
            .as_i64()
            .and_then(|value| i8::try_from(value).ok()),
    )
}

pub(super) fn team_command(request: TeamRequest<'_>) -> Option<(&'static str, Value)> {
    Some(match request {
        TeamRequest::Leave => ("leave", json!({})),
        TeamRequest::BackTeam => ("backTeam", json!({})),
        TeamRequest::ReadyInRoom { ready } => ("readyInRoom", json!({"ready":ready})),
        TeamRequest::StartMatch => ("startMatch", json!({})),
        TeamRequest::CancelMatch => ("cancelMatch", json!({})),
        TeamRequest::Kick { uid } => ("kick", json!({"uid":uid})),
        TeamRequest::ChangeMode { mode_id } => ("changeMode", json!({"modeId":mode_id})),
        TeamRequest::ChangeMatchOption { option } => {
            ("changeMatchOption", json!({"option":option}))
        }
        TeamRequest::ChangeMatchFlag { match_flag } => {
            ("changeMatchFlag", json!({"matchFlag":match_flag}))
        }
        TeamRequest::Chat {
            emoji_group,
            emoji_id,
        } => ("chat", json!({"emojiGroup":emoji_group,"emojiId":emoji_id})),
        TeamRequest::EnemyAssignReady { ready } => ("enemyAssignReady", json!({"ready": ready})),
        TeamRequest::ChooseStrategy { skip, strategy } => {
            ("chooseStrategy", json!({"strategy":strategy,"skip":skip}))
        }
        TeamRequest::DiyChooseReady {
            selected_identifiers,
        } => (
            "diyChooseReady",
            json!({"identifiers": selected_identifiers}),
        ),
        TeamRequest::DiyChooseRevoke => ("diyChooseRevoke", json!({})),
        TeamRequest::ChangeBondGroup { option_id } => {
            ("changeBondGroup", json!({"optionId":option_id}))
        }
        TeamRequest::GetNameCard { .. } => return None,
    })
}

pub(super) enum Reply {
    Phase,
    BossActions,
    Silent,
    Preparation,
    Position(Vec<ChessPosition>),
    Purchase(i32),
    Frozen(bool),
}

// PreparationStatus establishes the full roster and bond list. The 2.8.01
// Regulation client's BoardStatus refresh (RVA 0xBEF750) only updates bond IDs
// already in its list. Use the existing full update when a solo move creates
// or removes a bond row; edits to an existing row still use the position delta.
pub(super) fn position_adds_full_preparation(
    before: &Value,
    after: &Value,
    legacy_season: bool,
    cooperative: bool,
) -> bool {
    if before["characters"] != after["characters"] || before["equipment"] != after["equipment"] {
        return true;
    }
    if legacy_season || cooperative {
        return false;
    }
    let old = before["bonds"].as_object();
    let new = after["bonds"].as_object();
    old.map_or(0, |rows| rows.len()) != new.map_or(0, |rows| rows.len())
        || old
            .into_iter()
            .flat_map(|rows| rows.keys())
            .any(|id| !new.is_some_and(|rows| rows.contains_key(id)))
}

pub(super) fn battle_command(request: BattleRequest<'_>, legacy_season: bool) -> (&'static str, Value, Reply) {
    match request {
        BattleRequest::LoadingReady { round_enemies } => (
            "loadingReady",
            json!({"roundEnemies": round_enemies}),
            Reply::Phase,
        ),
        BattleRequest::PreparationReady { ready_type } => (
            "preparationReady",
            json!({"readyType": ready_type}),
            Reply::Phase,
        ),
        BattleRequest::SelfBattleFinish {
            round,
            from_rejoin,
            escaped_instance_ids,
            escaped_token_instance_ids,
            killed,
            characters,
            ..
        } => {
            let kills: Vec<_> = killed
                .into_iter()
                .map(|kill| kill.enemy_instance_id)
                .collect();
            (
                "selfBattleFinish",
                json!({"round":round, "fromRejoin":from_rejoin, "escaped":escaped_instance_ids,
                "escapedTokens":escaped_token_instance_ids,"killed":kills,"characters":characters}),
                Reply::Phase,
            )
        }
        BattleRequest::HelpBattleFinish {
            round,
            from_rejoin,
            escaped,
            killed,
        } => {
            let project_enemy = |enemy: codec::HelpBattleEnemy<'_>| {
                json!({
                    "ownerIndex": battle::room_seat(enemy.owner_index, legacy_season), "enemyId": enemy.enemy_id,
                    "instanceId": enemy.instance_id, "token": enemy.token,
                })
            };
            let escaped: Vec<_> = escaped.into_iter().map(project_enemy).collect();
            let kills: Vec<_> = killed.into_iter().map(|kill| json!({
                "killerIndex": battle::room_seat(kill.killer_index, legacy_season), "enemy": project_enemy(kill.enemy),
                "attackerInstanceId": kill.attacker_instance_id, "damageSource": kill.damage_source,
            })).collect();
            (
                "helpBattleFinish",
                json!({"round": round, "fromRejoin": from_rejoin, "escaped": escaped, "killed": kills}),
                Reply::Phase,
            )
        }
        BattleRequest::Observe { player_index } => (
            "observe",
            json!({"index":battle::room_seat(player_index, legacy_season)}),
            Reply::Phase,
        ),
        BattleRequest::CancelObserve => ("cancelObserve", json!({}), Reply::Phase),
        BattleRequest::Chat {
            emoji_group,
            emoji_id,
        } => (
            "chat",
            json!({"emojiGroup":emoji_group,"emojiId":emoji_id}),
            Reply::Phase,
        ),
        BattleRequest::AddBondLayers {
            source_instance_id,
            request_sequence,
            changes,
        } => (
            "addBondLayers",
            json!({"source":source_instance_id,"sequence":request_sequence,"changes":changes}),
            Reply::Silent,
        ),
        BattleRequest::UsePlayerSkill {
            target_type,
            params,
        } => (
            "useSkill",
            json!({"targetType":target_type,"params":params}),
            Reply::Preparation,
        ),
        BattleRequest::UseMagic {
            instance_id,
            deploy_count,
            positions,
        } => (
            "useMagic",
            json!({"instId":instance_id,"deployCount":deploy_count,"positions":positions}),
            Reply::Preparation,
        ),
        BattleRequest::ShopRefresh => ("shopRefresh", json!({}), Reply::Preparation),
        BattleRequest::ShopBuy {
            request_id,
            slot_id,
            is_special,
        } => (
            "shopBuy",
            json!({
                "requestId": request_id, "slotId": slot_id, "isSpecial": is_special,
            }),
            Reply::Purchase(request_id),
        ),
        BattleRequest::ShopFrozen { is_frozen } => (
            "shopFrozen",
            json!({"isFrozen": is_frozen}),
            Reply::Frozen(is_frozen),
        ),
        BattleRequest::ShopUpgrade => ("shopUpgrade", json!({}), Reply::Preparation),
        BattleRequest::UseEquip {
            char_chess_instance_id,
            equip_chess_instance_id,
            is_change_equip,
            unload_instance_id,
        } => (
            "useEquip",
            json!({
                "charChessInstId": char_chess_instance_id, "equipChessInstId": equip_chess_instance_id,
                "isChangeEquip": is_change_equip, "unloadInstId": unload_instance_id,
            }),
            Reply::Preparation,
        ),
        BattleRequest::DestroyChess {
            instance_id,
            chess_type,
        } => (
            "destroyChess",
            json!({"instId": instance_id, "chessType": chess_type}),
            Reply::Preparation,
        ),
        BattleRequest::ChangePosition {
            deploy_count,
            positions,
        } => {
            let reserve_tokens = positions
                .iter()
                .copied()
                .filter(|position| {
                    !legacy_season && position.chess_type == 3 && position.position <= 0
                })
                .collect();
            (
                "changePosition",
                json!({"deployCount": deploy_count, "positions": positions}),
                Reply::Position(reserve_tokens),
            )
        }
        BattleRequest::SpecialPreparationPick { slot_id } => (
            "specialPreparationPick",
            json!({"slotId": slot_id}),
            Reply::Phase,
        ),
        BattleRequest::SelfChoicePick { slot_id } => (
            "selfChoicePick",
            json!({"slotId": slot_id}),
            Reply::Preparation,
        ),
        BattleRequest::BossActions {
            sequence,
            player_index,
            actions,
        } => (
            "bossActions",
            json!({"sequence": sequence, "playerIndex": battle::room_seat(player_index, legacy_season), "actions": actions}),
            Reply::BossActions,
        ),
        BattleRequest::BossHistory { .. } => unreachable!("history is a socket projection"),
        BattleRequest::Pause => ("pause", json!({}), Reply::Phase),
        BattleRequest::Resume => ("resume", json!({}), Reply::Phase),
        BattleRequest::Quit => ("quit", json!({}), Reply::Phase),
    }
}
