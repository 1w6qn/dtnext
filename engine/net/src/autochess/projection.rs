mod battle;

pub(super) use battle::battle_status;
use std::io;

use serde_json::Value;

use super::{
    battle_protocol::*,
    codec::{self, CharacterBattleStatus, ChessPosition, Frame, RoundEnemyInfo, SceneInfo},
    team_protocol::{self as team, connection_state, player_state, team_state},
};

pub(super) fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

pub(super) fn number(value: &Value, key: &str) -> i64 {
    value[key].as_i64().unwrap_or(0)
}

fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_object().into_iter().flat_map(|rows| rows.values())
}

pub(super) fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn strings(value: &Value) -> Vec<&str> {
    list(value).filter_map(Value::as_str).collect()
}

fn player_card(view: &Value) -> PlayerCard<'_> {
    let profile = &view["profile"];
    let avatar = &profile["avatar"];
    let avatar_type = match string(avatar, "type") {
        name @ ("NONE" | "ASSISTANT" | "ICON" | "DEFAULT") => name,
        _ => "NONE",
    };
    let skin = &profile["skin"];
    let name_card_skin = string(skin, "selected");
    PlayerCard {
        nick_name: string(profile, "nickName"),
        nick_number: string(profile, "nickNumber"),
        avatar_type,
        avatar_id: string(avatar, "id"),
        secretary: string(profile, "secretary"),
        secretary_skin_id: string(profile, "secretarySkinId"),
        secretary_skin_special: profile["secretarySkinSp"] == true,
        level: number(profile, "level") as i32,
        name_card_skin,
        name_card_template: number(&skin["tmpl"], name_card_skin) as u8,
    }
}

fn seat_views(view: &Value) -> Vec<&Value> {
    let seats: Vec<_> = list(&view["seats"]).collect();
    if seats.is_empty() {
        vec![view]
    } else {
        seats
    }
}

fn banned_units(view: &Value) -> Vec<team::BannedUnit<'_>> {
    list(&view["bannedUnits"])
        .filter_map(|row| Some(team::BannedUnit {
            bond_id: row["bondId"].as_str()?,
            chess_identifiers: list(&row["chessIdentifiers"])
                .filter_map(|id| i16::try_from(id.as_i64()?).ok()).collect(),
        })).collect()
}

fn team_player<'a>(view: &'a Value, phase: &str) -> team::PlayerStatus<'a> {
    let card = player_card(view);
    let ready = view["ready"] == true;
    let band = string(view, "bandId");
    let state = match phase {
        "building" if ready => player_state::BUILDING_READY,
        "building" => player_state::BUILDING_NOT_READY,
        "matching" => player_state::MATCHING,
        "briefing" if ready => player_state::INFO_CONFIRM,
        "briefing" => player_state::INFO_NOT_CONFIRM,
        "strategy" if !band.is_empty() => player_state::STRATEGY_CHOSEN,
        "strategy" => player_state::STRATEGY_NOT_CHOOSE,
        "diy" if ready => player_state::DIY_CHOSEN,
        "diy" => player_state::DIY_NOT_CHOOSE,
        "finished" => player_state::IN_SETTLE_RESULT,
        _ if view["finished"] == true => player_state::IN_SETTLE_RESULT,
        _ => player_state::IN_BATTLE,
    };
    team::PlayerStatus {
        uid: string(view, "uid"),
        nick_name: card.nick_name,
        nick_number: card.nick_number,
        avatar_type: card.avatar_type,
        avatar_id: card.avatar_id,
        secretary: card.secretary,
        secretary_skin_id: card.secretary_skin_id,
        secretary_skin_sp: card.secretary_skin_special,
        name_card_skin_id: card.name_card_skin,
        name_card_skin_template: card.name_card_template as i8,
        title: Vec::new(),
        strategy: band,
        level: card.level,
        state,
        connection_state: view["connectionState"]
            .as_i64()
            .map_or(connection_state::ONLINE, |value| value as i8),
        joint_ts: number(view, "startTs") as i32,
        medal_count: number(view, "trophy") as i32,
        gs_channel: 0,
        current_option_id: number(view, "currentOptionId") as i8,
        banned_options: list(&view["bannedOptions"])
            .filter_map(|option| Some(team::BannedOption {
                option_id: i8::try_from(option["optionId"].as_i64()?).ok()?,
                banned_units: banned_units(option),
            })).collect(),
        diy_chess_identifiers: list(&view["diy"])
            .filter_map(Value::as_i64)
            .map(|id| id as i16)
            .collect(),
    }
}

pub(super) fn team_status(view: &Value, legacy_season: bool) -> io::Result<Frame> {
    let phase = string(view, "phase");
    let state = match phase {
        "building" => team_state::BUILDING,
        "matching" => team_state::MATCHING,
        "briefing" => team_state::INFO_SHOW,
        "strategy" => team_state::STRATEGY_CHOOSE,
        "diy" => team_state::DIY_CHOOSE,
        "finished" => team_state::END,
        _ => team_state::IN_BATTLE,
    };
    let uid = string(view, "uid");
    let scene = &view["scene"];
    let deadline = number(view, "deadline");
    let seats = seat_views(view);
    let status = team::TeamStatus {
        team_state_end_ts: deadline,
        state,
        match_flag: view["matchFlag"] == true,
        mode_range: number(view, "modeRange") as i8,
        mode_id: string(view, "modeId"),
        owner_uid: view["ownerUid"].as_str().unwrap_or(uid),
        banned_bonds: legacy_season.then(|| strings(&view["bannedBonds"])),
        monster_keys: strings(&view["enemyTypes"]),
        boss_id: string(view, "bossId"),
        players: seats.iter().map(|seat| team_player(seat, phase)).collect(),
        scene: SceneInfo {
            scene_id: string(scene, "sceneId"),
            address: string(scene, "address"),
            token: string(scene, "token"),
        },
        strategy_decision_brief: team::StrategyDecisionBrief {
            round_finish_ts: deadline,
            can_skip: view["strategyCanSkip"] == true,
            current_uid: view["strategyUid"].as_str().unwrap_or(uid),
            choices: seats
                .iter()
                .map(|seat| team::StrategyChoice {
                    uid: string(seat, "uid"),
                    strategy: string(seat, "bandId"),
                    pass_count: i32::from(seat["passedStrategy"] == true),
                })
                .collect(),
        },
        stage_id: string(view, "stageId"),
    };
    status.encode()
}

pub(super) enum BattleProjection<'a> {
    Initial,
    Phase,
    Preparation,
    OwnPreparation,
    Position(&'a [ChessPosition]),
    Purchase(i32),
    Frozen(bool),
    PlayerStatus,
}

fn frame(message_id: u32, body: Vec<u8>) -> Frame {
    Frame { message_id, body }
}

fn room_phase(view: &Value) -> io::Result<ScenePhase> {
    match string(view, "phase") {
        "loading" => Ok(ScenePhase::Loading),
        "specialPreparation" => Ok(ScenePhase::SpecialPreparation),
        "preparation" => Ok(ScenePhase::Preparation),
        "battle" if !view["boss"].is_null() => Ok(ScenePhase::BossBattle),
        "battle" => Ok(ScenePhase::Battle),
        "helpBattle" => Ok(ScenePhase::HelpBattle),
        "paused" => Ok(ScenePhase::Pause),
        "finished" => Ok(ScenePhase::Settle),
        _ => Err(io::Error::other("invalid AutoChess battle phase")),
    }
}

fn runtime_player(view: &Value, index: u8, phase: ScenePhase) -> RuntimePlayer {
    let finished = view["finished"] == true || phase == ScenePhase::Settle;
    let ready = view["ready"] == true;
    let state = match phase {
        ScenePhase::Loading if ready => PlayerState::LoadingReady,
        ScenePhase::Loading => PlayerState::LoadingNotReady,
        ScenePhase::SpecialPreparation | ScenePhase::Preparation | ScenePhase::Pause if ready => {
            PlayerState::PreparationReady
        }
        ScenePhase::SpecialPreparation | ScenePhase::Preparation | ScenePhase::Pause => {
            PlayerState::PreparationNotReady
        }
        ScenePhase::HelpBattle if view["helpReported"] == true => PlayerState::BattleComplete,
        ScenePhase::HelpBattle => PlayerState::BattleNotComplete,
        _ if finished || view["reported"] == true => PlayerState::BattleComplete,
        _ => PlayerState::BattleNotComplete,
    };
    RuntimePlayer {
        player_index: index,
        finished,
        connection_state: view["connectionState"].as_u64().unwrap_or_default() as u8,
        shop_level: number(&view["economy"], "shopLevel") as u8,
        hp: number(view, "hp") as i16,
        state,
        streak: number(view, "streak") as u8,
        hp_not_changed_streak: number(view, "hpNotChangedStreak") as u8,
        hp_changed_streak: number(view, "hpChangedStreak") as u8,
        boss_damage: number(view, "bossDamage") as i32,
    }
}

struct SeatBoard<'a> {
    view: &'a Value,
    index: u8,
    instance_offset: i32,
    goods: Vec<StoreGood>,
    equipment_ids: Vec<Vec<i32>>,
    equipment: Vec<ItemChess>,
    positions: Vec<ChessPosition>,
    bonds: Vec<ChessBond>,
    effect_enemies: Vec<EffectEnemy<'a>>,
    directive_slots: Vec<PreparationSlot<'a>>,
    effect_progress: Vec<EffectProgress<'a>>,
    battle_effects: Vec<SpecialEffect<'a>>,
}

impl<'a> SeatBoard<'a> {
    fn read(view: &'a Value, index: u8) -> Self {
        let economy = &view["economy"];
        let goods = values(
            &economy[if special_goods(economy) {
                "specialGoods"
            } else {
                "goods"
            }],
        )
        .map(|value| StoreGood {
            slot_id: number(value, "slotId") as u8,
            price: number(value, "price") as u8,
            chess_identifier: number(value, "chessIdentifier") as i16,
            frozen: value["isFrozen"] == true,
        })
        .collect();
        let equipment_ids = values(&economy["characters"])
            .map(|value| {
                list(&value["equipInstIds"])
                    .filter_map(Value::as_i64)
                    .map(|id| id as i32)
                    .collect()
            })
            .collect();
        let equipment = values(&economy["equipment"])
            .map(|value| ItemChess {
                instance_id: number(value, "instId") as i32,
                chess_identifier: number(value, "chessIdentifier") as i16,
            })
            .collect();
        let positions = values(&economy["positions"])
            .chain(list(&economy["tokenPositions"]))
            .map(|value| ChessPosition {
                instance_id: number(value, "instId") as i32,
                position: number(value, "position") as i32,
                direction: number(value, "direction") as u8,
                chess_type: number(value, "chessType") as u8,
            })
            .collect();
        let bonds = values(&economy["bonds"])
            .map(|bond| ChessBond {
                active: bond["isActive"] == true,
                persistent_stacks: number(bond, "stackPersistCnt") as i16,
                temporary_stacks: number(bond, "stackTmpCnt") as i16,
                bond_identifier: number(bond, "bondIdentifier") as u8,
                character_count: number(bond, "charCnt") as u8,
            })
            .collect();
        let effect_enemies = list(&view["bounties"])
            .map(|bounty| EffectEnemy {
                effect_instance_id: number(bounty, "effectInstanceId") as i32,
                enemy_id: string(bounty, "enemyId"),
                count: number(bounty, "count") as u8,
                fixed_position: bounty["fixedPosition"].as_i64().unwrap_or(-1) as i32,
                coin: number(bounty, "coin") as u8,
            })
            .collect();
        let directive_progress = (|| {
            let current = view.get("effectProgress")?;
            let tag = current["tag"].as_str().filter(|tag| *tag == "value_target")?;
            let used = i32::try_from(current["used"].as_i64()?).ok()?;
            let limit = i32::try_from(current["limit"].as_i64()?).ok()?;
            if limit <= 0 || !(0..=limit).contains(&used) {
                return None;
            }
            // Native passive directive HUD queries BOND_SKILL (0), with no
            // target instance. Type BAND (1) is not read by this control.
            Some(EffectProgress {
                instance_id: -1,
                instance_type: 0,
                tag,
                values: vec![used, limit],
            })
        })();
        let effect_progress = directive_progress.into_iter()
            .chain(list(&view["roundRefreshGarrisonProgress"]).filter_map(|progress| {
                let instance_id = i32::try_from(progress["instanceId"].as_i64()?).ok()?;
                let tag = progress["tag"].as_str().filter(|tag| *tag == "single")?;
                let count = i32::try_from(progress["count"].as_i64()?).ok()?;
                (instance_id >= 0 && count >= 0).then(|| EffectProgress {
                    instance_id,
                    instance_type: 2, // Native GARRISON tooltip, not the directive HUD.
                    tag,
                    values: vec![count],
                })
            })).collect();
        let battle_effects = list(&view["battleSpecialEffects"])
            .map(|value| SpecialEffect {
                id: string(value, "effectId"),
                parameter: number(value, "effectParam") as i32,
            })
            .collect();
        Self {
            view,
            index,
            instance_offset: 0,
            goods,
            equipment_ids,
            equipment,
            positions,
            bonds,
            effect_enemies,
            directive_slots: preparation_slots(&view["selfChoice"]),
            effect_progress,
            battle_effects,
        }
    }

    fn characters(&self) -> Vec<CharacterChess<'_>> {
        values(&self.view["economy"]["characters"])
            .zip(&self.equipment_ids)
            .map(|(value, equipment_ids)| {
                let id = number(value, "instId") as i32;
                CharacterChess {
                    instance_id: id + self.instance_offset,
                    equipment_ids,
                    chess_identifier: number(value, "chessIdentifier") as i16,
                    bond_max_add: self.view["skillBondMaxAdd"][id.to_string()]
                        .as_i64()
                        .unwrap_or_default() as i16,
                    sell_price: number(value, "soldPrice") as u8,
                }
            })
            .collect()
    }

    fn rebase_instances(&mut self, offset: i32) -> io::Result<i32> {
        let next_offset = values(&self.view["economy"]["characters"])
            .map(|chess| number(chess, "instId") as i32)
            .chain(self.equipment.iter().map(|item| item.instance_id))
            .chain(self.positions.iter().map(|position| position.instance_id))
            .max()
            .unwrap_or_default()
            .checked_add(offset)
            .ok_or_else(|| io::Error::other("AutoChess help battle instance id overflow"))?;
        self.instance_offset = offset;
        for ids in &mut self.equipment_ids {
            for id in ids {
                if *id > 0 {
                    *id += offset;
                }
            }
        }
        for item in &mut self.equipment {
            item.instance_id += offset;
        }
        for position in &mut self.positions {
            position.instance_id += offset;
        }
        for (effect, value) in self
            .battle_effects
            .iter_mut()
            .zip(list(&self.view["battleSpecialEffects"]))
        {
            if value["targetType"] == "character" {
                effect.parameter = effect
                    .parameter
                    .checked_add(offset)
                    .ok_or_else(|| io::Error::other("AutoChess help battle target id overflow"))?;
            }
        }
        Ok(next_offset)
    }

    fn preparation<'b>(
        &'b self,
        characters: &'b [CharacterChess<'b>],
        legacy_season: bool,
    ) -> PreparationStatus<'b> {
        let economy = &self.view["economy"];
        let special = special_goods(economy);
        let skill = &self.view["playerSkill"];
        let free_refreshes = number(economy, "freeRefreshCnt") as i8;
        PreparationStatus {
            player_index: self.index,
            hp: number(self.view, "hp") as i16,
            round: number(self.view, "round") as u8,
            store: Store {
                level: number(economy, "shopLevel") as u8,
                coin: number(economy, "coin") as u8,
                upgrade_price: number(economy, "upgradePrice") as u8,
                // The Regulation button compares this cost directly to the balance;
                // the separately displayed free count does not change that check.
                refresh_price: if !legacy_season && free_refreshes > 0 {
                    0
                } else {
                    number(economy, "refreshPrice") as u8
                },
                goods_type: u8::from(special),
                free_refreshes,
                special_refresh: special
                    || list(&economy["bondRefreshes"]).next().is_some()
                    || list(&economy["preferentialRefreshes"]).next().is_some(),
                goods: &self.goods,
                refresh_sequence: number(economy, "refreshSeq") as u8,
            },
            characters,
            equipment: &self.equipment,
            positions: &self.positions,
            bonds: &self.bonds,
            max_deployment: number(self.view, "maxDeployment") as u8,
            effect_enemies: &self.effect_enemies,
            self_choice: (!self.directive_slots.is_empty()).then(|| SelfChoice {
                options: &self.directive_slots,
                id: string(&self.view["selfChoice"], "id"),
            }),
            effect_progress: &self.effect_progress,
            effects: &self.battle_effects,
            coin_cost: number(self.view, "roundCoinCost").clamp(0, i64::from(u8::MAX)) as u8,
            player_skill: PlayerSkill {
                id: string(skill, "id"),
                active: skill["active"] == true,
                cost: number(skill, "cost") as u8,
                used_count: number(skill, "usedCount") as u8,
                limit: number(skill, "limit") as u8,
                available_round: number(skill, "availableRound") as u8,
                unlock_progress: number(skill, "unlockProgress") as i32,
                unlock_target: number(skill, "unlockTarget") as i32,
            },
            ..PreparationStatus::default()
        }
    }

    fn deployment<'b>(&'b self, characters: &'b [CharacterChess<'b>]) -> BattleDeployment<'b> {
        BattleDeployment {
            player_index: self.index,
            characters,
            equipment: &self.equipment,
            positions: &self.positions,
            bonds: &self.bonds,
            ..BattleDeployment::default()
        }
    }
}

fn special_goods(economy: &Value) -> bool {
    economy["specialGoods"]
        .as_object()
        .is_some_and(|goods| !goods.is_empty())
}

fn round_enemies(view: &Value) -> Vec<RoundEnemyInfo<'_>> {
    list(&view["enemyPlan"])
        .filter(|enemy| number(enemy, "effectInstanceId") == 0 || enemy["replacedEnemyKey"].is_string())
        .map(|enemy| RoundEnemyInfo {
            enemy_type: number(enemy, "enemyType") as u8,
            enemy_key: enemy["replacedEnemyKey"].as_str().unwrap_or_else(|| string(enemy, "enemyKey")),
            action_index: number(enemy, "actionIndex") as u8,
            count: number(enemy, "count") as u8,
            round: number(enemy, "round") as u8,
        })
        .collect()
}

struct EnemyWave<'a> {
    row: &'a Value,
    ids: Vec<i32>,
}

impl EnemyWave<'_> {
    fn battle_enemy(&self) -> BattleEnemy<'_> {
        BattleEnemy {
            enemy_id: string(self.row, "enemyKey"),
            action_index: number(self.row, "actionIndex") as i8,
            effect_instance_id: number(self.row, "effectInstanceId") as i32,
            instance_ids: &self.ids,
        }
    }
}

fn enemy_waves(view: &Value, round: u8, base_id: i32) -> Vec<EnemyWave<'_>> {
    let mut next_id = base_id + 1;
    list(&view["enemyPlan"])
        .filter(|enemy| number(enemy, "round") == i64::from(round))
        .map(|row| {
            let start = next_id;
            next_id += number(row, "count") as i32;
            EnemyWave {
                row,
                ids: (start..next_id).collect(),
            }
        })
        .collect()
}

fn preparation_slots(value: &Value) -> Vec<PreparationSlot<'_>> {
    list(&value["options"])
        .map(|option| PreparationSlot {
            unit_id: string(option, "unitId"),
            slot_id: number(option, "slotId") as u8,
            price: number(option, "price") as u8,
        })
        .collect()
}

fn squad_slots<'a>(view: &'a Value, bonds: &'a [Vec<&'a str>]) -> Vec<SquadSlot<'a>> {
    values(&view["squad"])
        .zip(bonds)
        .map(|(value, bonds)| SquadSlot {
            chess_id: string(value, "chessId"),
            char_id: string(value, "charId"),
            template_id: string(value, "tmplId"),
            cultivate_effect_id: string(value, "cultivateEffect"),
            current_equip: string(value, "currentEquip"),
            skin_id: string(value, "skin"),
            chess_type: number(value, "type") as u8,
            potential_rank: number(value, "potentialRank") as i8,
            skill_index: number(value, "skillIndex") as i8,
            bonds,
            banned: value["banned"] == true,
        })
        .collect()
}
