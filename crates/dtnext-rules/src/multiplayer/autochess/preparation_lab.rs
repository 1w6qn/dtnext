use dtnext_data::Package;
use serde_json::{json, Value};

use super::data::{ACTIVITY_ID, VERSION_ID};
use super::economy::{BoardCells, Economy};
use super::effects::{EffectContext, EffectState};
use super::AutoChessData;
use crate::RuleError;

const MODE: &str = "mode_single_funny";
const BAND: &str = "band_amiya";
const ROUNDS: u8 = 3;
const ACTIONS_PER_ROUND: u8 = 16;
pub const SCHEMA: &str = "dtnext-stronghold-prep-v1";

/// A headless economics task. The absence of battle is part of its contract.
pub struct PreparationLab {
    data: AutoChessData,
    squad: Value,
    frame: Option<Frame>,
}

#[derive(Clone)]
struct Episode {
    economy: Economy,
    effects: EffectState,
    round: u8,
    steps: u8,
    done: bool,
}

struct Frame {
    score: i64,
    choices: Vec<Choice>,
}

struct Choice {
    entry: Value,
    next: Episode,
}

impl PreparationLab {
    pub fn new(package: &Package) -> Result<Self, RuleError> {
        let data = AutoChessData::load(package)
            .filter(|data| !data.is_legacy())
            .ok_or_else(|| RuleError::bad_request("训练需要规程 V3_1 内容包"))?;
        let season = season(&data)?;
        let catalogue = season["charShopChessDatas"]
            .as_object()
            .ok_or_else(|| RuleError::internal("缺少规程招募目录"))?;
        // Fixture roster: ordinary visible operators, no player save or DIY selection.
        let squad = Value::Object(
            catalogue
                .iter()
                .filter_map(|(id, row)| {
                    let char_id = row["charId"].as_str().filter(|id| !id.is_empty())?;
                    (row["isHidden"] != true).then(|| (id.clone(), json!({"charId": char_id})))
                })
                .collect(),
        );
        Ok(Self {
            data,
            squad,
            frame: None,
        })
    }

    pub fn describe(&self) -> Value {
        json!({
            "schema": SCHEMA, "contentHash": self.data.content_hash,
            "activity": ACTIVITY_ID, "version": VERSION_ID,
            "mode": MODE, "band": BAND, "rounds": ROUNDS, "maxActionsPerRound": ACTIONS_PER_ROUND,
            "battleSimulated": false, "objective": "roster-score-v1",
        })
    }

    pub fn reset(&mut self, seed: u64) -> Result<Value, RuleError> {
        let mut episode = Episode {
            economy: Economy::new(seed, false),
            effects: EffectState::new((seed ^ (seed >> 32)) as i32),
            round: 1,
            steps: 0,
            done: false,
        };
        episode.economy.board_cells = BoardCells::single_normal();
        self.start_round(&mut episode)?;
        self.install(episode, None)
    }

    pub fn step(&mut self, index: usize) -> Result<Value, RuleError> {
        let previous = self
            .frame
            .as_ref()
            .ok_or_else(|| RuleError::bad_request("请先 reset"))?;
        let next = previous
            .choices
            .get(index)
            .ok_or_else(|| RuleError::bad_request("动作不在当前合法列表"))?
            .next
            .clone();
        self.install(next, Some(previous.score))
    }

    fn start_round(&self, episode: &mut Episode) -> Result<(), RuleError> {
        let season = season(&self.data)?;
        let round = episode.round;
        let income = episode
            .effects
            .begin_round(season, BAND, round, 3 + i32::from(round))?;
        episode
            .economy
            .begin_round(&self.data, season, MODE, &self.squad, round, income)?;
        episode.effects.grant_preparation_rewards(
            &self.data,
            season,
            BAND,
            MODE,
            &self.squad,
            &mut episode.economy,
            round,
        )?;
        Ok(())
    }

    fn choices(&self, episode: &Episode) -> Result<Vec<Choice>, RuleError> {
        if episode.done {
            return Ok(Vec::new());
        }
        let season = season(&self.data)?;
        let context = EffectContext {
            data: &self.data,
            season,
            mode_id: MODE,
            squad: &self.squad,
            band_id: BAND,
            round: episode.round,
        };
        let mut legal = Vec::new();
        let mut offer = |entry: Value, action, args: Value| {
            let mut next = episode.clone();
            match next
                .effects
                .operate_economy(&context, &mut next.economy, action, &args)
            {
                Ok(()) => {
                    next.steps += 1;
                    legal.push(Choice { entry, next });
                    Ok(())
                }
                Err(RuleError::BadRequest(_)) => Ok(()),
                Err(error) => Err(error),
            }
        };
        let economy = &episode.economy;
        if episode.steps < ACTIONS_PER_ROUND {
            let special = !economy.special_goods.is_empty();
            let goods = if special {
                &economy.special_goods
            } else {
                &economy.goods
            };
            for (slot, good) in goods {
                let (kind, level, copies) = if good.chess_type == 0 {
                    (
                        "buy_operator",
                        tier(season, &good.chess_id),
                        economy
                            .characters
                            .values()
                            .filter(|unit| unit.chess_id == good.chess_id)
                            .count(),
                    )
                } else {
                    (
                        "buy_item",
                        0,
                        economy
                            .equipment
                            .values()
                            .filter(|item| item.chess_id == good.chess_id)
                            .count(),
                    )
                };
                offer(
                    json!({"kind": kind, "slot": slot, "chessId": good.chess_id,
                        "level": level, "copies": copies, "price": good.price, "special": special}),
                    "shopBuy",
                    json!({"slotId": slot, "isSpecial": special}),
                )?;
            }
            if !special {
                offer(
                    json!({"kind": "refresh", "price": if economy.free_refresh_cnt > 0 { 0 } else { economy.refresh_price }}),
                    "shopRefresh",
                    json!({}),
                )?;
                offer(
                    json!({"kind": "upgrade", "price": economy.upgrade_price}),
                    "shopUpgrade",
                    json!({}),
                )?;
            }
            for item in economy.equipment.values() {
                if economy
                    .characters
                    .values()
                    .any(|unit| unit.equip_inst_ids.contains(&item.inst_id))
                {
                    continue;
                }
                for unit in economy.characters.values() {
                    // Model plain carry/consumption; replacing other items is outside this scenario.
                    offer(
                        json!({"kind":"equip", "item":item.inst_id, "target":unit.inst_id,
                            "chessId":item.chess_id, "level":tier(season, &unit.chess_id), "price":0}),
                        "useEquip",
                        json!({"equipChessInstId":item.inst_id, "charChessInstId":unit.inst_id,
                            "isChangeEquip":false,"unloadInstId":0}),
                    )?;
                }
            }
        }
        let mut next = episode.clone();
        next.effects
            .end_preparation(season, BAND, &mut next.economy, next.round)?;
        next.economy.end_preparation();
        if next.round == ROUNDS {
            next.done = true;
        } else {
            next.round += 1;
            next.steps = 0;
            self.start_round(&mut next)?;
        }
        legal.push(Choice {
            entry: json!({"kind":"end_round","price":0}),
            next,
        });
        Ok(legal)
    }

    fn install(
        &mut self,
        episode: Episode,
        previous_score: Option<i64>,
    ) -> Result<Value, RuleError> {
        let season = season(&self.data)?;
        let economy = &episode.economy;
        let score = score(season, economy);
        let choices = self.choices(&episode)?;
        let actions: Vec<_> = choices.iter().map(|choice| &choice.entry).collect();
        let mut view = json!({
            "round": episode.round, "done": episode.done, "score": score,
            "steps": episode.steps, "coin": economy.coin, "shopLevel": economy.shop_level,
            "operatorCount": economy.characters.len(), "itemCount": economy.equipment.len(),
            "actions": actions,
        });
        if let Some(previous_score) = previous_score {
            view["reward"] = json!(score - previous_score);
        }
        self.frame = Some(Frame { score, choices });
        Ok(view)
    }
}

fn season(data: &AutoChessData) -> Result<&Value, RuleError> {
    data.season(ACTIVITY_ID, VERSION_ID)
        .ok_or_else(|| RuleError::internal("缺少规程 V3_1 赛季表"))
}

fn tier(season: &Value, chess_id: &str) -> i64 {
    let normal = season["chessNormalIdLookupDict"][chess_id]
        .as_str()
        .unwrap_or(chess_id);
    season["charShopChessDatas"][normal]["chessLevel"]
        .as_i64()
        .unwrap_or(0)
}

fn score(season: &Value, economy: &Economy) -> i64 {
    let roster: i64 = economy
        .characters
        .values()
        .map(|unit| {
            let value = 3 + tier(season, &unit.chess_id);
            let elite = season["charChessDataDict"][&unit.chess_id]["isGolden"] == true;
            value * if elite { 4 } else { 1 } + unit.equip_inst_ids.len() as i64 * 2
        })
        .sum();
    roster + 3 * i64::from(economy.shop_level - 1)
}
