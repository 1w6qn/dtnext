use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use base64::{Engine, engine::general_purpose::STANDARD};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use rand::{Rng, SeedableRng, rngs::StdRng};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Catalog, EXT, PATH, TRAINING, number, pool, progression, text};
use crate::RuleError;

mod economy;
mod tactics;

const SELECT_TEAM: i64 = 0;
const SHOP: i64 = 1;
const BATTLE: i64 = 2;
const CHOOSE_TALENT: i64 = 3;
const TO_SETTLE: i64 = 4;

#[derive(Deserialize, Serialize)]
struct Force {
    hp: i64,
    initial_hp: i64,
    effects: Vec<Value>,
}

#[derive(Deserialize, Serialize)]
struct PendingBattle {
    id: String,
    login_time: i64,
    start_ts: i64,
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    digest: u64,
    response: Value,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Run {
    start_ts: i64,
    seed: i32,
    mode: String,
    stage_id: String,
    phase: i64,
    band_id: String,
    force_order: Vec<String>,
    forces: BTreeMap<String, Force>,
    force_index: usize,
    round: i64,
    round_id: String,
    hp: i64,
    shield: i64,
    next_instance: i64,
    refreshes: u64,
    free_refreshes: u32,
    store: Value,
    table: Value,
    buff: Value,
    talents: Vec<Value>,
    choices: Vec<String>,
    chess_pool: Value,
    acquired: BTreeMap<String, i64>,
    deployed: BTreeMap<String, i64>,
    promotions: i64,
    dispatch: Vec<i64>,
    encounters: BTreeMap<String, i64>,
    round_started_ts: Option<i64>,
    pending: Option<PendingBattle>,
    last_finish: Option<Receipt>,
    finished_reports: BTreeSet<u64>,
}

fn run_path() -> [&'static str; 3] {
    [EXT[0], EXT[1], "run"]
}

fn game_path() -> [&'static str; 4] {
    [PATH[0], PATH[1], PATH[2], "game"]
}

fn receipt_path() -> [&'static str; 3] {
    [EXT[0], EXT[1], "settled"]
}

impl Run {
    fn rng(&self, purpose: u64) -> StdRng {
        StdRng::seed_from_u64(
            (self.seed as u32 as u64) ^ (self.round as u64).rotate_left(32) ^ purpose,
        )
    }

    fn force(&self) -> &str {
        self.force_order
            .get(self.force_index)
            .map_or("", String::as_str)
    }

    fn cleared(&self) -> bool {
        self.forces.values().all(|force| force.hp == 0)
    }

    fn view(&self, content: &Catalog) -> Value {
        let forces: BTreeMap<_, _> = self
            .forces
            .iter()
            .map(|(id, force)| {
                (
                    id,
                    json!({"forceId":id, "hp":force.hp, "effect":force.effects, "extraForce":[]}),
                )
            })
            .collect();
        json!({
            "startTs": self.start_ts.to_string(),
            "seed": self.seed,
            "mode": self.mode,
            "state": self.phase,
            "bandId": self.band_id,
            "talent": self.talents,
            "talentChoices": self.choices,
            "currForce": self.force(),
            "allForces": forces,
            "rewardEnemyRound": content.constants()["bonusRound"],
            "health": {"hp": self.hp, "shield": self.shield},
            "turn": self.round,
            "roundId": self.round_id,
            "stageId": self.stage_id,
            "store": self.store,
            "table": self.table,
            "buff": self.buff,
        })
    }

    fn read(state: &mut PlayerState) -> Result<Option<Self>, RuleError> {
        state
            .get(&run_path())
            .map(|run| {
                serde_json::from_value(run)
                    .map_err(|error| RuleError::internal(format!("无效的卫戍协议存档 {error}")))
            })
            .transpose()
    }

    fn write(&self, state: &mut PlayerState, content: &Catalog) -> Result<(), RuleError> {
        let stored = serde_json::to_value(self)?;
        state.set_value(&run_path(), stored)?;
        state.set_value(&game_path(), self.view(content))?;
        Ok(())
    }

    fn add_talent(&mut self, id: &str, now: i64) {
        self.talents.push(json!({
            "instId": self.talents.len() + 1,
            "effectId": id,
            "ts": now,
            "startRound": self.round,
        }));
    }
}

pub(super) fn start(
    state: &mut PlayerState,
    content: &Catalog,
    now: i64,
    mode: &str,
    seed: i32,
) -> Result<Value, RuleError> {
    if let Some(run) = Run::read(state)? {
        if run.mode == mode && run.phase == SELECT_TEAM {
            return Ok(json!({}));
        }
        return Err(RuleError::bad_request("已有进行中的卫戍模拟"));
    }
    progression::check_mode(state, mode)?;
    let protect = state
        .get_i64(&[PATH[0], PATH[1], PATH[2], "protectTs"])
        .unwrap_or(0);
    if protect > now {
        return Err(RuleError::bad_request("卫戍模拟仍在重载"));
    }

    let mut rng = StdRng::seed_from_u64(seed as u32 as u64);
    let mut stage_choices = Vec::new();
    let mut total_weight = 0_i64;
    for (id, stage) in content.activity["stageDatasDict"]
        .as_object()
        .into_iter()
        .flatten()
    {
        let allowed = stage["mode"]
            .as_array()
            .is_some_and(|modes| modes.iter().any(|id| id == mode));
        if allowed {
            let weight = number(stage, "weight").max(0);
            if weight > 0 {
                total_weight += weight;
                stage_choices.push((id, total_weight));
            }
        }
    }
    if total_weight == 0 {
        return Err(RuleError::internal("卫戍协议缺少可用地图"));
    }
    let roll = rng.gen_range(0..total_weight);
    let stage_id = stage_choices
        .into_iter()
        .find(|(_, limit)| roll < *limit)
        .map(|(id, _)| id.clone())
        .ok_or_else(|| RuleError::internal("卫戍协议地图权重无效"))?;

    let mut forces = BTreeMap::new();
    let mut eligible = Vec::new();
    for (id, force) in content.activity["forceDataListDict"]
        .as_object()
        .into_iter()
        .flatten()
    {
        if let Some(hp) = force["modeHpDatas"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["modeId"] == mode)
            .and_then(|row| row["hp"].as_i64())
            .filter(|hp| *hp > 0)
        {
            eligible.push((id, hp));
        }
    }
    if eligible.len() < 2 {
        return Err(RuleError::internal("卫戍协议缺少可用进攻方"));
    }
    let mut force_order = Vec::new();
    for _ in 0..2 {
        let index = rng.gen_range(0..eligible.len());
        let (id, hp) = eligible.remove(index);
        forces.insert(
            id.clone(),
            Force {
                hp,
                initial_hp: hp,
                effects: Vec::new(),
            },
        );
        force_order.push(id.clone());
    }

    let run = Run {
        start_ts: now,
        seed,
        mode: mode.to_owned(),
        stage_id,
        phase: SELECT_TEAM,
        band_id: String::new(),
        force_order,
        forces,
        force_index: 0,
        round: 0,
        round_id: String::new(),
        hp: 0,
        shield: 0,
        next_instance: 1,
        refreshes: 0,
        free_refreshes: 0,
        store: json!({"lv":1,"coin":0,"isForzen":false,"upgradePrice":0,"refreshPrice":0,
            "charGoods":{},"trapGoods":{}}),
        table: json!({"chars":[],"trap":[],"recruitCard":null,"spellUsing":{},
            "gameInfo":{"chessInstMap":{}}}),
        buff: json!({"gainCoinCounter":{},"killEnemyCounter":{},"chessPurchase":{},
            "specialRefresh":{"cnt":0},"battleLayers":{},"equipCoinJar":{},"slotAdd":0,
            "effectShow":{}}),
        talents: Vec::new(),
        choices: Vec::new(),
        chess_pool: state
            .get(&[PATH[0], PATH[1], PATH[2], "chessPool"])
            .unwrap_or_else(|| json!({})),
        acquired: BTreeMap::new(),
        deployed: BTreeMap::new(),
        promotions: 0,
        dispatch: Vec::new(),
        encounters: BTreeMap::new(),
        round_started_ts: None,
        pending: None,
        last_finish: None,
        finished_reports: BTreeSet::new(),
    };
    run.write(state, content)?;
    state.remove_value(&receipt_path())?;
    state.set_value(
        &[PATH[0], PATH[1], PATH[2], "protectTs"],
        json!(now.saturating_add(number(content.constants(), "startCd"))),
    )?;
    Ok(json!({}))
}

pub(super) fn choose_band(
    state: &mut PlayerState,
    content: &Catalog,
    now: i64,
    band_id: &str,
) -> Result<Value, RuleError> {
    let mut run = Run::read(state)?.ok_or_else(|| RuleError::bad_request("没有进行中的卫戍模拟"))?;
    if run.band_id == band_id && !run.band_id.is_empty() {
        return Ok(json!({}));
    }
    let band = &content.activity["bandDataListDict"][band_id];
    if run.phase != SELECT_TEAM
        || band.is_null()
        || (run.mode == TRAINING && band_id != "band_kalts")
    {
        return Err(RuleError::bad_request("当前无法选择该卫戍策略"));
    }
    progression::check_band(state, band_id)?;
    run.band_id = band_id.to_owned();
    run.hp = number(band, "totalHp");
    run.round = 1;
    run.add_talent(text(band, "initialEffectId"), now);
    run.begin_round(content, now)?;
    run.write(state, content)?;
    Ok(json!({}))
}

impl Run {
    fn begin_round(&mut self, content: &Catalog, now: i64) -> Result<(), RuleError> {
        let force_id = self.force();
        let waves = content.activity["forceLevelDetailedDataDict"][force_id]
            .as_array()
            .ok_or_else(|| RuleError::internal("卫戍协议敌方波次不存在"))?;
        let wave = waves
            .iter()
            .find(|wave| wave["round"].as_i64() == Some(self.round))
            .or_else(|| waves.last())
            .and_then(|wave| wave["roundData"].as_object())
            .and_then(|waves| waves.keys().next())
            .ok_or_else(|| RuleError::internal("卫戍协议敌方波次为空"))?;
        self.round_id.clone_from(wave);
        if let Some(id) = tactics::enemy_tactic(self, content) {
            let force = self.force().to_owned();
            let effects = &mut self.forces.get_mut(&force).expect("active force").effects;
            effects.push(
                json!({"instId":effects.len()+1,"effectId":id,"ts":now,"startRound":self.round}),
            );
        }
        for force in self.forces.values_mut() {
            force
                .effects
                .retain(|effect| effect["effectId"] != "aceffect_enemy_tem");
        }
        if self.round == number(content.constants(), "bonusRound") {
            let force_id = self.force().to_owned();
            let effects = &mut self
                .forces
                .get_mut(&force_id)
                .expect("active force")
                .effects;
            effects.push(
                json!({"instId":effects.len()+1,"effectId":"aceffect_enemy_tem",
                "ts":now,"startRound":self.round}),
            );
        }
        self.table["spellUsing"] = json!({});
        self.phase = SHOP;
        self.refreshes = 0;
        self.store["coin"] = json!(match (self.mode.as_str(), self.round) {
            (TRAINING, 1) => 5,
            (TRAINING, 2) => 13,
            (TRAINING, _) => 10,
            ("mode_funny", round) => (4 + round).min(12),
            (_, round) => (2 + round).min(10),
        });
        let level = number(&self.store, "lv");
        let current = shop_level(content, &self.mode, level)?;
        self.shield = number(current, "baseShieldValue");
        let discount = number(content.constants(), "deltaShopUpgradePrice");
        if self.round == 1 {
            self.store["upgradePrice"] = json!(upgrade_price(content, &self.mode, level));
        } else {
            self.store["upgradePrice"] =
                json!((number(&self.store, "upgradePrice") - discount).max(0));
        }
        self.store["refreshPrice"] = json!(self.refresh_price(content));
        if self.has_talent("aceffect_ally_13") {
            self.credit(1);
        }
        if self.store["isForzen"] != true {
            self.roll_shop(content, 0)?;
        }
        self.store["isForzen"] = json!(false);
        self.buff["specialRefresh"]["cnt"] = json!(i64::from(self.band_id == "band_heyak"));
        self.store["refreshPrice"] = json!(self.refresh_price(content));
        self.choices = tactics::talents(self, content);
        if !self.choices.is_empty() {
            self.phase = CHOOSE_TALENT;
        }
        Ok(())
    }

    fn roll_shop(&mut self, content: &Catalog, refresh: u64) -> Result<(), RuleError> {
        let lv = number(&self.store, "lv");
        let level = shop_level(content, &self.mode, lv)?;
        let mut rng = self.rng(0x1000 + refresh);
        let chars = content.activity["charShopChessDatas"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, row)| {
                let grade = number(row, "chessLevel");
                (1..=lv).contains(&grade)
                    && (row["isDiyChessSlot"] != true
                        || (self.mode != TRAINING && self.chess_pool.get(*id).is_some()))
            })
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>();
        let items = content.activity["trapShopChessDatas"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, row)| {
                row["hideInChessShop"] != true && (1..=lv).contains(&number(row, "itemLevel"))
            })
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>();
        let goods = |ids: &[&str],
                     count: i64,
                     table: &Value,
                     price_delta: i64,
                     rng: &mut StdRng|
         -> Value {
            if ids.is_empty() {
                return json!({});
            }
            let rows: BTreeMap<_, _> = (0..count)
                .map(|index| {
                    let id = ids[rng.gen_range(0..ids.len())];
                    let price = number(&table[id], "purchasePrice") + price_delta;
                    (index, json!({"id":id, "price":price.max(0)}))
                })
                .collect();
            json!(rows)
        };
        let discount = i64::from(self.band_id == "band_logos");
        self.store["charGoods"] = goods(
            &chars,
            number(level, "chessCount"),
            &content.activity["charChessDataDict"],
            -discount,
            &mut rng,
        );
        self.store["trapGoods"] = goods(
            &items,
            number(level, "itemCount"),
            &content.activity["trapChessDataDict"],
            discount,
            &mut rng,
        );
        Ok(())
    }
}

fn shop_level<'a>(content: &'a Catalog, mode: &str, level: i64) -> Result<&'a Value, RuleError> {
    content.activity["shopLevelDataDict"][mode]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["shopLevel"].as_i64() == Some(level))
        .ok_or_else(|| RuleError::internal("卫戍补给等级配置无效"))
}

fn upgrade_price(content: &Catalog, mode: &str, level: i64) -> i64 {
    shop_level(content, mode, level + 1).map_or(0, |row| number(row, "initialUpgradePrice"))
}

pub(super) fn command(
    state: &mut PlayerState,
    package: &Package,
    content: &Catalog,
    now: i64,
    action: &str,
    args: &Value,
    battle_id: &str,
) -> Result<Value, RuleError> {
    let mut run = Run::read(state)?.ok_or_else(|| RuleError::bad_request("没有进行中的卫戍模拟"))?;
    let login_time = dtnext_rules_core::report::login_time_of(state);
    let result = match action {
        "battleStart" => {
            let pending = run.pending.get_or_insert_with(|| PendingBattle {
                id: battle_id.to_owned(),
                login_time,
                start_ts: now,
            });
            json!({"result":0,"battleId":pending.id})
        }
        "battleFinish" => {
            let pending = run
                .pending
                .as_ref()
                .ok_or_else(|| RuleError::bad_request("卫戍战斗尚未开始"))?;
            let report = decrypt(text(args, "data"), pending, login_time, now)?;
            if !valid_signature(&args["battleData"]["isCheat"], &pending.id)
                || report
                    .get("stageId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id != run.stage_id)
            {
                return Err(RuleError::bad_request("卫戍战斗战报不匹配"));
            }
            json!({"result":0,"apFailReturn":0,"itemReturn":[],"rewards":[],"unusualRewards":[],
                "overrideRewards":[],"additionalRewards":[],"diamondMaterialRewards":[],"furnitureRewards":[]})
        }
        "roundBattleStart" => run.start_round_battle(content, now, args)?,
        "roundBattleFinish" => run.finish_round_battle(content, package, login_time, now, args)?,
        "chooseTalent" | "buy" | "sale" | "freezeStore" | "refreshStore" | "updateStore"
        | "wearEquipment" | "useSpell" => {
            let mut response = run.operate(content, package, now, action, args)?;
            run.grant_spend_reward(content, package, &mut response)?;
            response
        }
        _ => return Err(RuleError::bad_request("未知的卫戍协议命令")),
    };
    run.write(state, content)?;
    Ok(result)
}

fn decrypt(
    data: &str,
    pending: &PendingBattle,
    login_time: i64,
    now: i64,
) -> Result<Value, RuleError> {
    if now < pending.start_ts || data.is_empty() {
        return Err(RuleError::bad_request("卫戍战报时间无效"));
    }
    let report = dtnext_rules_core::report::decrypt_battle_data(data, login_time)
        .or_else(|error| {
            if login_time == pending.login_time {
                return Err(error);
            }
            dtnext_rules_core::report::decrypt_battle_data(data, pending.login_time)
        })
        .map_err(|_| RuleError::bad_request("卫戍战报解密失败"))?;
    if report["battleId"] != pending.id {
        return Err(RuleError::bad_request("卫戍战报凭证不匹配"));
    }
    Ok(report)
}

fn valid_signature(signature: &Value, id: &str) -> bool {
    let shifted: Vec<_> = id.bytes().map(|byte| byte.wrapping_add(7)).collect();
    signature
        .as_str()
        .is_some_and(|signature| signature == STANDARD.encode(shifted))
}

fn report_digest(report: &Value) -> u64 {
    let mut hasher = DefaultHasher::new();
    report.hash(&mut hasher);
    hasher.finish()
}

impl Run {
    fn start_round_battle(
        &mut self,
        content: &Catalog,
        now: i64,
        args: &Value,
    ) -> Result<Value, RuleError> {
        let battle_id = self
            .pending
            .as_ref()
            .ok_or_else(|| RuleError::bad_request("卫戍战斗尚未开始"))?
            .id
            .clone();
        if self.round_started_ts.is_some() {
            return Ok(json!({"result":0,"battleId":battle_id,"message":{}}));
        }
        if self.phase != SHOP || !self.table["recruitCard"].is_null() {
            return Err(RuleError::bad_request("当前阶段不能开始卫戍回合"));
        }
        self.update_board(args.get("gameInfo"))?;
        let raw = args["dispatchCharChess"]
            .as_array()
            .ok_or_else(|| RuleError::bad_request("缺少卫戍上场阵容"))?;
        let mut dispatch = Vec::with_capacity(raw.len());
        let max = number(content.constants(), "maxChessCnt")
            - number(content.constants(), "maxDeckCnt")
            + number(&self.buff, "slotAdd");
        if raw.len() as i64 > max {
            return Err(RuleError::bad_request("卫戍上场干员超出限制"));
        }
        for row in raw {
            let inst = row.as_i64().ok_or_else(|| RuleError::bad_request("无效的卫戍上场干员"))?;
            if dispatch.contains(&inst) || !self.chars().iter().any(|row| row["instId"] == inst) {
                return Err(RuleError::bad_request("无效的卫戍上场干员"));
            }
            dispatch.push(inst);
        }
        self.dispatch = dispatch;
        *self.encounters.entry(self.force().to_owned()).or_default() += 1;
        self.store["coin"] = json!(0);
        if self.store["isForzen"] != true {
            self.store["charGoods"] = json!({});
            self.store["trapGoods"] = json!({});
        }
        self.phase = BATTLE;
        self.round_started_ts = Some(now);
        Ok(json!({"result":0,"battleId":battle_id,"message":{}}))
    }

    fn finish_round_battle(
        &mut self,
        content: &Catalog,
        package: &Package,
        login_time: i64,
        now: i64,
        args: &Value,
    ) -> Result<Value, RuleError> {
        let data = super::required_text(args, "data")?;
        let pending = self
            .pending
            .as_ref()
            .ok_or_else(|| RuleError::bad_request("卫戍战斗尚未开始"))?;
        let report = decrypt(data, pending, login_time, now)?;
        if !valid_signature(&report["battleData"]["isCheat"], &pending.id) {
            return Err(RuleError::bad_request("卫戍回合战报签名不匹配"));
        }
        let digest = report_digest(&report);
        if let Some(receipt) = &self.last_finish {
            if receipt.digest == digest {
                return Ok(receipt.response.clone());
            }
        }
        if self.finished_reports.contains(&digest) {
            return Err(RuleError::bad_request("卫戍回合战报已使用"));
        }
        if self.phase != BATTLE || self.round_started_ts.is_none_or(|start| now < start) {
            return Err(RuleError::bad_request("卫戍回合已经结束"));
        }
        if report["interrupt"] != 0
            || report["giveUp"] != 0
            || !matches!(report["completeState"].as_i64(), Some(1 | 3))
        {
            return Err(RuleError::bad_request("卫戍回合战斗未完成"));
        }
        // 2.4.01 以对局的生命值加护盾初始化战场生命值，战报记录战场剩余值。
        let starting_life = self.hp + self.shield;
        let left = &report["battleData"]["stats"]["leftHp"];
        let left = left
            .as_i64()
            .or_else(|| left.as_str()?.parse::<i64>().ok())
            .filter(|left| (0..=starting_life).contains(left))
            .ok_or_else(|| RuleError::bad_request("卫戍回合战报剩余生命无效"))?;
        let lost = starting_life - left;
        let kills = report["validKillCnt"]
            .as_i64()
            .filter(|count| (0..=10000).contains(count))
            .ok_or_else(|| RuleError::bad_request("卫戍回合战报击倒数无效"))?;
        let kill_reward = self.record_kills(content, kills);
        let lost_shield = lost.min(self.shield);
        let remaining = self.shield - lost;
        let bonus_round = self.round == number(content.constants(), "bonusRound");
        let lost_hp = if bonus_round {
            0
        } else {
            (-remaining)
                .clamp(0, number(content.constants(), "costPlayerHpLimit"))
                .min(self.hp)
        };
        self.hp -= lost_hp;
        let force_id = self.force().to_owned();
        let deployed = self.deployed_stats(content, package);
        self.deployed = deployed;
        let mut result = if remaining > 0 {
            2
        } else {
            i64::from(lost_hp == 0)
        };
        let mut damage = 0;
        if remaining > 0 && !bonus_round {
            let pursue = self.forces.values().any(|force| force.hp == 0);
            let additional = i64::from(pursue) + i64::from(self.band_id == "band_glady");
            let power: i64 = self
                .chars()
                .iter()
                .filter(|row| self.dispatch.contains(&number(row, "instId")))
                .map(|row| number(row, "damage") + additional)
                .sum();
            let force = self
                .forces
                .get_mut(&force_id)
                .ok_or_else(|| RuleError::internal("卫戍进攻方不存在"))?;
            damage =
                (remaining * number(content.constants(), "shieldToDmgScale") + power).min(force.hp);
            force.hp -= damage;
            if force.hp == 0 && !pursue {
                self.add_talent("aceffect_moneyreward", now);
            }
        }
        self.round_started_ts = None;
        self.shield = remaining.max(0);
        let mut message = json!({});
        if self.cleared() || self.hp == 0 {
            self.phase = TO_SETTLE;
        } else {
            if let Some((index, _)) = self
                .force_order
                .iter()
                .enumerate()
                .find(|(index, id)| *index != self.force_index && self.forces[*id].hp > 0)
            {
                self.force_index = index;
            }
            self.round += 1;
            self.begin_round(content, now)?;
            self.start_round_rewards(content, package, result == 2, &mut message)?;
            self.credit(kill_reward);
            if bonus_round && lost_shield == 0 {
                self.credit(3);
                result = 2;
            }
        }
        let response = json!({"result":0,"roundCompleteState":result,
            "ourSide":{"lostHp":lost_hp,"lostShield":lost_shield,"leftShield":remaining.max(0)},
            "enemySide":{"lostHp":damage,"forceId":force_id},"message":message});
        self.finished_reports.insert(digest);
        self.last_finish = Some(Receipt {
            digest,
            response: response.clone(),
        });
        Ok(response)
    }

    fn deployed_stats(&self, content: &Catalog, package: &Package) -> BTreeMap<String, i64> {
        let mut tags = BTreeMap::new();
        for row in self
            .chars()
            .iter()
            .filter(|row| self.dispatch.contains(&number(row, "instId")))
        {
            let (profession, faction) = self.char_tags(content, package, text(row, "chessId"));
            for tag in [profession, faction] {
                if !tag.is_empty() {
                    *tags.entry(tag).or_default() += 1;
                }
            }
        }
        tags
    }
}

pub(super) fn settle(
    state: &mut PlayerState,
    package: &Package,
    content: &Catalog,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let quit = args["quiteBattle"]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request("缺少卫戍结算类型"))?;
    if !(0..=1).contains(&quit) {
        return Err(RuleError::bad_request("无效的卫戍结算类型"));
    }
    let Some(run) = Run::read(state)? else {
        if let Some(mut receipt) = state.get(&receipt_path()) {
            receipt["pushMessage"] = json!([]);
            return Ok(receipt);
        }
        return Err(RuleError::bad_request("没有待结算的卫戍模拟"));
    };
    if run.phase != TO_SETTLE && quit == 0 && content.playing(package, now) {
        return Err(RuleError::bad_request("卫戍模拟尚未结束"));
    }
    let complete = if run.cleared() {
        1
    } else if run.hp == 0 && run.phase == TO_SETTLE {
        0
    } else {
        2
    };
    let progress = if run.band_id.is_empty() {
        progression::ProgressDelta::default()
    } else {
        let defeated = run.forces.values().filter(|force| force.hp == 0).count() as i64;
        let damage = run
            .forces
            .values()
            .map(|force| force.initial_hp - force.hp)
            .sum();
        progression::settle(
            state,
            package,
            now,
            &progression::Outcome {
                mode: &run.mode,
                round: run.round,
                damage,
                defeated,
                cleared: complete == 1,
                acquired: &run.acquired,
                deployed: &run.deployed,
                promotions: run.promotions,
            },
        )?
    };
    let enemy_side: BTreeMap<_,_> = run.force_order.iter().map(|id| {
        (id, json!({"forceId":id,"leftHp":run.forces[id].hp,"encounter":run.encounters.get(id).copied().unwrap_or(0)}))
    }).collect();
    let mut chars = Vec::new();
    let mut equips = Vec::new();
    for row in run
        .chars()
        .iter()
        .filter(|row| run.dispatch.contains(&number(row, "instId")))
    {
        chars.push(row["chessId"].clone());
        equips.extend(
            row["equip"]
                .as_object()
                .into_iter()
                .flat_map(|rows| rows.values())
                .map(|equip| equip["chessId"].clone()),
        );
    }
    let reward = if progress.points > 0 {
        json!({"id":content.constants()["milestoneId"],"type":"ACTIVITY_ITEM","count":progress.points})
    } else {
        Value::Null
    };
    let mut result = json!({
        "completeState":complete,"modeId":run.mode,"startAt":run.start_ts,"finishAt":now,"rounds":run.round,
        "ourSide":{"bandId":run.band_id,"leftHp":run.hp},"enemySide":enemy_side,
        "unlockBand":progress.unlocked_bands,"onStageChars":chars,"onStageEquips":equips,
        "normal":{"normalMilestone":progress.damage_bonus,"extraMilestone":progress.defeated_bonus,
            "dailyProcessAdd":progress.daily_process_add,"reward":reward}
    });
    state.remove_value(&run_path())?;
    state.set_value(&game_path(), Value::Null)?;
    state.set_value(&receipt_path(), result.clone())?;
    if !progress.medals.is_empty() {
        result["pushMessage"] =
            json!([{"path":"medalFinish","payload":{"idList":progress.medals}}]);
    }
    Ok(result)
}
