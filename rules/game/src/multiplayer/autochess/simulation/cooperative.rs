mod battle;
mod beacon;
mod diagnostics;
mod help;
mod lobby;
mod preparation;
mod results;
mod socket;
mod view;

use view::observation;

use super::super::titles;
use super::*;
use std::collections::VecDeque;

// 版本字符串只提示兼容性，不能证明身份。旧客户端可能省略，未知版本不能标为已验证。
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseHint {
    client: Option<String>,
    assets: Option<String>,
}

impl ReleaseHint {
    pub fn new(client: Option<&str>, assets: Option<&str>) -> Option<Self> {
        let version = |s: &str| {
            s.len() <= 80
                && s.bytes().next().is_some_and(|b| b.is_ascii_digit())
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_'))
        };
        let client = client.filter(|s| version(s)).map(str::to_owned);
        let assets = assets.filter(|s| version(s)).map(str::to_owned);
        (client.is_some() || assets.is_some()).then_some(Self { client, assets })
    }

    fn read(row: &Value) -> Option<Self> {
        Self::new(row["client"].as_str(), row["assets"].as_str())
    }

    fn conflicts(&self, expected: &Self) -> impl Iterator<Item = &'static str> {
        let mismatch = |actual: &Option<String>, expected: &Option<String>| {
            actual
                .as_ref()
                .zip(expected.as_ref())
                .is_some_and(|(a, b)| a != b)
        };
        [
            mismatch(&self.client, &expected.client).then_some("游戏版本"),
            mismatch(&self.assets, &expected.assets).then_some("活动资源"),
        ]
        .into_iter()
        .flatten()
    }
}

const MAX_SEATS: usize = 4;
const CHAT_HISTORY_LIMIT: usize = 32;
const MIN_SEATS: usize = 2;
const BUILDING_TTL_SECONDS: i64 = 15 * 60;
const FINISHED_TTL_SECONDS: i64 = 24 * 60 * 60;
// 规程公开规则未给出连续挂机的确切回合数，本服按三个完整休整期判定。
const IDLE_ROUNDS: u8 = 3;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum RoomPhase {
    Building,
    Matching,
    Briefing,
    Strategy,
    Diy,
    Loading,
    SpecialPreparation,
    Preparation,
    Battle,
    HelpBattle,
    Finished,
}

impl RoomPhase {
    fn is_lobby(self) -> bool {
        matches!(
            self,
            Self::Building | Self::Matching | Self::Briefing | Self::Strategy | Self::Diy
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    seed: u64,
    owner_uid: String,
    phase: RoomPhase,
    deadline: i64,
    auto_match: bool,
    match_range: u8,
    match_open: bool,
    revision: u64,
    strategy_cursor: usize,
    seats: Vec<Seat>,
    boss: Option<BossSimulation>,
    help: Option<HelpRound>,
    #[serde(default)]
    pending_protection: BTreeMap<usize, i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_beacon_gifts: Vec<BeaconGift>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    delivered_beacon_gifts: Vec<BeaconGift>,
    #[serde(default)]
    special_queue: Option<SpecialPreparation>,
    disbanded: bool,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    chats: VecDeque<Chat>,
    first_leave: Option<String>,
    #[serde(default)]
    matched: bool,
    #[serde(default)]
    combat_limits: BTreeMap<u8, i64>,
    #[serde(default)]
    boss_started_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BeaconGift {
    sender: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recipient: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<BeaconSelection>,
    source_item: i32,
    due_round: u8,
    code: i16,
    chess_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BeaconSelection {
    bond: BeaconBonds,
    seats: Vec<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum BeaconBonds {
    Single(String),
    Any(Vec<String>),
}

#[derive(Serialize, Deserialize)]
struct Seat {
    run: Run,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release_hint: Option<ReleaseHint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    search_range: Option<i64>,
    #[serde(default)]
    joined_by_search: bool,
    ready: bool,
    report: Option<RoundReport>,
    // 随席位保留两类最后一次受理的战报，跨相位重传不依赖已清空的战场数据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_self_report: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_help_report: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reconnect_checkpoint: Option<ReconnectCheckpoint>,
    #[serde(default)]
    waiting_after_self_report: bool,
    settled: bool,
    trophy: i64,
    passed_strategy: bool,
    earns_rewards: bool,
    #[serde(default)]
    operated: bool,
    #[serde(default)]
    idle_rounds: u8,
    #[serde(default)]
    idle_exit: bool,
    #[serde(default)]
    diy_origin: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title_history: Option<TitleHistory>,
}

#[derive(Serialize, Deserialize, Default)]
struct TitleHistory {
    boss_damage: u64,
    lp_lost: u64,
    #[serde(default)]
    regulation: RegulationTitleHistory,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct RegulationTitleHistory {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    protection_by_seat: BTreeMap<usize, i64>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    lifesavers: BTreeSet<usize>,
    help_kills: u64,
    funds_lost: u64,
    boss_max_hp: u64,
    selected_bounties: BTreeSet<i32>,
}

#[derive(Serialize, Deserialize)]
struct ReconnectCheckpoint {
    economy: Economy,
    effects: EffectState,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RoundReport {
    escaped: Vec<i32>,
    #[serde(default)]
    tokens: Vec<i32>,
    characters: Vec<Value>,
    #[serde(default)]
    scene_lost: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HelpRound {
    defenders: Vec<usize>,
    enemies: Vec<HelpEnemy>,
    reports: BTreeMap<usize, Vec<i32>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    scene_lost: BTreeSet<usize>,
    #[serde(default)]
    kill_totals: BTreeMap<usize, BTreeMap<usize, u64>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    bounty_kills: BTreeMap<usize, BTreeMap<i32, usize>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HelpEnemy {
    owner_index: usize,
    enemy_id: String,
    instance_id: i32,
    token: bool,
    special: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Chat {
    revision: u64,
    uid: String,
    group: String,
    emoji: String,
}

impl Seat {
    fn new(run: Run, ready: bool, trophy: i64) -> Self {
        Self {
            run,
            release_hint: None,
            search_range: None,
            joined_by_search: false,
            ready,
            trophy,
            report: None,
            last_self_report: None,
            last_help_report: None,
            reconnect_checkpoint: None,
            waiting_after_self_report: false,
            settled: false,
            passed_strategy: false,
            earns_rewards: true,
            operated: false,
            idle_rounds: 0,
            idle_exit: false,
            diy_origin: None,
            title_history: Some(TitleHistory::default()),
        }
    }

    fn alive(&self) -> bool {
        self.run.phase != Phase::Finished
    }

    fn complete_special(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        slot: Option<u8>,
        now: i64,
    ) -> RuleResult {
        let previous_count = self.run.bounties.len();
        complete_special(&mut self.run, data, season, slot, now)?;
        if let (Some(_), Some(history), Some(bounty)) = (
            slot,
            &mut self.title_history,
            self.run.bounties.get(previous_count),
        ) {
            history
                .regulation
                .selected_bounties
                .insert(bounty.effect_instance_id);
        }
        Ok(())
    }
}

pub fn multi_mode(
    data: &AutoChessData,
    package: &Package,
    activity: &str,
    mode: &str,
    now: i64,
) -> bool {
    season::active_version(data, now).is_ok_and(|(active, version)| {
        active == activity
            && data.season(active, version).is_some_and(|season| {
                enum_is(
                    package,
                    &season["modeDataDict"][mode]["modeType"],
                    super::super::data::MODE_TYPE_ENUM,
                    "MULTI",
                )
            })
    })
}

fn active_seats(seats: &[Seat]) -> impl Iterator<Item = (usize, &Seat)> {
    seats.iter().enumerate().filter(|(_, seat)| seat.alive())
}

fn teammates(seats: &[Seat], index: usize) -> impl Iterator<Item = (usize, &Seat)> {
    active_seats(seats).filter(move |&(other, _)| other != index)
}

impl Room {
    fn active_round(&self) -> Option<u8> {
        active_seats(&self.seats)
            .next()
            .map(|(_, seat)| seat.run.round)
    }

    fn refresh_character_stock(seats: &mut [Seat], index: usize, season: &Value) {
        if !seats[index].run.is_regulation() {
            return;
        }
        let mut counts = BTreeMap::new();
        for (_, seat) in teammates(seats, index) {
            seat.run.economy.count_characters(season, &mut counts);
        }
        // 自选槽位标识在各席复用，不能据此合并玩家各自带入的干员。
        counts.retain(|id, _| season["diyChessDict"][id].is_null());
        seats[index].run.economy.set_other_character_copies(counts);
    }

    fn refresh_equipment_stock(seats: &mut [Seat], index: usize) {
        if !seats[index].run.is_regulation() {
            return;
        }
        let mut used = EquipmentStock::default();
        for (_, seat) in teammates(seats, index) {
            seat.run.count_equipment_stock(&mut used);
        }
        seats[index].run.refresh_equipment_stock(used);
    }

    fn template(&self) -> &Run {
        &self.seats[0].run
    }

    pub fn id(&self) -> &str {
        &self.template().team_id
    }

    pub fn activity(&self) -> &str {
        &self.template().activity_id
    }

    pub fn can_invite(&self) -> bool {
        self.phase == RoomPhase::Building && self.seats.len() < MAX_SEATS
    }

    fn minimum_seats(&self) -> usize {
        if self.activity() == "act1autochess" {
            MAX_SEATS
        } else {
            MIN_SEATS
        }
    }

    pub fn mode(&self) -> &str {
        &self.template().mode_id
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_disbanded(&self) -> bool {
        self.disbanded
    }

    pub fn all_settled(&self) -> bool {
        self.seats.iter().all(|seat| seat.settled)
    }

    pub fn member_ids(&self) -> impl Iterator<Item = &str> {
        self.seats.iter().map(|seat| seat.run.uid.as_str())
    }

    pub fn active_member_ids(&self) -> impl Iterator<Item = &str> {
        self.seats
            .iter()
            .filter(|seat| !seat.settled)
            .map(|seat| seat.run.uid.as_str())
    }

    pub fn scene_id(&self) -> &str {
        &self.template().scene_id
    }

    pub fn release_stale_lobby(&mut self, data: &AutoChessData, now: i64) -> bool {
        !self.disbanded
            && self.phase.is_lobby()
            && super::super::data::is_legacy_activity(self.activity()) == data.is_legacy()
            && (self.template().season(data).is_err()
                || data.active_version(now)
                    != Some((self.activity(), self.template().version_id.as_str())))
            && self.admin_close(true, now)
    }

    pub fn saved_boss_step(&self) -> Option<i32> {
        self.active_boss_round()?;
        self.boss.as_ref().map(BossSimulation::last_saved_step)
    }

    pub fn active_boss_round(&self) -> Option<u8> {
        (self.phase == RoomPhase::Battle && self.boss.is_some())
            .then(|| self.active_round())
            .flatten()
    }

    /// 仅允许同一场已完结的领袖战核对回执；计时、补帧仍只对进行中的战斗生效。
    pub fn finished_boss_round(&self) -> Option<u8> {
        let boss = self.boss.as_ref().filter(|boss| boss.finished())?;
        self.seats
            .iter()
            .map(|seat| finished_boss_round(boss, &seat.run))
            .max()
    }

    pub fn chats_after(&self, revision: u64) -> Option<Value> {
        if self.chats.back()?.revision <= revision {
            return None;
        }
        Some(json!(self
            .chats
            .iter()
            .filter(|chat| chat.revision > revision)
            .collect::<Vec<_>>()))
    }

    pub fn boss_frame(
        &mut self,
        data: &AutoChessData,
        uid: &str,
        args: &Value,
        sequence: i32,
        now: i64,
    ) -> RuleResult<Value> {
        let time = RunTime::socket(args, now);
        self.template().season(data)?;
        let seat = self.index(uid)?;
        RuleError::reject_if(self.token_scope(seat, args)?, "队伍票据不能读取领袖步进")?;
        let boss = self.boss.as_mut().or_internal("卫戍协议领袖步进尚未开始")?;
        // 先结算当前帧，再向首个读取席位公开。较慢的席位只读取已记录的结果。
        let advanced = sequence >= boss.last_saved_step() && boss.timeout(sequence)?;
        if boss.finished() {
            self.finish_boss(data, time)?;
            self.changed();
            return Ok(self.view_observing(seat, false, data, observation(args)));
        }
        let actions = boss.frame_for(sequence, seat as u8);
        let last_saved_step = boss.last_saved_step();
        let players: Vec<_> = self
            .seats
            .iter()
            .enumerate()
            .map(|(i, seat)| {
                json!({
                    "bossDamage": boss.damage_by_seat(i as u8).min(i32::MAX as u64),
                    "finished": !seat.alive(),
                })
            })
            .collect();
        if advanced {
            self.changed();
        }
        let observer = observation(args);
        if args["catchUp"] == true || self.resolve_observer(seat, observer) != observer {
            return Ok(self.view_observing(seat, false, data, observer));
        }
        Ok(json!({
            "bossFrame":true, "actions":actions, "lastSavedStep":last_saved_step, "players":players,
        }))
    }

    fn index(&self, uid: &str) -> RuleResult<usize> {
        self.seats
            .iter()
            .position(|seat| seat.run.uid == uid)
            .or_bad_request("玩家不在该卫戍协议队伍")
    }

    fn changed(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// 好友邀请只消费是否在局内和本阶段截止，不读取队伍或场景票据。
    pub fn public_battle_expire(&self, uid: &str, now: i64) -> Option<i64> {
        if self.disbanded || self.phase.is_lobby() || self.phase == RoomPhase::Finished {
            return None;
        }
        let expire = match (&self.boss, self.phase) {
            (Some(boss), RoomPhase::Battle) if !boss.finished() => boss
                .expires_at(self.boss_started_at)
                .unwrap_or_else(|| now.saturating_add(1)),
            _ => self.deadline,
        };
        self.seats
            .iter()
            .any(|seat| seat.run.uid == uid && !seat.settled && seat.alive())
            .then_some(expire)
            .filter(|&end| end > now)
    }

    pub fn summary(&self, uid: &str) -> RuleResult<Value> {
        let seat = &self.seats[self.index(uid)?];
        Ok(if self.phase.is_lobby() || seat.settled {
            empty_battle(self.activity())
        } else {
            seat.run.battle_info()
        })
    }

    pub fn set_address(&mut self, uid: &str, address: &str) -> RuleResult {
        let index = self.index(uid)?;
        if !address.is_empty() && self.seats[index].run.address != address {
            self.seats[index].run.address = address.to_owned();
            self.changed();
        }
        Ok(())
    }

    pub fn scene(
        &mut self,
        data: &AutoChessData,
        uid: &str,
        wanted: &str,
        address: &str,
    ) -> RuleResult<Value> {
        let index = self.index(uid)?;
        let seat = &self.seats[index];
        if self.phase.is_lobby()
            || seat.run.scene_id != wanted
            || seat.settled
            || seat.run.season(data).is_err()
        {
            return Ok(json!({"result": 6, "sceneId": "", "address": "", "token": ""}));
        }
        self.set_address(uid, address)?;
        let mut value = self.seats[index].run.scene_info();
        value["result"] = json!(0);
        Ok(value)
    }

    fn token_scope(&self, index: usize, args: &Value) -> RuleResult<bool> {
        let run = &self.seats[index].run;
        let id = text(args, "serverId");
        let token = text(args, "serverToken");
        if run.team_id == id && run.team_token == token {
            Ok(true)
        } else if !self.phase.is_lobby() && run.scene_id == id && run.scene_token == token {
            Ok(false)
        } else {
            Err(RuleError::bad_request("卫戍协议票据无效"))
        }
    }

    pub fn sync(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        now: i64,
        business_now: i64,
    ) -> RuleResult {
        let time = RunTime {
            phase: now,
            business: business_now,
        };
        self.template().season(data)?;
        if self.disbanded || now < self.deadline || self.deadline == 0 {
            return Ok(());
        }
        match self.phase {
            RoomPhase::Building => self.disbanded = true,
            RoomPhase::Matching if self.seats.len() >= self.minimum_seats() => {
                if self.preflight(package, data).is_err() {
                    // 版本冲突时也须允许离开，避免超时重试持续锁住房间。
                    if self.auto_match {
                        self.disbanded = true;
                    } else {
                        self.to_building(now);
                    }
                } else {
                    self.start_briefing(package, data, time)?;
                }
            }
            RoomPhase::Matching if self.auto_match => self.disbanded = true,
            RoomPhase::Matching => self.to_building(now),
            RoomPhase::Briefing => self.start_strategy(package, data, now)?,
            RoomPhase::Strategy => self.choose_strategy(package, data, now, "")?,
            RoomPhase::Diy => self.start_loading(data, now)?,
            RoomPhase::Loading => self.expire_loading(data, time)?,
            RoomPhase::SpecialPreparation => {
                if self.special_queue.is_some() {
                    self.pick_special(data, None, None, now)?;
                } else {
                    self.finish_special_preparation(data, now)?;
                }
            }
            RoomPhase::Preparation => self.start_battle(data, time)?,
            RoomPhase::Battle if self.boss.is_none() => self.end_self_battle(data, time)?,
            RoomPhase::HelpBattle => self.end_help(data, time)?,
            _ => return Ok(()),
        }
        self.changed();
        Ok(())
    }

    fn finalize(&mut self, now: i64) {
        self.phase = RoomPhase::Finished;
        self.deadline = now.saturating_add(FINISHED_TTL_SECONDS);
    }
}
