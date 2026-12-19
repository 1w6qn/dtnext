use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::economy::Economy;
use super::effects::{EffectContext, EffectState};
use crate::RuleError;

const SLUG_TRAINING: &str = "enemyeffect_5_1";
// 规程联合轮选首席按 PRTS 的 30 秒计，模式表只提供后续席位的时长。
const REGULATION_FIRST_PICK_SECONDS: i64 = 30;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(super) enum BattleTactic {
    Global,
    BenchAtLeast(usize),
    BenchAtMost(usize),
    SameRowAtLeast(usize),
}

impl BattleTactic {
    fn read(rows: &Value) -> Option<Self> {
        // 首条是激活条件，后续战斗效果由客户端按同一 effectId 解析。
        rows[1]["key"].as_str()?;
        let condition = &rows[0];
        let count = || usize::try_from(board_integer(condition, "count")?).ok();
        match condition["key"].as_str()? {
            "global_special_choice_all_activated" => Some(Self::Global),
            "global_special_choice_prep_finish_bench_at_least" => Some(Self::BenchAtLeast(count()?)),
            "global_special_choice_prep_finish_bench_at_most" => {
                // 锐利的阈值为零，内容表可省略默认数值。
                let zero = blackboard(condition, "count")?["value"].is_null();
                Some(Self::BenchAtMost(if zero { 0 } else { count()? }))
            }
            "global_special_choice_prep_finish_same_row_at_least" => Some(Self::SameRowAtLeast(count()?)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecialPreparation {
    pub options: Vec<PreparationSlot>,
    pub players_queue: Vec<PreparationPlayer>,
    pub sp_id: String,
    pub fin_ts: i64,
    pub curr_queue_index: i8,
    pub is_coop_selection: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_tactic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparationSlot {
    pub unit_id: String,
    pub slot_id: u8,
    pub price: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparationPlayer {
    pub uid_index: u8,
    pub choice: i8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BountyEffect {
    pub effect_id: String,
    pub enemy_id: String,
    pub count: u8,
    pub coin: u8,
    pub rounds: u8,
    pub reward_on_victory: bool,
}

impl SpecialPreparation {
    pub(super) fn pick_seconds(season: &Value, mode_id: &str) -> Result<i64, RuleError> {
        season["modeDataDict"][mode_id]["specialPhaseTime"]
            .as_i64()
            .filter(|duration| *duration > 0)
            .ok_or_else(|| RuleError::internal("缺少卫戍协议机变时限"))
    }

    pub(super) fn round_robin(season: &Value, id: &str) -> bool {
        let selection = &season["effectChoiceInfoDict"][id]["selectionType"];
        selection.as_str() == Some("ROBIN") || selection.as_i64() == Some(0)
    }

    pub fn open<'a>(
        context: &EffectContext<'_>,
        regulation: Option<&Economy>,
        participants: impl Iterator<Item = (&'a Economy, &'a Value)>,
        seed: u64,
        now: i64,
    ) -> Result<Option<Self>, RuleError> {
        let (season, mode_id, round) = (context.season, context.mode_id, context.round);
        let multi = mode_id.starts_with("mode_multi_");
        let ordinary = if season.get("baseRewardDataList").is_some() {
            matches!(season["modeDataDict"][mode_id]["modeDifficulty"].as_str(), Some("FUNNY" | "NORMAL"))
        } else if multi {
            matches!(mode_id, "mode_multi_funny" | "mode_multi_normal")
        } else if let Some(difficulty) = mode_id
            .strip_prefix("mode_single_")
            .and_then(|id| id.parse::<u8>().ok())
        {
            difficulty <= 8
        } else {
            return Ok(None);
        };
        let round_key = round.to_string();
        let Some(entries) = season["battleDataDict"][mode_id][&round_key].as_array() else {
            return Ok(None);
        };
        if !entries.iter().any(|entry| entry["isSpPrepare"] == true) {
            return Ok(None);
        }

        // 内容表标记回合并定义事件。以下模式到事件族的映射是服务端近似规则。
        let bounties = |prefix| bounty_candidates(season, prefix, regulation.map(|_| round));
        let (id, mut candidates) = match round {
            3 => ("enemy_initial_1", bounties("enemyeffect_3_")),
            6 => ("equip_free_2", equipment_candidates(season, 2..=5)),
            9 if ordinary => ("buff_select_1", tactic_candidates(season, regulation)),
            9 => ("bossInitial_1", bounties("enemyeffect_b_")),
            11 => ("bounty_hunter_1", bounties("enemyeffect_16_")),
            _ => return Err(RuleError::internal("缺少卫戍协议机变回合处理")),
        };
        if let Some(economy) = regulation {
            if id == "equip_free_2" {
                if let Some(stock) = economy.equipment_stock() {
                    candidates.retain(|id| stock.weight(season, id) > 0);
                }
            }
            if id == "buff_select_1" {
                let mode = &season["modeDataDict"][mode_id];
                // 轮选共享槽位，驰援必须在每个参与席的当前等级都有目标。
                let shared = multi && Self::round_robin(season, id);
                for (player, squad) in participants {
                    let pool = player.reward_candidates(&EffectContext { squad, ..*context }, player.shop_level)?;
                    candidates.retain(|id| {
                        let tactic = &season["effectBuffInfoDataDict"][*id][0];
                        tactic["key"] != "single_special_choice_gain_bond_chess"
                            || recruit_bond(tactic).is_some_and(|bond| {
                                player.recruitment_bond_available(mode, bond) && pool.iter().any(|good| {
                                    player.intrinsic.has_bond(season, &good.chess_id, bond)
                                })
                            })
                    });
                    if !shared {
                        break;
                    }
                }
                candidates.retain(|id| {
                    let tactic = &season["effectBuffInfoDataDict"][*id][0];
                    tactic["key"] != "global_special_choice_bond_addlayer"
                        || tactic_bonds(tactic).is_some_and(|mut ids| ids.any(|bond| {
                            let row = &season["bondInfoDict"][bond];
                            row.is_object() && row["noStack"] != true && economy.layer_grant_bond_available(context.data, season, mode, bond)
                        }))
                });
            }
        }
        let high_bounty = regulation.is_some() && id == "bossInitial_1";
        let repeatable = regulation.is_some() && matches!(id, "buff_select_1" | "equip_free_2");
        let id = if multi {
            id.to_string()
        } else {
            format!("{id}_s")
        };
        let mut duration = Self::pick_seconds(season, mode_id)?;
        if regulation.is_some() && multi && Self::round_robin(season, &id) {
            duration = REGULATION_FIRST_PICK_SECONDS;
        }
        if season["effectChoiceInfoDict"][&id]["choiceEventId"].as_str() != Some(id.as_str())
            || candidates.is_empty() || (!repeatable && candidates.len() < 3)
        {
            return Err(RuleError::internal("缺少卫戍协议机变事件或候选"));
        }
        candidates.sort_unstable();
        let mut rng = StdRng::seed_from_u64(seed);
        candidates.shuffle(&mut rng);
        let slots = if multi { 6 } else { 3 };
        if high_bounty {
            if !bounty_effect(season, SLUG_TRAINING).is_some_and(|effect| {
                !effect.reward_on_victory && effect.coin == 0 && effect.count == 1 && effect.rounds == 1
            }) {
                return Err(RuleError::internal("缺少卫戍协议源石虫特训"));
            }
            candidates.truncate(slots - 1);
            candidates.push(SLUG_TRAINING);
            candidates.shuffle(&mut rng);
        } else if repeatable && candidates.len() < slots {
            // 装备与战术允许重复，仍按独立槽号轮选。
            candidates = candidates.into_iter().cycle().take(slots).collect();
        }
        let options = candidates
            .into_iter()
            .take(slots)
            .enumerate()
            .map(|(index, id)| PreparationSlot {
                unit_id: id.to_string(),
                slot_id: index as u8,
                price: 0,
            })
            .collect();
        Ok(Some(Self {
            options,
            players_queue: vec![PreparationPlayer {
                uid_index: 0,
                choice: -1,
            }],
            sp_id: id,
            fin_ts: now.saturating_add(duration),
            curr_queue_index: 0,
            is_coop_selection: false,
            pending_tactic: None,
        }))
    }

    pub(super) fn take_pending_tactic(&mut self) -> Option<String> {
        self.pending_tactic.take()
    }

    pub fn pick(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        effects: Option<&mut EffectState>,
        slot_id: u8,
    ) -> Result<Option<BountyEffect>, RuleError> {
        if self.curr_queue_index != 0 {
            return Err(RuleError::bad_request("卫戍协议机变选择已结束"));
        }
        let choice_player = self
            .players_queue
            .first_mut()
            .ok_or_else(|| RuleError::internal("缺少卫戍协议机变席位"))?;
        let option = self
            .options
            .iter()
            .find(|option| option.slot_id == slot_id)
            .ok_or_else(|| RuleError::bad_request("卫戍协议机变选项不存在"))?;
        let season = context.season;
        let id = &option.unit_id;
        let bounty = if !season["trapChessDataDict"][id].is_null() {
            if let Some(effects) = effects.filter(|_| option.price == 0) {
                effects.grant_selected_equipment(season, economy, id)?;
            } else {
                economy.receive_selected_equipment(season, id, option.price)?;
            }
            None
        } else if let Some(bounty) = bounty_effect(season, id) {
            Some(bounty)
        } else if effects.is_some() && context.mode_id.starts_with("mode_multi_") {
            // 联合机变先锁定选择，最后一席确定后才结算战术。
            self.pending_tactic = Some(id.clone());
            None
        } else {
            apply_tactic(context, economy, effects, id)?;
            None
        };
        choice_player.choice = slot_id as i8;
        self.curr_queue_index = -1;
        Ok(bounty)
    }

    pub fn timeout(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        mut effects: Option<&mut EffectState>,
    ) -> Result<Option<BountyEffect>, RuleError> {
        let slots: Vec<_> = self.options.iter().map(|option| option.slot_id).collect();
        for slot_id in slots {
            match self.pick(context, economy, effects.as_deref_mut(), slot_id) {
                Ok(bounty) => return Ok(bounty),
                Err(RuleError::BadRequest(_)) => continue,
                Err(error) => return Err(error),
            }
        }
        self.curr_queue_index = -1;
        Ok(None)
    }
}

fn equipment_candidates(season: &Value, tiers: std::ops::RangeInclusive<i64>) -> Vec<&str> {
    season["trapShopChessDatas"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, row)| {
            row["itemLevel"]
                .as_i64()
                .is_some_and(|level| tiers.contains(&level))
                && row["hideInShop"] != true
                && season["trapChessDataDict"][*id]["identifier"].is_number()
        })
        .map(|(id, _)| id.as_str())
        .collect()
}

fn bounty_candidates<'a>(
    season: &'a Value,
    legacy_prefix: &str,
    regulation_round: Option<u8>,
) -> Vec<&'a str> {
    season["effectBuffInfoDataDict"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, _)| id.as_str())
        .filter(|id| {
            let Some(round) = regulation_round else {
                return id.starts_with(legacy_prefix) && bounty_effect(season, id).is_some();
            };
            let Some((family, _)) = id.strip_prefix("enemyeffect_").and_then(|s| s.split_once('_')) else {
                return false;
            };
            let Some(effect) = bounty_effect(season, id) else {
                return false;
            };
            if effect.reward_on_victory || effect.coin == 0 {
                return false;
            }
            match round {
                9 => matches!(family, "3" | "b") && effect.rounds == 1,
                3 | 11 => matches!(family.parse::<u8>(), Ok(10..=20))
                    && (effect.rounds == 2 || (round == 11 && effect.rounds == 1)),
                _ => false,
            }
        })
        .collect()
}

fn bounty_effect(season: &Value, effect_id: &str) -> Option<BountyEffect> {
    let effect = season["effectBuffInfoDataDict"][effect_id]
        .as_array()?
        .first()?;
    let reward_on_victory = match effect["key"].as_str()? {
        "add_enemy_kill_gain_coin" => false,
        "add_enemy_selfbattle_win_gain_coin" => true,
        _ => return None,
    };
    let enemy_id = blackboard(effect, "enemy_id")?["valueStr"].as_str()?;
    let count = u8::try_from(board_integer(effect, "count")?).ok()?;
    // FlatBuffers 可省略源石虫特训黑板中值为零的数值字段。
    let coin = if effect_id == SLUG_TRAINING && blackboard(effect, "coin")?["value"].is_null() {
        0
    } else {
        u8::try_from(board_integer(effect, "coin")?).ok()?
    };
    let rounds = u8::try_from(board_integer(effect, "round")?).ok()?;
    if enemy_id.is_empty() || count == 0 || rounds == 0 {
        return None;
    }
    Some(BountyEffect {
        effect_id: effect_id.to_string(),
        enemy_id: enemy_id.to_string(),
        count,
        coin,
        rounds,
        reward_on_victory,
    })
}

fn tactic_equipment<'a>(season: &'a Value, tactic: &Value) -> Option<Vec<&'a str>> {
    match blackboard(tactic, "pool")?["valueStr"].as_str()? {
        "pool_equip_shop_1" => Some(equipment_candidates(season, 1..=1)),
        _ => None,
    }
}

fn tactic_candidates<'a>(season: &'a Value, regulation: Option<&Economy>) -> Vec<&'a str> {
    season["effectBuffInfoDataDict"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, rows)| {
            id.starts_with("allybuff_select_")
                && match rows[0]["key"].as_str() {
                    Some(
                        "global_special_choice_gain_coin"
                        | "global_special_choice_refresh_free"
                        | "global_special_choice_bond_addlayer",
                    ) => true,
                    Some("global_special_choice_gain_equip") => regulation.is_some_and(|economy| {
                        tactic_equipment(season, &rows[0]).is_some_and(|pool| {
                            pool.iter().any(|id| economy.equipment_available(season, id))
                        })
                    }),
                    Some(
                        "single_special_choice_gloden_char_chess"
                        | "single_special_choice_gloden_equip_chess"
                        | "single_special_choice_gain_bond_chess",
                    ) => regulation.is_some(),
                    _ => regulation.is_some() && BattleTactic::read(rows).is_some(),
                }
        })
        .map(|(id, _)| id.as_str())
        .collect()
}

fn recruit_bond(tactic: &Value) -> Option<&str> {
    blackboard(tactic, "bond")?["valueStr"].as_str()
}

fn tactic_bonds(tactic: &Value) -> Option<impl Iterator<Item = &str>> {
    Some(blackboard(tactic, "bond_list")?["valueStr"].as_str()?.split(','))
}

pub(super) fn apply_tactic(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effects: Option<&mut EffectState>,
    id: &str,
) -> Result<(), RuleError> {
    let (season, mode_id) = (context.season, context.mode_id);
    let rows = &season["effectBuffInfoDataDict"][id];
    if let Some(tactic) = BattleTactic::read(rows) {
        effects.ok_or_else(|| RuleError::internal("缺少卫戍协议战斗战术状态"))?
            .battle_tactics.insert(id.to_owned(), tactic);
        return Ok(());
    }
    let tactic = &rows[0];
    let count = board_integer(tactic, "count")
        .ok_or_else(|| RuleError::internal("无效的卫戍协议战术决策数值"))?;
    match tactic["key"].as_str() {
        Some("single_special_choice_gain_bond_chess") if count > 0 => {
            let bond = recruit_bond(tactic)
                .ok_or_else(|| RuleError::internal("缺少卫戍协议驰援盟约"))?;
            effects.ok_or_else(|| RuleError::internal("缺少卫戍协议驰援效果状态"))?
                .grant_reinforcements(context, economy, bond, count)
        }
        Some("single_special_choice_gloden_char_chess") => {
            economy.pending_character_upgrades = economy.pending_character_upgrades.saturating_add(count);
            Ok(())
        }
        Some("single_special_choice_gloden_equip_chess") => {
            economy.pending_equipment_upgrades = economy.pending_equipment_upgrades.saturating_add(count);
            Ok(())
        }
        Some("global_special_choice_gain_equip") => {
            let effects = effects.ok_or_else(|| RuleError::internal("缺少卫戍协议列装效果状态"))?;
            let mut pool = tactic_equipment(season, tactic)
                .ok_or_else(|| RuleError::internal("未知的卫戍协议列装装备池"))?;
            pool.sort_unstable();
            for _ in 0..count {
                let Some(index) = economy.sample_equipment(season, pool.iter().copied(), false) else {
                    break;
                };
                effects.grant_selected_equipment(season, economy, pool[index])?;
            }
            economy.refresh_item_bonds(context)
        }
        Some("global_special_choice_gain_coin") => {
            economy.grant_coin(count.min((i32::from(u8::MAX) - economy.coin).max(0)))
        }
        Some("global_special_choice_refresh_free") => {
            economy.grant_free_refreshes(count.min((i32::from(i8::MAX) - economy.free_refresh_cnt).max(0)))
        }
        Some("global_special_choice_bond_addlayer") => {
            let ids = tactic_bonds(tactic)
                .ok_or_else(|| RuleError::internal("缺少卫戍协议战术决策盟约"))?;
            economy.grant_bond_layers(context.data, season, mode_id, ids, count)?;
            if let Some(effects) = effects {
                effects.settle_shop_bonds(context, economy)?;
            }
            Ok(())
        }
        _ => Err(RuleError::internal("缺少卫戍协议战术决策处理")),
    }
}

fn blackboard<'a>(effect: &'a Value, key: &str) -> Option<&'a Value> {
    effect["blackboard"]
        .as_array()?
        .iter()
        .find(|row| row["key"].as_str() == Some(key))
}

fn board_integer(effect: &Value, key: &str) -> Option<i32> {
    let value = blackboard(effect, key)?["value"].as_f64()?;
    (value.fract() == 0.0 && (0.0..=f64::from(i32::MAX)).contains(&value)).then_some(value as i32)
}
