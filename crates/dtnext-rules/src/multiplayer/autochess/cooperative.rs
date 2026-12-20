use super::*;
use super::super::titles;
use std::collections::VecDeque;

/// Observed release strings are compatibility hints, not identity or credentials.
/// Old clients need not send either value. Unknown never means "verified".
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseHint {
    client: Option<String>,
    assets: Option<String>,
}

impl ReleaseHint {
    pub fn new(client: Option<&str>, assets: Option<&str>) -> Option<Self> {
        let version = |s: &str| {
            !s.is_empty() && s.len() <= 80 && s.bytes().next().is_some_and(|b| b.is_ascii_digit())
                && s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_'))
        };
        let client = client.filter(|s| version(s)).map(str::to_owned);
        let assets = assets.filter(|s| version(s)).map(str::to_owned);
        (client.is_some() || assets.is_some()).then_some(Self { client, assets })
    }

    fn read(row: &Value) -> Option<Self> {
        Self::new(row["client"].as_str(), row["assets"].as_str())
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

/// Static labels only, even if the validator later returns a dynamic message.
fn finish_report_rejection_stage(error: &RuleError) -> &'static str {
    match error.message() {
        "卫戍协议战斗尚未开始" => "not_started",
        "卫戍协议战报解密失败" => "decode",
        "卫戍协议战报校验失败" => "validation",
        _ => "unknown",
    }
}

#[cfg(test)]
#[test]
fn cooperative_finish_diagnostic_uses_only_static_labels() {
    for (message, label) in [
        ("卫戍协议战斗尚未开始", "not_started"),
        ("卫戍协议战报解密失败", "decode"),
        ("卫戍协议战报校验失败", "validation"),
        ("untrusted diagnostic detail", "unknown"),
    ] {
        let error = RuleError::bad_request(message);
        assert_eq!(finish_report_rejection_stage(&error), label);
        assert_eq!(error.message(), message);
        assert_eq!(error.status(), 400);
    }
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
    bond: String,
    seats: Vec<usize>,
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

    fn complete_special(&mut self, data: &AutoChessData, season: &Value, slot: Option<u8>, now: i64) -> Result<(), RuleError> {
        let previous_count = self.run.bounties.len();
        complete_special(&mut self.run, data, season, slot, now)?;
        if let (Some(_), Some(history), Some(bounty)) = (
            slot,
            &mut self.title_history,
            self.run.bounties.get(previous_count),
        ) {
            history.regulation.selected_bounties.insert(bounty.effect_instance_id);
        }
        Ok(())
    }

    fn title_candidate(&self) -> Option<titles::Candidate> {
        let history = self.eligible_title_history()?;
        let counters = self.run.economy.title_counters()?;
        Some(titles::Candidate {
            boss_damage: history.boss_damage,
            active_layers: u64::try_from(super::super::effects::active_bond_layers(&self.run.economy))
                .unwrap_or(0),
            lp_lost: history.lp_lost,
            promotions: counters.character_promotions,
            equipment_uses: counters.equipment_uses,
            funds_spent: counters.funds_spent,
            cleared: self.run.game_code == 3,
        })
    }

    fn eligible_title_history(&self) -> Option<&TitleHistory> {
        self.title_history.as_ref().filter(|_| {
            self.earns_rewards && self.run.pass_round > 0 && matches!(self.run.game_code, 2 | 3)
        })
    }

    fn regulation_title_candidate(&self, season: &Value) -> Option<titles::RegulationCandidate> {
        let history = self.eligible_title_history()?;
        let economy = &self.run.economy;
        let counters = economy.title_counters()?;
        let layers: Vec<_> = economy
            .bonds
            .values()
            .filter(|bond| bond.is_active)
            .map(|bond| bond.stack_persist_cnt.saturating_add(bond.stack_tmp_cnt))
            .collect();
        let balanced_bonds = layers.len() >= 8
            && matches!(
                (layers.iter().min(), layers.iter().max()),
                (Some(min), Some(max)) if max.saturating_sub(*min) <= 20
            );
        let equipped_elite_items = economy
            .characters
            .values()
            .flat_map(|unit| &unit.equip_inst_ids)
            .filter_map(|id| economy.equipment.get(id))
            .filter(|item| season["trapChessDataDict"][&item.chess_id]["isGolden"] == true)
            .count();
        let elite_lineup: BTreeSet<_> = economy
            .characters
            .values()
            .filter(|unit| {
                season["charChessDataDict"][&unit.chess_id]["isGolden"] == true
                    && economy
                        .positions
                        .get(&unit.inst_id)
                        .is_some_and(|position| {
                            economy.board_cells.battlefield.contains(&position.position)
                        })
            })
            .map(|unit| unit.chess_id.as_str())
            .collect();
        let elite_lineup = elite_lineup.len() >= 3
            && elite_lineup.iter().any(|&id| {
                let normal = season["chessNormalIdLookupDict"][id].as_str().unwrap_or(id);
                int(&season["charShopChessDatas"][normal], "chessLevel") == 1
            });
        Some(titles::RegulationCandidate {
            active_layers: u64::try_from(super::super::effects::active_bond_layers(economy))
                .unwrap_or(0),
            balanced_bonds,
            help_kills: history.regulation.help_kills,
            equipment_obtained: counters.equipment_obtained,
            equipped_elite_items,
            funds_spent: counters.funds_spent,
            funds_lost: history.regulation.funds_lost,
            promotions: counters.character_promotions,
            elite_lineup,
            boss_damage: history.boss_damage,
            boss_max_hp: history.regulation.boss_max_hp,
            lifesavers: history.regulation.lifesavers.clone(),
        })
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

fn admit(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    uid: &str,
    now: i64,
    args: &Value,
    identity: RunIdentity,
    invited: bool,
) -> Result<Seat, RuleError> {
    let activity = text(args, "activityId");
    let mode = text(args, "modeId");
    if !multi_mode(data, package, activity, mode, now) {
        return Err(RuleError::bad_request("当前卫戍协议模式不可联合"));
    }
    season::check_entry(state, activity)?;
    let (active, version) = season::active_version(data, now)?;
    if let Some(run) = Run::read(state, activity)? {
        if !run.stale_lobby(data, version) {
            return Err(RuleError::bad_request("请先结束当前卫戍协议个人模拟"));
        }
        state.remove_value(&Run::path(activity))?;
        clear_team(state, activity)?;
    }
    season::refresh(state, package, data, now)?;
    let content = data
        .season(active, version)
        .ok_or_else(|| RuleError::internal("missing AutoChess season"))?;
    let config = &content["modeDataDict"][mode];
    let entry = state.get(&season::state_path(active, &["mode", mode])).unwrap_or_default();
    if !season::mode_open(data, config, &entry, now) || (!invited && entry["unlock"] != true) {
        return Err(RuleError::bad_request("当前卫戍协议模式不可进入"));
    }
    if state
        .get_i64(&season::state_path(active, &["match", "bannedUntilTs"]))
        .unwrap_or(0)
        > args["phaseNow"].as_i64().unwrap_or(now)
    {
        return Err(RuleError::bad_request("当前处于卫戍协议匹配限制"));
    }
    let trophy = state
        .get_i64(&season::state_path(active, &["trophyNum"]))
        .unwrap_or(0);
    let run = compose_run(
        state,
        package,
        data,
        uid,
        now,
        active,
        version,
        content,
        config,
        args,
        identity,
        true,
    )?;
    let mut seat = Seat::new(run, false, trophy);
    seat.release_hint = ReleaseHint::read(&args["releaseHint"]);
    Ok(seat)
}

fn replaceable_queue(phase: RoomPhase, auto_match: bool, members: usize) -> bool {
    phase == RoomPhase::Matching && auto_match && members == 1
}

impl Room {
    fn refresh_character_stock(seats: &mut [Seat], index: usize, season: &Value) {
        if !super::super::data::is_regulation_version(&seats[index].run.version_id) {
            return;
        }
        let mut counts = BTreeMap::new();
        for (other, seat) in seats.iter().enumerate() {
            if other != index && seat.alive() {
                seat.run.economy.count_characters(season, &mut counts);
            }
        }
        // 自选槽位标识在各席复用，不能据此合并玩家各自带入的干员。
        counts.retain(|id, _| season["diyChessDict"][id].is_null());
        seats[index].run.economy.set_other_character_copies(counts);
    }

    fn refresh_equipment_stock(seats: &mut [Seat], index: usize) {
        if !super::super::data::is_regulation_version(&seats[index].run.version_id) {
            return;
        }
        let mut used = EquipmentStock::default();
        for (other_index, seat) in seats.iter().enumerate() {
            if other_index != index && seat.alive() {
                seat.run.count_equipment_stock(&mut used);
            }
        }
        seats[index].run.refresh_equipment_stock(used);
    }
    pub fn new(
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
        args: &Value,
        identity: RunIdentity,
        auto_match: bool,
    ) -> Result<Self, RuleError> {
        let seed = identity.seed;
        let range = int(args, "matchOpt");
        if !(0..=1).contains(&range) || text(args, "serverAddress").is_empty() {
            return Err(RuleError::bad_request("无效的卫戍协议匹配配置"));
        }
        let mut seat = admit(state, package, data, uid, now, args, identity, false)?;
        seat.ready = true;
        seat.search_range = auto_match.then_some(range);
        let now = args["phaseNow"].as_i64().unwrap_or(now);
        let (phase, deadline) = if auto_match {
            (RoomPhase::Matching, now.saturating_add(match_time(data)))
        } else {
            (
                RoomPhase::Building,
                now.saturating_add(BUILDING_TTL_SECONDS),
            )
        };
        Ok(Self {
            seed,
            owner_uid: uid.to_owned(),
            phase,
            deadline,
            auto_match,
            match_range: range as u8,
            match_open: args["matchFlag"] == true,
            revision: 0,
            strategy_cursor: 0,
            seats: vec![seat],
            boss: None,
            help: None,
            pending_protection: BTreeMap::new(),
            pending_beacon_gifts: Vec::new(),
            delivered_beacon_gifts: Vec::new(),
            special_queue: None,
            disbanded: false,
            chats: VecDeque::new(),
            first_leave: None,
            matched: auto_match,
            combat_limits: BTreeMap::new(),
            boss_started_at: 0,
        })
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
    fn served_release(package: Option<&Package>) -> ReleaseHint {
        package.and_then(|p| p.release.as_ref())
            .and_then(|release| ReleaseHint::new(
                release.client_version.as_deref(), release.res_version.as_deref(),
            ))
            .unwrap_or_default()
    }

    fn expected_release(&self, package: Option<&Package>) -> ReleaseHint {
        let served = Self::served_release(package);
        let hints = || self.seats.iter().filter_map(|s| s.release_hint.as_ref());
        // Agreement between clients is still useful without a full manifest,
        // but must not be reported as verification against the server.
        ReleaseHint {
            client: served.client.or_else(|| hints().find_map(|h| h.client.clone())),
            assets: served.assets.or_else(|| hints().find_map(|h| h.assets.clone())),
        }
    }

    fn seat_issues(&self, seat: &Seat, expected: &ReleaseHint, data: Option<&AutoChessData>) -> Vec<&'static str> {
        let mut issues = Vec::new();
        let run = &seat.run;
        if run.content_hash != self.template().content_hash
            || data.is_some_and(|catalog| catalog.content_hash != run.content_hash) {
            issues.push("内容包");
        }
        if run.activity_id != self.activity() || run.version_id != self.template().version_id
            || data.is_some_and(|catalog| catalog.season(&run.activity_id, &run.version_id).is_none()) {
            issues.push("活动期次");
        }
        if let Some(hint) = &seat.release_hint {
            if hint.client.as_ref().zip(expected.client.as_ref()).is_some_and(|(a, b)| a != b) {
                issues.push("游戏版本");
            }
            if hint.assets.as_ref().zip(expected.assets.as_ref()).is_some_and(|(a, b)| a != b) {
                issues.push("活动资源");
            }
        }
        issues
    }

    fn preflight(&self, package: &Package, data: &AutoChessData) -> Result<(), RuleError> {
        let expected = self.expected_release(Some(package));
        for (i, seat) in self.seats.iter().enumerate() {
            let issues = self.seat_issues(seat, &expected, Some(data));
            if !issues.is_empty() {
                return Err(RuleError::bad_request(format!(
                    "卫戍协议 {} 号位{}不一致，请回到准备阶段核对版本", i + 1, issues.join("、"))));
            }
        }
        Ok(())
    }

    /// The caller already owns this seat. Exclude UIDs, names, tickets, secrets,
    /// scene identifiers, chats and private unit lists from this projection.
    pub fn player_diagnostics(&self, uid: &str, package: Option<&Package>,
                              data: Option<&AutoChessData>, now: i64) -> Option<Value> {
        let own = self.index(uid).ok()?;
        let served = Self::served_release(package);
        let expected = self.expected_release(package);
        let seats = self.seats.iter().enumerate().map(|(i, seat)| {
            let build = seat.release_hint.as_ref();
            json!({
                "number":i + 1, "mine":i == own, "leader":self.owner_uid == seat.run.uid,
                "ready":seat.ready, "settled":seat.settled, "round":seat.run.round,
                "clientObserved":build.is_some_and(|h| h.client.is_some()),
                "assetsObserved":build.is_some_and(|h| h.assets.is_some()),
                "issues":self.seat_issues(seat, &expected, data),
            })
        }).collect::<Vec<_>>();
        let own_run = &self.seats[own].run;
        let season = data.and_then(|d| d.season(self.activity(), &own_run.version_id));
        let mode = season.map(|s| &s["modeDataDict"][self.mode()]);
        let bans = mode.and_then(|m| m["inactiveBondIdList"].as_array())
            .into_iter().flatten().filter_map(Value::as_str).take(64)
            .map(|id| super::super::save_inspection::bond_name(data, id)).collect::<Vec<_>>();
        let team = self.seats.iter().enumerate().filter(|(i, _)| *i != own)
            .map(|(_, s)| s.run.band_id.as_str()).filter(|s| !s.is_empty())
            .map(|id| data.and_then(|d| d.shared["bandDataDict"][id]["bandName"].as_str())
                .unwrap_or(id).to_owned()).collect::<Vec<_>>();
        let disbands = self.phase.is_lobby() && (
            !matches!(self.phase, RoomPhase::Building | RoomPhase::Matching)
                || (self.owner_uid == uid && !self.auto_match) || self.seats.len() == 1
        );
        Some(json!({
            "valid":!self.disbanded && !self.is_expired(now) && !self.seats[own].settled,
            "activity":self.activity(), "version":own_run.version_id, "phase":self.phase,
            "lobby":self.phase.is_lobby(), "disbands":disbands, "hasCatalog":season.is_some(),
            "hasReleaseBaseline":served.client.is_some() && served.assets.is_some(),
            "othersAlive":self.seats.iter().enumerate().any(|(i, s)| i != own && s.alive()),
            "globalBans":bans, "takenBands":team, "seats":seats,
        }))
    }

    pub fn admin_summary(&self, now: i64) -> Value {
        json!({
            "id": self.id(), "activity": self.activity(), "mode": self.mode(),
            "sceneId": self.scene_id(), "owner": self.owner_uid, "phase": self.phase,
            "revision": self.revision, "deadline": self.deadline, "expired": self.is_expired(now),
            "members": self.seats.iter().map(|seat| json!({
                "uid": seat.run.uid, "round": seat.run.round, "settled": seat.settled
            })).collect::<Vec<_>>(),
        })
    }

    /// Operational cancellation, not a settlement. No player state or rewards are written.
    pub fn admin_close(&mut self, allow_active: bool, now: i64) -> bool {
        if !allow_active && !self.is_expired(now)
            && !matches!(self.phase, RoomPhase::Building | RoomPhase::Matching)
        {
            return false;
        }
        self.disbanded = true;
        self.changed();
        true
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
        !self.disbanded && self.phase.is_lobby()
            && super::super::data::is_legacy_activity(self.activity()) == data.is_legacy()
            && (self.template().season(data).is_err()
                || data.active_version(now) != Some((self.activity(), self.template().version_id.as_str())))
            && self.admin_close(true, now)
    }

    pub fn saved_boss_step(&self) -> Option<i32> {
        self.active_boss_round()?;
        self.boss.as_ref().map(BossSimulation::last_saved_step)
    }

    pub fn active_boss_round(&self) -> Option<u8> {
        (self.phase == RoomPhase::Battle && self.boss.is_some())
            .then(|| {
                self.seats
                    .iter()
                    .find(|seat| seat.alive())
                    .map(|seat| seat.run.round)
            })
            .flatten()
    }

    /// 仅允许同一场已完结的领袖战核对回执；计时、补帧仍只对进行中的战斗生效。
    pub fn finished_boss_round(&self) -> Option<u8> {
        let boss = self.boss.as_ref().filter(|boss| boss.finished())?;
        self.seats.iter().map(|seat| finished_boss_round(boss, &seat.run)).max()
    }

    pub fn chats_after(&self, revision: u64) -> Option<Value> {
        if self.chats.back()?.revision <= revision {
            return None;
        }
        Some(json!(self.chats.iter().filter(|chat| chat.revision > revision).collect::<Vec<_>>()))
    }

    pub fn boss_frame(
        &mut self,
        data: &AutoChessData,
        uid: &str,
        args: &Value,
        sequence: i32,
        now: i64,
    ) -> Result<Value, RuleError> {
        let time = RunTime::socket(args, now);
        self.template().season(data)?;
        let seat = self.index(uid)?;
        if self.token_scope(seat, args)? {
            return Err(RuleError::bad_request("队伍票据不能读取领袖步进"));
        }
        let boss = self
            .boss
            .as_mut()
            .ok_or_else(|| RuleError::internal("卫戍协议领袖步进尚未开始"))?;
        // 先结算当前帧，再向首个读取席位公开。较慢的席位只读取已记录的结果。
        let advanced = sequence >= boss.last_saved_step() && boss.timeout(sequence)?;
        if boss.finished() {
            self.finish_boss(data, time)?;
            self.changed();
            return Ok(self.view_observing(seat, false, data, observation(args)));
        }
        let actions = boss.frame_for(sequence, seat as u8);
        let last_saved_step = boss.last_saved_step();
        let players: Vec<_> = self.seats.iter().enumerate().map(|(i, seat)| {
            json!({
                "bossDamage": boss.damage_by_seat(i as u8).min(i32::MAX as u64),
                "finished": !seat.alive(),
            })
        }).collect();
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

    fn index(&self, uid: &str) -> Result<usize, RuleError> {
        self.seats
            .iter()
            .position(|seat| seat.run.uid == uid)
            .ok_or_else(|| RuleError::bad_request("玩家不在该卫戍协议队伍"))
    }

    pub fn is_matchmaking(&self, now: i64) -> bool {
        !self.disbanded
            && self.phase == RoomPhase::Matching
            && now < self.deadline
            && self.seats.len() < MAX_SEATS
    }

    pub fn is_expired(&self, now: i64) -> bool {
        (self.phase == RoomPhase::Building && now >= self.deadline)
            || (self.auto_match
                && self.phase == RoomPhase::Matching
                && now >= self.deadline
                && self.seats.len() < self.minimum_seats())
            || (self.phase == RoomPhase::Finished && now >= self.deadline && self.all_settled())
    }

    pub fn matches(&self, activity: &str, mode: &str, trophy: i64, range: i64, now: i64) -> bool {
        if self.activity() != activity || self.mode() != mode || !self.is_matchmaking(now) {
            return false;
        }
        let regulation = super::super::data::is_regulation_version(&self.template().version_id);
        let level = trophy_level(trophy, regulation);
        self.seats.iter().all(|seat| {
            let option = if seat.run.uid == self.owner_uid {
                Some(i64::from(self.match_range))
            } else {
                seat.search_range
            };
            option.is_none_or(|opt| {
                (opt == 0 && range == 0) || trophy_level(seat.trophy, regulation).abs_diff(level) <= 1
            })
        })
    }

    pub fn player_trophy(state: &mut PlayerState, activity: &str) -> i64 {
        state
            .get_i64(&season::state_path(activity, &["trophyNum"]))
            .unwrap_or(0)
    }

    fn changed(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    pub fn join(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
        mut identity: RunIdentity,
        release_hint: &Value,
        search_range: Option<i64>,
        phase_now: i64,
    ) -> Result<i64, RuleError> {
        let invited = search_range.is_none();
        if !invited {
            // Do not fill the last place in an incompatible matchmaking room.
            // A private invitation may enter the lobby to see which seat needs
            // updating; every path into briefing rechecks all seats.
            let expected = self.expected_release(Some(package));
            if let Some(joining) = ReleaseHint::read(release_hint) {
                if joining.client.as_ref().zip(expected.client.as_ref()).is_some_and(|(a, b)| a != b)
                    || joining.assets.as_ref().zip(expected.assets.as_ref()).is_some_and(|(a, b)| a != b)
                {
                    return Ok(4);
                }
            }
        }
        if let Ok(index) = self.index(uid) {
            return Ok(if self.seats[index].settled { 4 } else { 0 });
        }
        if self.disbanded
            || self.is_expired(phase_now)
            || !matches!(self.phase, RoomPhase::Building | RoomPhase::Matching)
        {
            return Ok(4);
        }
        if self.seats.len() == MAX_SEATS {
            return Ok(5);
        }
        if (self.phase == RoomPhase::Matching && phase_now >= self.deadline)
            || (!invited && !self.is_matchmaking(phase_now))
        {
            return Ok(4);
        }
        let template = self.template();
        let member_seed = identity.seed;
        identity.seed = self.seed;
        identity.team_id = template.team_id.clone();
        identity.scene_id = template.scene_id.clone();
        let args = json!({
            "activityId": template.activity_id, "modeId": template.mode_id,
            "serverAddress": template.address, "matchOpt": self.match_range, "phaseNow": phase_now,
            "releaseHint": release_hint,
        });
        let mut seat = admit(state, package, data, uid, now, &args, identity, invited)?;
        seat.search_range = search_range;
        seat.joined_by_search = search_range.is_some();
        if seat.run.content_hash != template.content_hash
            || seat.run.version_id != template.version_id
        {
            return Ok(4);
        }
        seat.run.stage_seed = template.stage_seed;
        seat.run.hidden_boss_gate = template.hidden_boss_gate;
        seat.run.enemy_types = template.enemy_types.clone();
        seat.run.economy = Economy::new(member_seed, true);
        seat.run.effects = EffectState::new(member_seed as i32);
        seat.ready = self.phase == RoomPhase::Matching;
        self.seats.push(seat);
        if self.phase == RoomPhase::Matching && self.seats.len() == MAX_SEATS {
            self.start_briefing(package, data, RunTime { phase: phase_now, business: now })?;
        }
        self.changed();
        Ok(0)
    }

    pub fn team(&self, uid: &str) -> Result<Value, RuleError> {
        Ok(self.seats[self.index(uid)?].run.team_info())
    }

    pub fn pending_match(&self, uid: &str) -> Result<bool, RuleError> {
        // 自建同盟停止搜寻后，留下的补位者已是正式成员，后续搜寻不再等待领票。
        let seat = &self.seats[self.index(uid)?];
        Ok(self.phase == RoomPhase::Matching && seat.search_range.is_some())
    }

    pub fn match_result(&self, uid: &str) -> Result<Value, RuleError> {
        Ok(json!({"result": 0, "team": if self.pending_match(uid)? { Value::Null } else { self.team(uid)? }}))
    }

    /// 好友邀请只消费是否在局内和本阶段截止，不读取队伍或场景票据。
    pub fn public_battle_expire(&self, uid: &str, now: i64) -> Option<i64> {
        if self.disbanded || self.phase.is_lobby() || self.phase == RoomPhase::Finished {
            return None;
        }
        let expire = match (&self.boss, self.phase) {
            (Some(boss), RoomPhase::Battle) if !boss.finished() => {
                boss.expires_at(self.boss_started_at).unwrap_or_else(|| now.saturating_add(1))
            }
            _ => self.deadline,
        };
        self.seats.iter()
            .any(|seat| seat.run.uid == uid && !seat.settled && seat.alive())
            .then_some(expire).filter(|&end| end > now)
    }

    pub fn summary(&self, uid: &str) -> Result<Value, RuleError> {
        let seat = &self.seats[self.index(uid)?];
        Ok(if self.phase.is_lobby() || seat.settled {
            empty_battle(self.activity())
        } else {
            seat.run.battle_info()
        })
    }

    pub fn set_address(&mut self, uid: &str, address: &str) -> Result<(), RuleError> {
        let index = self.index(uid)?;
        if !address.is_empty() && self.seats[index].run.address != address {
            self.seats[index].run.address = address.to_owned();
            self.changed();
        }
        Ok(())
    }

    pub fn scene(
        &mut self, data: &AutoChessData, uid: &str, wanted: &str, address: &str,
    ) -> Result<Value, RuleError> {
        let index = self.index(uid)?;
        let seat = &self.seats[index];
        if self.phase.is_lobby() || seat.run.scene_id != wanted || seat.settled || seat.run.season(data).is_err() {
            return Ok(json!({"result": 6, "sceneId": "", "address": "", "token": ""}));
        }
        self.set_address(uid, address)?;
        let mut value = self.seats[index].run.scene_info();
        value["result"] = json!(0);
        Ok(value)
    }

    fn token_scope(&self, index: usize, args: &Value) -> Result<bool, RuleError> {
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
    ) -> Result<(), RuleError> {
        let time = RunTime { phase: now, business: business_now };
        self.template().season(data)?;
        if self.disbanded || now < self.deadline || self.deadline == 0 {
            return Ok(());
        }
        match self.phase {
            RoomPhase::Building => self.disbanded = true,
            RoomPhase::Matching if self.seats.len() >= self.minimum_seats() => {
                if self.preflight(package, data).is_err() {
                    // A version conflict must not trap the room in a loop of
                    // expired timeouts where even Leave would be rejected.
                    if self.auto_match { self.disbanded = true; } else { self.to_building(now); }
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

    /// An explicit new mode selection may replace an unmatched solo queue.
    /// Never replace a shared lobby or a battle with this recovery path.
    pub fn can_replace_unmatched_queue(&self, uid: &str) -> bool {
        !self.disbanded && self.owner_uid == uid
            && replaceable_queue(self.phase, self.auto_match, self.seats.len())
    }

    pub fn cancel_queue(&mut self, uid: &str, now: i64) -> Result<bool, RuleError> {
        if !self.pending_match(uid)? {
            return Ok(false);
        }
        if self.auto_match {
            self.remove_lobby_member(uid, now)?;
        } else {
            // 随机补位者取消搜寻时，自建同盟仍继续搜寻。
            let index = self.index(uid)?;
            self.seats.remove(index);
        }
        self.changed();
        Ok(true)
    }

    fn remove_lobby_member(&mut self, uid: &str, now: i64) -> Result<(), RuleError> {
        let index = self.index(uid)?;
        if self.owner_uid == uid && !self.auto_match || self.seats.len() == 1 {
            self.disbanded = true;
        } else {
            self.seats.remove(index);
            if self.owner_uid == uid {
                self.owner_uid = self.seats[0].run.uid.clone();
                if let Some(range) = self.seats[0].search_range {
                    self.match_range = range as u8;
                }
            }
            if !self.auto_match && self.phase == RoomPhase::Matching {
                self.to_building(now);
            }
        }
        Ok(())
    }

    fn to_building(&mut self, now: i64) {
        for seat in &mut self.seats {
            seat.search_range = None;
        }
        self.phase = RoomPhase::Building;
        self.deadline = now.saturating_add(BUILDING_TTL_SECONDS);
    }

    fn start_briefing(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        time: RunTime,
    ) -> Result<(), RuleError> {
        self.preflight(package, data)?;
        self.matched = self.auto_match || self.seats.iter().any(|seat| seat.joined_by_search || seat.search_range.is_some());
        let run = self.template();
        if super::super::data::is_regulation_version(&run.version_id) {
            self.combat_limits = run.rounds.iter().map(|(&round, row)| {
                let seconds = combat_limit(package, &run.version_id, false, round, !row.boss_id.is_empty())?
                    .ok_or_else(|| RuleError::internal("缺少联合模拟回合作战时限"))?;
                Ok::<_, RuleError>((round, seconds))
            }).collect::<Result<_, _>>()?;
        }
        self.phase = RoomPhase::Briefing;
        self.deadline = time.phase.saturating_add(enter_seconds(package, data, "INFO_CHECK")?);
        for seat in &mut self.seats {
            seat.search_range = None;
            seat.ready = false;
            seat.run.start_ts = time.business;
            seat.run.phase = Phase::Briefing;
        }
        Ok(())
    }

    fn start_strategy(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        now: i64,
    ) -> Result<(), RuleError> {
        let duration = enter_seconds(package, data, "BAND_CHECK")?;
        if super::super::data::is_regulation_version(&self.template().version_id) {
            // 规程预览结束时随机确定玩家区顺序，之后由房间快照固定席位。
            use rand::seq::SliceRandom;
            self.seats.shuffle(&mut StdRng::seed_from_u64(self.seed));
        }
        self.phase = RoomPhase::Strategy;
        self.strategy_cursor = 0;
        self.deadline = now.saturating_add(duration);
        for seat in &mut self.seats {
            seat.run.phase = Phase::Strategy;
        }
        Ok(())
    }

    fn choose_strategy(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        now: i64,
        band: &str,
    ) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        let bands = rows(season, "bandDataListDict")?;
        let used = |id: &str| self.seats.iter().any(|seat| seat.run.band_id == id);
        let run = &self.seats[self.strategy_cursor].run;
        let candidate = if band.is_empty() {
            timeout_strategy(
                run,
                self.strategy_cursor,
                bands.iter().filter(|(id, row)| !used(id) && band_allowed(run, id, row)),
            )
            .map(|(id, _)| id.as_str())
            .ok_or_else(|| RuleError::internal("卫戍协议可选策略不足"))?
        } else if used(band) {
            return Err(RuleError::bad_request("策略已被同盟成员选用"));
        } else {
            band
        };
        choose_strategy(
            &mut self.seats[self.strategy_cursor].run,
            package,
            data,
            season,
            candidate,
            now,
        )?;
        if let Some(cursor) = self.next_strategy() {
            self.strategy_cursor = cursor;
            self.deadline = now.saturating_add(enter_seconds(package, data, "BAND_CHECK")?);
        } else if data.is_legacy() {
            self.start_loading(data, now)?;
        } else {
            self.phase = RoomPhase::Diy;
            self.deadline = now.saturating_add(enter_seconds(package, data, "CUSTOM_CHECK")?);
            for seat in &mut self.seats {
                seat.ready = false;
            }
        }
        Ok(())
    }

    fn next_strategy(&self) -> Option<usize> {
        (1..=self.seats.len())
            .map(|offset| (self.strategy_cursor + offset) % self.seats.len())
            .find(|&index| self.seats[index].run.band_id.is_empty())
    }

    fn start_loading(&mut self, data: &AutoChessData, now: i64) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        for seat in &mut self.seats {
            if seat.run.phase == Phase::Diy {
                select_diy(&mut seat.run, season, &json!([]))?;
            }
            seat.diy_origin = None;
            seat.ready = false;
        }
        self.phase = RoomPhase::Loading;
        self.deadline = now.saturating_add(match_time(data));
        Ok(())
    }

    fn expire_loading(&mut self, data: &AutoChessData, time: RunTime) -> Result<(), RuleError> {
        for seat in &mut self.seats {
            if seat.alive() && !seat.ready {
                finish(&mut seat.run, time, 1);
                seat.earns_rewards = false;
            }
        }
        self.prepare_round(data, time.phase)
    }

    fn all_ready(&self) -> bool {
        self.seats
            .iter()
            .filter(|seat| seat.alive())
            .all(|seat| seat.ready)
    }

    fn prepare_round(&mut self, data: &AutoChessData, now: i64) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        let mut deadline = None;
        let mut special = false;
        for index in 0..self.seats.len() {
            Self::refresh_character_stock(&mut self.seats, index, season);
            Self::refresh_equipment_stock(&mut self.seats, index);
            let seat = &mut self.seats[index];
            if seat.alive() {
                prepare_round_economy(&mut seat.run, data, season)?;
            }
            seat.ready = false;
            seat.report = None;
            seat.reconnect_checkpoint = None;
            seat.waiting_after_self_report = false;
            seat.operated = false;
        }
        self.help = None;
        self.special_queue = None;
        // 先结完各席的回合奖励，再按当前棋池生成共享选项。
        for index in 0..self.seats.len() {
            if self.seats[index].alive() {
                Self::refresh_character_stock(&mut self.seats, index, season);
            }
        }
        for index in 0..self.seats.len() {
            if !self.seats[index].alive() {
                continue;
            }
            Self::refresh_equipment_stock(&mut self.seats, index);
            let choices = if let Some(shared) = &self.special_queue {
                Some(shared.clone())
            } else {
                let run = &self.seats[index].run;
                let others = self.seats.iter().enumerate()
                    .filter(|(i, seat)| *i != index && seat.alive())
                    .map(|(_, seat)| &seat.run);
                let choices = round_special(run, data, season, std::iter::once(run).chain(others), now)?;
                if let Some(event) = &choices {
                    if data.is_legacy() || SpecialPreparation::round_robin(season, &event.sp_id) {
                        self.special_queue = Some(event.clone());
                    }
                }
                choices
            };
            let run = &mut self.seats[index].run;
            special |= choices.is_some();
            enter_preparation(run, choices, now);
            deadline = Some(run.deadline);
        }
        if let Some(shared) = &mut self.special_queue {
            shared.players_queue = self.seats.iter().enumerate()
                .filter(|(_, seat)| seat.run.phase == Phase::SpecialPreparation)
                .map(|(index, _)| super::super::special_preparation::PreparationPlayer {
                    uid_index: index as u8,
                    choice: -1,
                })
                .collect();
            shared.is_coop_selection = true;
        }
        self.deliver_beacon_gifts(data, season)?;
        if let Some(deadline) = deadline {
            self.phase = if special {
                RoomPhase::SpecialPreparation
            } else {
                RoomPhase::Preparation
            };
            self.deadline = deadline;
        } else {
            self.finalize(now);
        }
        Ok(())
    }

    fn queue_beacon_gift(
        &mut self,
        sender: usize,
        source_item: i32,
        data: &AutoChessData,
        season: &Value,
        args: &Value,
    ) -> Result<(), RuleError> {
        let peers: Vec<_> = self.seats.iter().enumerate()
            .filter_map(|(index, seat)| (index != sender && seat.alive()).then_some(index))
            .collect();
        if peers.is_empty() {
            return Err(RuleError::bad_request("信标没有仍在作战的队友"));
        }
        let from = &self.seats[sender].run;
        let carrier = args["charChessInstId"].as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(|id| from.economy.characters.get(&id))
            .ok_or_else(|| RuleError::bad_request("卫戍协议干员实例不存在"))?;
        let chess_id = carrier.chess_id.as_str();
        let normal = season["chessNormalIdLookupDict"][chess_id].as_str().unwrap_or(chess_id);
        let a = &from.squad[normal];
        const NATIVE_FIELDS: &[&str] = &[
            "chessId", "charId", "tmplId", "skillIndex", "currentEquip",
            "cultivateEffect", "potentialRank", "bonds", "skin", "type",
        ];
        if !season["diyChessDict"][normal].is_null()
            || (chess_id != normal && season["charChessDataDict"][normal]["upgradeChessId"] != chess_id)
            || a["chessId"] != normal
            || text(a, "charId").is_empty()
            || a["banned"] == true
            || peers.iter().any(|&index| {
                let b = &self.seats[index].run.squad[normal];
                b["banned"] == true || NATIVE_FIELDS.iter().any(|&field| a[field] != b[field])
            })
        {
            return Err(RuleError::bad_request("信标需要存活队友棋库内已登记同配置的非自编干员"));
        }
        let due_round = from.round.checked_add(1)
            .filter(|round| from.rounds.contains_key(round)
                && peers.iter().all(|&index| self.seats[index].run.rounds.contains_key(round)))
            .ok_or_else(|| RuleError::bad_request("信标无法在最后一回合赠送"))?;
        let (recipient, selection) = if let [only] = peers.as_slice() {
            (Some(*only), None)
        } else {
            // The catalogue says greatest matching-bond headcount, random on
            // a tie. A multi-bond transfer's aggregation rule is unverified.
            let bonds = from.economy.character_bond_ids(season, carrier);
            if bonds.len() != 1 {
                return Err(RuleError::bad_request("多个存活队友时，信标需使用单一盟约的干员"));
            }
            let bond = bonds.into_iter().next().expect("one bond").to_owned();
            (None, Some(BeaconSelection { bond, seats: peers }))
        };
        let code = data.shared["broadcastList"].as_array().into_iter().flatten()
            .find(|row| row["id"] == "comment_char_gift" && row["type"] == 5)
            .and_then(|row| row["idCode"].as_i64())
            .and_then(|code| i16::try_from(code).ok())
            .ok_or_else(|| RuleError::bad_request("当前资源缺少信标赠送的客户端消息"));
        let code = code?;
        if self.pending_beacon_gifts.len() >= 32 {
            return Err(RuleError::bad_request("待发放的信标赠送已满"));
        }
        let gift = BeaconGift {
            sender, recipient, selection, source_item, due_round, code, chess_id: chess_id.to_owned(),
        };
        let from = &mut self.seats[sender].run;
        let context = EffectContext {
            data, season, mode_id: &from.mode_id, squad: &from.squad,
            band_id: &from.band_id, round: from.round,
        };
        from.effects.use_team_beacon(&context, &mut from.economy, args)?;
        self.pending_beacon_gifts.push(gift);
        Ok(())
    }

    fn deliver_beacon_gifts(&mut self, data: &AutoChessData, season: &Value) -> Result<(), RuleError> {
        self.delivered_beacon_gifts.clear();
        let mut gifts = std::mem::take(&mut self.pending_beacon_gifts);
        let current_round = self.seats.iter().find(|seat| seat.alive()).map(|seat| seat.run.round);
        // Resolve all eligible selections before a grant can change the board
        // and only after this round's preparation has started for every seat.
        for gift in &mut gifts {
            if current_round.is_some_and(|round| round >= gift.due_round) {
                if let Some(selection) = gift.selection.take() {
                    gift.recipient = self.pick_beacon_receiver(gift, &selection);
                }
            }
        }
        gifts.retain(|gift| gift.selection.is_some()
            || gift.recipient.is_some_and(|index| self.seats.get(index).is_some_and(Seat::alive)));
        self.pending_beacon_gifts = gifts;
        self.retry_beacon_gifts(data, season, None)
    }

    fn retry_beacon_gifts(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        recipient: Option<usize>,
    ) -> Result<(), RuleError> {
        let mut cursor = 0;
        while cursor < self.pending_beacon_gifts.len() {
            let gift = &self.pending_beacon_gifts[cursor];
            let Some(index) = gift.recipient.filter(|&index| {
                recipient.is_none_or(|target| target == index)
                    && self.seats.get(index).is_some_and(|seat| {
                        seat.alive() && seat.run.round >= gift.due_round
                    })
            }) else {
                cursor += 1;
                continue;
            };
            Self::refresh_character_stock(&mut self.seats, index, season);
            Self::refresh_equipment_stock(&mut self.seats, index);
            let run = &mut self.seats[index].run;
            let context = EffectContext {
                data, season, mode_id: &run.mode_id, squad: &run.squad,
                band_id: &run.band_id, round: run.round,
            };
            if run.effects.receive_team_beacon(&context, &mut run.economy, &gift.chess_id)? {
                self.delivered_beacon_gifts.push(self.pending_beacon_gifts.remove(cursor));
                // 后到的赠送可能触发晋升并腾出空位。每次回查前队列都已缩短。
                cursor = 0;
            } else {
                cursor += 1;
            }
        }
        Ok(())
    }

    fn pick_beacon_receiver(&self, gift: &BeaconGift, selection: &BeaconSelection) -> Option<usize> {
        let mut best = None;
        let mut tied = Vec::new();
        for &index in &selection.seats {
            let Some(seat) = self.seats.get(index).filter(|seat| seat.alive()) else { continue };
            let count = seat.run.economy.bonds.get(&selection.bond).map_or(0, |bond| bond.char_cnt);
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
        // Uniform seeded draw, isolated from the shop's random stream; reload
        // before first delivery sees the same recipient for the same board.
        let seed = self.seed
            ^ (u64::from(gift.source_item as u32) << 16)
            ^ (u64::from(gift.due_round) << 8)
            ^ gift.sender as u64
            ^ 0x6368_6769_6674;
        Some(tied[StdRng::seed_from_u64(seed).gen_range(0..tied.len())])
    }

    fn pick_special(
        &mut self,
        data: &AutoChessData,
        actor: Option<usize>,
        slot: Option<u8>,
        now: i64,
    ) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        let queue = self
            .special_queue
            .as_mut()
            .ok_or_else(|| RuleError::internal("缺少卫戍协议联合机变队列"))?;
        let cursor = usize::try_from(queue.curr_queue_index)
            .map_err(|_| RuleError::bad_request("卫戍协议联合机变已结束"))?;
        let index = queue.players_queue.get(cursor)
            .map(|entry| usize::from(entry.uid_index))
            .filter(|&index| index < self.seats.len())
            .ok_or_else(|| RuleError::internal("卫戍协议联合机变席位无效"))?;
        if actor.is_some_and(|actor| actor != index) {
            return Err(RuleError::bad_request("尚未轮到本席位选择机变"));
        }
        let taken: BTreeSet<_> = queue
            .players_queue
            .iter()
            .filter_map(|entry| u8::try_from(entry.choice).ok())
            .collect();
        if slot.is_some_and(|slot| taken.contains(&slot)) {
            return Err(RuleError::bad_request("机变选项已经被选走"));
        }
        Self::refresh_equipment_stock(&mut self.seats, index);
        let seat = &mut self.seats[index];
        if seat.run.phase == Phase::SpecialPreparation {
            if slot.is_none() {
                seat.run.special_preparation
                    .as_mut()
                    .expect("special preparation exists")
                    .options
                    .retain(|option| !taken.contains(&option.slot_id));
            }
            seat.complete_special(data, season, slot, now)?;
            queue.players_queue[cursor].choice = seat.run
                .special_preparation
                .as_ref()
                .map_or(-1, |special| special.players_queue[0].choice);
        }
        let next = (cursor + 1..queue.players_queue.len())
            .find(|&next| self.seats.get(usize::from(queue.players_queue[next].uid_index))
                .is_some_and(|seat| seat.run.phase == Phase::SpecialPreparation));
        if let Some(next) = next {
            let next_seat = usize::from(queue.players_queue[next].uid_index);
            let seconds = SpecialPreparation::pick_seconds(season, &self.seats[next_seat].run.mode_id)?;
            queue.curr_queue_index = next as i8;
            self.deadline = now.saturating_add(seconds);
            queue.fin_ts = self.deadline;
        } else {
            queue.curr_queue_index = -1;
            self.finish_special_preparation(data, now)?;
        }
        Ok(())
    }

    fn finish_special_preparation(
        &mut self,
        data: &AutoChessData,
        now: i64,
    ) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        for index in 0..self.seats.len() {
            Self::refresh_equipment_stock(&mut self.seats, index);
            let seat = &mut self.seats[index];
            if seat.run.phase == Phase::SpecialPreparation {
                seat.complete_special(data, season, None, now)?;
            }
            if seat.alive() {
                seat.run.deadline =
                    now.saturating_add(seat.run.rounds[&seat.run.round].preparation_seconds);
                self.deadline = seat.run.deadline;
                seat.ready = false;
            }
        }
        // 已选槽位不会因退出而释放。保留其全队战术，个人战术只发给仍在场的选择者。
        let tactics: Vec<_> = self.seats.iter_mut().enumerate()
            .filter_map(|(source, seat)| {
                let id = seat.run.special_preparation.as_mut()?.take_pending_tactic()?;
                let team = season["effectBuffInfoDataDict"][&id][0]["key"]
                    .as_str().is_some_and(|key| key.starts_with("global_special_choice_"));
                Some((source, team, id))
            })
            .collect();
        for index in 0..self.seats.len() {
            let mut rewards = tactics.iter()
                .filter(|(source, team, _)| *team || *source == index)
                .peekable();
            if !self.seats[index].alive() || rewards.peek().is_none() {
                continue;
            }
            // 前一席的驰援与列装奖励（含满仓待领）已占用共享库存。
            Self::refresh_character_stock(&mut self.seats, index, season);
            Self::refresh_equipment_stock(&mut self.seats, index);
            let run = &mut self.seats[index].run;
            let context = EffectContext {
                data, season, mode_id: &run.mode_id, squad: &run.squad,
                band_id: &run.band_id, round: run.round,
            };
            for (_, _, id) in rewards {
                super::super::special_preparation::apply_tactic(
                    &context, &mut run.economy, Some(&mut run.effects), id,
                )?;
            }
        }
        // 驰援触发晋升后，可能已有空位接收本轮待领的信标赠送。
        self.retry_beacon_gifts(data, season, None)?;
        self.phase = RoomPhase::Preparation;
        Ok(())
    }

    fn start_battle(&mut self, data: &AutoChessData, time: RunTime) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        for (index, hp) in std::mem::take(&mut self.pending_protection) {
            if let Some(seat) = self.seats.get_mut(index).filter(|seat| seat.alive()) {
                seat.run.hp = seat.run.hp.saturating_add(hp);
            }
        }
        let mut enemy_ids = BTreeSet::new();
        let mut spawn_actions = Vec::new();
        let mut enemy_groups = BTreeMap::new();
        let mut hp = 0i16;
        let mut boss_hp = 0i32;
        let mut boss_reduce = 0;
        self.boss = None;
        let reconstruct = data.is_legacy() && self.activity() == "act2autochess";
        if !data.is_legacy() {
            for seat in self.seats.iter_mut().filter(|seat| seat.alive()) {
                seat.idle_rounds = if seat.operated { 0 } else { seat.idle_rounds.saturating_add(1) };
                if seat.idle_rounds >= IDLE_ROUNDS {
                    seat.idle_exit = true;
                    seat.earns_rewards = false;
                    finish(&mut seat.run, time, 1);
                }
            }
            if self.seats.iter().all(|seat| !seat.alive()) {
                self.finalize(time.phase);
                return Ok(());
            }
        }
        let groups = self.groups();
        let customer = mystery_customer(season, self.seats.iter().filter(|seat| seat.alive()).map(|seat| seat.run.effects.directive_band(season, &seat.run.band_id)));
        for (index, seat) in self.seats.iter_mut().enumerate() {
            if !seat.alive() {
                continue;
            }
            let unspent = seat.run.economy.coin;
            end_preparation(&mut seat.run, season)?;
            apply_mystery_customer(&mut seat.run, customer)?;
            if !data.is_legacy() {
                if let Some(title) = &mut seat.title_history {
                    let discarded = unspent
                        .saturating_sub(seat.run.effects.carried_funds())
                        .max(0);
                    title.regulation.funds_lost =
                        title.regulation.funds_lost.saturating_add(discarded as u64);
                }
            }
            let round = &seat.run.rounds[&seat.run.round];
            if reconstruct && round.boss_id.is_empty() {
                seat.reconnect_checkpoint = Some(ReconnectCheckpoint {
                    economy: seat.run.economy.clone(),
                    effects: seat.run.effects.clone(),
                });
            }
            if !round.boss_id.is_empty() {
                // 本服只认定确实帮助队友活到常规领袖战的转血。隐秘回合已重新分配生命。
                if seat.run.boss_record.is_empty() && seat.run.hp > 0 {
                    if let Some(history) = &mut seat.title_history {
                        let record = &mut history.regulation;
                        for (&sender, &amount) in &record.protection_by_seat {
                            if sender != index && amount >= seat.run.hp {
                                record.lifesavers.insert(sender);
                            }
                        }
                    }
                }
                let base_hp = int(
                    &season["bossInfoDict"][&round.boss_id]["bloodDataDict"],
                    &seat.run.mode_id,
                )
                .try_into()
                .ok().filter(|&hp| hp > 0)
                .ok_or_else(|| RuleError::internal("联合领袖生命值无效"))?;
                boss_hp = if data.is_legacy() { base_hp } else {
                    boss_hp.checked_add(base_hp).ok_or_else(|| RuleError::internal("联合领袖生命值溢出"))?
                };
                boss_reduce = self.combat_limits.get(&seat.run.round).copied().unwrap_or(round.boss_reduce_seconds);
                let group = groups
                    .iter()
                    .position(|group| group.contains(&index))
                    .unwrap_or_default() as i32
                    + 1;
                for (id, _, _) in spawn_ids(&seat.run, index) {
                    enemy_ids.insert(id);
                    enemy_groups.insert(id, group);
                    spawn_actions.push(StepAction {
                        operation: 5,
                        params: vec![id, 0, group],
                    });
                }
                hp = hp.saturating_add(seat.run.hp as i16);
            }
            seat.run.phase = Phase::Battle;
            seat.ready = false;
        }
        if boss_hp > 0 {
            self.boss_started_at = time.phase;
            let mut boss = BossSimulation::new(boss_hp, hp, boss_reduce, enemy_ids);
            boss.set_groups(
                groups
                    .iter()
                    .enumerate()
                    .flat_map(|(group, seats)| {
                        seats
                            .iter()
                            .map(move |&seat| (seat as u8, group as i32 + 1))
                    })
                    .collect(),
                enemy_groups,
                true,
            );
            boss.publish(0, spawn_actions)?;
            self.boss = Some(boss);
        }
        self.phase = RoomPhase::Battle;
        self.deadline = if self.boss.is_some() {
            0
        } else {
            time.phase.saturating_add(self.battle_seconds(data))
        };
        if self.boss.as_ref().is_some_and(BossSimulation::finished) {
            return self.finish_boss(data, time);
        }
        Ok(())
    }

    fn battle_seconds(&self, data: &AutoChessData) -> i64 {
        self.seats.iter().find(|seat| seat.alive())
            .and_then(|seat| self.combat_limits.get(&seat.run.round)).copied()
            .unwrap_or_else(|| match_time(data))
    }

    fn groups(&self) -> Vec<Vec<usize>> {
        self.seats
            .iter()
            .enumerate()
            .filter(|(_, seat)| seat.alive())
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
            .chunks(2)
            .map(<[usize]>::to_vec)
            .collect()
    }

    fn advance_if_reported(&mut self, data: &AutoChessData, time: RunTime) -> Result<(), RuleError> {
        match self.phase {
            RoomPhase::Battle if self.boss.is_none() => {
                if self.seats.iter().filter(|seat| seat.alive()).all(|seat| seat.report.is_some()) {
                    self.end_self_battle(data, time)?;
                }
            }
            RoomPhase::HelpBattle => {
                // 部署顺序决定联防实例号和战报优先级，退出只解除等待，不移除部署或已收战报。
                let help = self.help.as_ref().expect("help phase has state");
                if help.defenders.iter().all(|&index| !self.seats[index].alive() || help.done(index)) {
                    self.end_help(data, time)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn end_self_battle(&mut self, data: &AutoChessData, time: RunTime) -> Result<(), RuleError> {
        let mut enemies = Vec::new();
        let mut defenders = Vec::new();
        for (index, seat) in self.seats.iter_mut().enumerate() {
            if !seat.alive() {
                continue;
            }
            seat.reconnect_checkpoint = None;
            let spawns: Vec<_> = spawn_ids(&seat.run, index).collect();
            let mut wave = Vec::new();
            if let Some(report) = &seat.report {
                wave.extend(report.escaped.iter().map(|&id| (id, false)));
                // 序号包含普通漏怪和宝箱，按升序插入衍生敌人后才能排除宝箱。
                let mut tokens = report.tokens.clone();
                tokens.sort_by_key(|id| (id >> 8) & 255);
                for id in tokens {
                    let position = ((id >> 8) & 255) as usize - 1;
                    wave.insert(position.min(wave.len()), (id, true));
                }
            } else {
                wave.extend(spawns.iter().map(|&(_, id, _)| (id, false)));
            }
            let before = enemies.len();
            for (id, token) in wave {
                if token {
                    enemies.push(HelpEnemy {
                        owner_index: index, instance_id: id, enemy_id: String::new(), token, special: false,
                    });
                } else if let Some(&(instance_id, _, enemy)) = spawns.get((id - 1) as usize) {
                    if !enemy.is_treasure() {
                        enemies.push(HelpEnemy {
                            owner_index: index, instance_id, enemy_id: enemy.enemy_key.clone(),
                            token, special: matches!(enemy.enemy_type, 4 | 5),
                        });
                    }
                }
            }
            if enemies.len() == before && seat.report.as_ref().is_some_and(|report| !report.scene_lost) {
                defenders.push(index);
            }
        }
        if enemies.is_empty() || defenders.is_empty() {
            return self.end_round(data, time, &enemies);
        }
        // 按席混排，席内维持原出场顺序。将实际顺序随 HelpRound 保存。
        if !data.is_legacy() {
            use rand::seq::SliceRandom;
            let round = self.seats[defenders[0]].run.round;
            let mut owners: Vec<_> = enemies.iter().map(|enemy| enemy.owner_index).collect();
            owners.shuffle(&mut StdRng::seed_from_u64(self.seed ^ u64::from(round)));
            let mut waves: Vec<VecDeque<HelpEnemy>> = (0..self.seats.len()).map(|_| VecDeque::new()).collect();
            for enemy in enemies {
                waves[enemy.owner_index].push_back(enemy);
            }
            enemies = owners.into_iter().map(|owner| waves[owner].pop_front().expect("counted wave")).collect();
        }
        defenders.sort_by_key(|&index| {
            let seat = &self.seats[index];
            let standing = seat.report.as_ref().map_or(0, |report| {
                report
                    .characters
                    .iter()
                    .filter(|status| int(status, "hpRatio") > 0)
                    .count()
            });
            (
                std::cmp::Reverse(seat.run.economy.deployment_count()),
                std::cmp::Reverse(standing),
                index,
            )
        });
        defenders.truncate(2);
        // The client places the second deployment on the side facing the incoming wave.
        defenders.reverse();
        self.help = Some(HelpRound {
            defenders,
            enemies,
            reports: BTreeMap::new(),
            scene_lost: BTreeSet::new(),
            kill_totals: BTreeMap::new(),
            bounty_kills: BTreeMap::new(),
        });
        self.phase = RoomPhase::HelpBattle;
        self.deadline = time.phase.saturating_add(self.battle_seconds(data));
        Ok(())
    }

    // fromRejoin 是新 Unity 场景的恢复握手，不是战报，也不是 TCP 短线重连。
    fn recover_scene(
        &mut self,
        index: usize,
        data: &AutoChessData,
        time: RunTime,
        action: &str,
        args: &Value,
    ) -> Result<bool, RuleError> {
        let seat = &mut self.seats[index];
        let round = int(args, "round");
        if !seat.alive() || round < i64::from(seat.run.round) {
            return Ok(false);
        }
        if round != i64::from(seat.run.round) {
            return Err(RuleError::bad_request("盟约重连回合不匹配"));
        }
        match (action, self.phase) {
            ("selfBattleFinish", RoomPhase::Battle) if self.boss.is_none() => {
                if let Some(report) = &seat.report {
                    if report.scene_lost || seat.waiting_after_self_report {
                        return Ok(false);
                    }
                    seat.waiting_after_self_report = true;
                    return Ok(true);
                }
                if let Some(checkpoint) = seat.reconnect_checkpoint.take() {
                    seat.run.economy = checkpoint.economy;
                    seat.run.effects = checkpoint.effects;
                }
                seat.report = Some(RoundReport {
                    escaped: spawn_ids(&seat.run, index)
                        .filter(|(_, _, enemy)| !enemy.is_treasure())
                        .map(|(_, id, _)| id)
                        .collect(),
                    characters: Vec::new(),
                    tokens: Vec::new(),
                    scene_lost: true,
                });
            }
            ("helpBattleFinish", RoomPhase::HelpBattle) => {
                let help = self.help.as_mut().expect("help phase has state");
                if !help.defenders.contains(&index) || !help.scene_lost.insert(index) {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
        self.advance_if_reported(data, time)?;
        Ok(true)
    }

    fn end_help(&mut self, data: &AutoChessData, time: RunTime) -> Result<(), RuleError> {
        let help = self
            .help
            .take()
            .ok_or_else(|| RuleError::internal("missing AutoChess help battle"))?;
        let report = help.defenders.iter().rev().find_map(|defender| {
            help.reports
                .get(defender)
                .map(|escaped| (defender, escaped))
        });
        if let Some((reporter, _)) = report {
            if let Some(totals) = help.kill_totals.get(reporter) {
                for (&index, &kills) in totals {
                    if let Some(history) = &mut self.seats[index].title_history {
                        history.regulation.help_kills =
                            history.regulation.help_kills.saturating_add(kills);
                    }
                }
            }
        }
        if let Some(kills) = report.and_then(|(reporter, _)| help.bounty_kills.get(reporter)) {
            // 敌人身份来自原席已下发的波次，发给联防实际击杀席。
            let mut coins = BTreeMap::<usize, i32>::new();
            for (id, coin) in help_bounties(&self.seats) {
                if let Some(&killer) = kills.get(&id) {
                    *coins.entry(killer).or_default() += coin;
                }
            }
            for (killer, coin) in coins {
                if self.seats[killer].alive() {
                    self.seats[killer].run.effects.credit_next_round(coin)?;
                }
            }
        }
        let escaped = help
            .enemies
            .into_iter()
            .filter(|enemy| report.is_none_or(|(_, ids)| ids.contains(&enemy.instance_id)))
            .collect::<Vec<_>>();
        self.end_round(data, time, &escaped)
    }

    fn end_round(
        &mut self,
        data: &AutoChessData,
        time: RunTime,
        enemies: &[HelpEnemy],
    ) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        let cap = int(&season["constData"], "costPlayerHpLimit");
        for (index, seat) in self.seats.iter_mut().enumerate() {
            if !seat.alive() {
                continue;
            }
            let escaped: BTreeSet<_> = enemies
                .iter()
                .filter(|enemy| enemy.owner_index == index)
                .map(|enemy| enemy.instance_id)
                .collect();
            let count = escaped.len() as i64;
            seat.run
                .effects
                .finish_battle(season, &mut seat.run.economy)?;
            let previous_hp = seat.run.hp;
            seat.run.charge_round(count.min(cap.max(1)));
            if let Some(history) = &mut seat.title_history {
                let loss = u64::try_from(previous_hp - seat.run.hp).unwrap_or(0);
                history.lp_lost = history.lp_lost.saturating_add(loss);
                if !data.is_legacy() {
                    let missed_bounty_value = missed_bounty_value(
                        season, &seat.run, index, &escaped, &history.regulation.selected_bounties,
                    );
                    history.regulation.funds_lost = history
                        .regulation
                        .funds_lost
                        .saturating_add(missed_bounty_value);
                }
            }
            if seat.run.hp == 0 {
                finish(&mut seat.run, time, 2);
            } else {
                seat.run.pass_round = seat.run.round;
                seat.run.round = seat
                    .run
                    .round
                    .checked_add(1)
                    .ok_or_else(|| RuleError::internal("AutoChess round overflow"))?;
            }
        }
        self.prepare_round(data, time.phase)
    }

    fn use_protection(
        &mut self,
        index: usize,
        data: &AutoChessData,
        season: &Value,
        args: &Value,
    ) -> Result<(), RuleError> {
        let hp = self.seats[index].run.hp;
        let (recipient, target_hp) = self
            .seats
            .iter()
            .enumerate()
            .filter(|(_, seat)| seat.alive() && seat.run.hp < hp)
            .map(|(index, seat)| (index, seat.run.hp))
            .min_by_key(|&(index, hp)| (hp, index))
            .ok_or_else(|| RuleError::bad_request("卫戍协议献身护卫没有可援护的席位"))?;
        let target_type = u8::try_from(int(args, "targetType"))
            .map_err(|_| RuleError::bad_request("无效的卫戍协议策略目标"))?;
        let params: Vec<i32> = serde_json::from_value(args["params"].clone())
            .map_err(|_| RuleError::bad_request("无效的卫戍协议策略参数"))?;
        let run = &mut self.seats[index].run;
        let context = EffectContext {
            data,
            season,
            mode_id: &run.mode_id,
            squad: &run.squad,
            band_id: &run.band_id,
            round: run.round,
        };
        let difference = hp - target_hp;
        run.effects.use_protection_skill(
            &context,
            &mut run.economy,
            target_type,
            &params,
            difference,
        )?;
        run.hp = target_hp;
        let pending = self.pending_protection.entry(recipient).or_default();
        *pending = pending.saturating_add(difference);
        if !data.is_legacy() {
            if let Some(history) = &mut self.seats[recipient].title_history {
                let amount = history.regulation.protection_by_seat.entry(index).or_default();
                *amount = amount.saturating_add(difference);
            }
        }
        Ok(())
    }

    fn finalize(&mut self, now: i64) {
        self.phase = RoomPhase::Finished;
        self.deadline = now.saturating_add(FINISHED_TTL_SECONDS);
    }

    pub fn socket(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> Result<Value, RuleError> {
        let team = self.token_scope(self.index(uid)?, args)?;
        if team && matches!(self.phase, RoomPhase::Building | RoomPhase::Matching) && action == "connect" {
            // An explicit null means this connection has no current login
            // observation. Never continue showing a previous login as checked.
            if let Some(raw) = args.get("releaseHint") {
                let hint = ReleaseHint::read(raw);
                let index = self.index(uid)?;
                if self.seats[index].release_hint != hint {
                    self.seats[index].release_hint = hint;
                    self.changed();
                }
            }
        }
        if team && action == "diyChooseReady" && self.phase == RoomPhase::Diy {
            self.preflight(package, data)?;
        }
        let time = RunTime::socket(args, now);
        let before_sync = self.revision;
        self.sync(package, data, now, time.business)?;
        if self.disbanded {
            return Ok(json!({"left":true}));
        }
        // 预览超时或最后一人确认都可能触发排位，不能跨相位复用旧席号。
        let index = self.index(uid)?;
        // 截止时先提交超时结果。策略和共享机变即使相位不变，也可能已经轮到下一席。
        if self.revision != before_sync
            && super::super::data::is_regulation_version(&self.template().version_id)
            && !matches!(action,
                "connect" | "backTeam" | "tick" | "chat" | "observe" | "cancelObserve" | "leave" | "quit"
            )
        {
            let mut view = self.view_observing(index, team, data, observation(args));
            if !team {
                view["phaseExpired"] = json!(true);
            }
            return Ok(view);
        }
        // 请求来自观战画面时，即便目标刚离场也不能把其槽号和实例号套用到本人。
        if !team && !data.is_legacy() && observation(args).is_some()
            && (ECONOMY_ACTIONS.contains(&action)
                || matches!(action, "preparationReady" | "specialPreparationPick" | "selfChoicePick" | "useSkill"))
        {
            return Err(RuleError::bad_request("请先退出观战再操作自己的休整区"));
        }
        // 只比较战报本身。重连可切换观战视角，聊天游标和连接时间也会改变。
        let report_key = if !team && !data.is_legacy()
            && matches!(action, "selfBattleFinish" | "helpBattleFinish")
        {
            let key = battle_report_key(args)?;
            let seat = &self.seats[index];
            let last = if action == "selfBattleFinish" { &seat.last_self_report } else { &seat.last_help_report };
            if last.as_ref() == Some(&key) {
                return Ok(self.view_observing(index, team, data, observation(args)));
            }
            Some(key)
        } else {
            None
        };
        if !team && !data.is_legacy() && action == "bossActions"
            && self.boss.as_ref().zip(self.finished_boss_round()).is_some_and(|(boss, round)| {
                finished_boss_replay(boss, index as u8, round, args)
            })
        {
            return Ok(self.view_observing(index, false, data, observation(args)));
        }
        Self::refresh_equipment_stock(&mut self.seats, index);
        let season = self.template().season(data)?;
        if !team && self.phase == RoomPhase::Preparation
            && (action == "useSkill" || (action != "shopFrozen" && ECONOMY_ACTIONS.contains(&action)))
        {
            Self::refresh_character_stock(&mut self.seats, index, season);
        }
        let owner = self.owner_uid == uid;
        if !team && !data.is_legacy() && self.seats[index].alive()
            && ((self.phase == RoomPhase::Preparation && (ECONOMY_ACTIONS.contains(&action)
                || matches!(action, "preparationReady" | "selfChoicePick" | "useSkill")))
                || (self.phase == RoomPhase::SpecialPreparation && action == "specialPreparationPick"))
        {
            self.seats[index].operated = true;
        }
        if !team && data.is_legacy() && self.activity() == "act2autochess"
            && args["fromRejoin"] == true
            && matches!(action, "selfBattleFinish" | "helpBattleFinish")
        {
            if self.recover_scene(index, data, time, action, args)? {
                self.changed();
            }
            return Ok(self.view_observing(index, team, data, observation(args)));
        }
        let mut merge = None;
        let mut notice = None;
        match (team, action, self.phase) {
            (false, "connect", _) => {
                if self.phase == RoomPhase::Battle {
                    if let Some(boss) = &mut self.boss {
                        let step = boss.elapsed_step(self.boss_started_at, now);
                        if boss.timeout(step)? || boss.finished() {
                            if boss.finished() {
                                self.finish_boss(data, time)?;
                            }
                            self.changed();
                        }
                    }
                }
                // 仅在新连接上为阵亡席选择视角，避免普通轮询撤销玩家主动取消观战的决定。
                let seat = &self.seats[index];
                let observer = if self.phase != RoomPhase::Finished && !data.is_legacy()
                    && !seat.settled && !seat.alive() && seat.run.game_code == 2 {
                    self.seats.iter().position(Seat::alive)
                } else {
                    None
                };
                let mut view = self.view_observing(index, false, data, observer);
                if self.phase == RoomPhase::Battle {
                    if let Some(boss) = &self.boss {
                        view["boss"]["elapsedStep"] = json!(boss.elapsed_step(self.boss_started_at, now));
                    }
                }
                return Ok(view);
            }
            (true, "backTeam" | "connect", _) | (_, "tick", _) => {
                return Ok(self.view_observing(index, team, data, observation(args)))
            }
            (true, "leave", phase) if phase.is_lobby() => {
                if matches!(phase, RoomPhase::Building | RoomPhase::Matching) {
                    self.remove_lobby_member(uid, now)?;
                } else {
                    self.disbanded = true;
                }
                self.changed();
                return Ok(json!({"left": true}));
            }
            (true, "kick", RoomPhase::Building) if owner && text(args, "uid") != uid => {
                self.remove_lobby_member(text(args, "uid"), now)?;
            }
            (true, "readyInRoom", RoomPhase::Building) => {
                if !owner {
                    self.seats[index].ready = args["ready"] == true;
                } else if self.activity() == super::super::data::ACTIVITY_ID
                    && self.template().version_id == REGULATION_EXPANSION_ID
                    && args["ready"] == true
                    && self.seats.len() >= self.minimum_seats()
                    && (!self.match_open || self.seats.len() == MAX_SEATS)
                    && self.all_ready()
                {
                    // The native Start Game button sends ReadyInRoom(true), not StartMatch.
                    self.start_briefing(package, data, time)?;
                }
            }
            (true, "changeMatchOption", RoomPhase::Building) if owner => {
                self.match_range = u8::try_from(int(args, "option"))
                    .ok()
                    .filter(|range| *range <= 1)
                    .ok_or_else(|| RuleError::bad_request("无效的卫戍协议搜寻范围"))?;
            }
            (true, "changeMatchFlag", RoomPhase::Building) if owner => {
                self.match_open = args["matchFlag"] == true;
            }
            (true, "changeMode", RoomPhase::Building) if owner => {
                self.change_mode(state, package, data, text(args, "modeId"), time.business)?;
            }
            (true, "startMatch", RoomPhase::Building) if owner && self.all_ready() => {
                self.preflight(package, data)?;
                if self.match_open && self.seats.len() < MAX_SEATS {
                    self.phase = RoomPhase::Matching;
                    self.deadline = now.saturating_add(match_time(data));
                } else if self.seats.len() >= self.minimum_seats() {
                    self.start_briefing(package, data, time)?;
                } else {
                    return Err(RuleError::bad_request(format!(
                        "至少需要 {} 名同盟成员", self.minimum_seats()
                    )));
                }
            }
            (true, "cancelMatch", RoomPhase::Matching) if owner && !self.auto_match => {
                self.to_building(now)
            }
            (true, "enemyAssignReady", RoomPhase::Briefing) => {
                self.seats[index].ready = args["ready"] == true;
                if self.all_ready() {
                    self.start_strategy(package, data, now)?;
                }
            }
            (true, "chooseStrategy", RoomPhase::Strategy) if self.strategy_cursor == index => {
                if args["skip"] == true {
                    if self.seats[index].passed_strategy {
                        return Err(RuleError::bad_request("该席位已经让渡过策略选择"));
                    }
                    self.seats[index].passed_strategy = true;
                    self.strategy_cursor = self
                        .next_strategy()
                        .filter(|&next| next != index)
                        .ok_or_else(|| RuleError::bad_request("没有可接手的同盟成员"))?;
                    self.deadline = now.saturating_add(enter_seconds(package, data, "BAND_CHECK")?);
                } else if !text(args, "strategy").is_empty() {
                    self.choose_strategy(package, data, now, text(args, "strategy"))?;
                } else {
                    return Err(RuleError::bad_request("缺少卫戍协议策略 ID"));
                }
            }
            (true, "diyChooseReady", RoomPhase::Diy) if !self.seats[index].ready => {
                let seat = &mut self.seats[index];
                seat.diy_origin = Some(seat.run.squad.clone());
                select_diy(&mut seat.run, season, &args["identifiers"])?;
                seat.ready = true;
                if self.all_ready() {
                    self.start_loading(data, now)?;
                }
            }
            (true, "diyChooseRevoke", RoomPhase::Diy) if self.seats[index].ready => {
                let seat = &mut self.seats[index];
                if let Some(squad) = seat.diy_origin.take() {
                    seat.run.squad = squad;
                    seat.run.diy.clear();
                    seat.run.phase = Phase::Diy;
                    seat.ready = false;
                }
            }
            (false, "loadingReady", RoomPhase::Loading) if self.seats[index].alive() => {
                if !self.seats[index].ready {
                    load_enemies(&mut self.seats[index].run, args)?;
                    self.seats[index].ready = true;
                    if self.all_ready() {
                        self.prepare_round(data, now)?;
                    }
                }
            }
            (false, "preparationReady", RoomPhase::Preparation) if self.seats[index].alive() => {
                self.seats[index].ready = int(args, "readyType") == 1;
                if self.all_ready() {
                    self.start_battle(data, time)?;
                }
            }
            (false, "specialPreparationPick", RoomPhase::SpecialPreparation)
                if self.seats[index].run.phase == Phase::SpecialPreparation =>
            {
                let slot = u8::try_from(int(args, "slotId"))
                    .map_err(|_| RuleError::bad_request("无效的卫戍协议机变槽位"))?;
                if self.special_queue.is_some() {
                    self.pick_special(data, Some(index), Some(slot), now)?;
                } else {
                    self.seats[index].complete_special(data, season, Some(slot), now)?;
                    self.seats[index].ready = true;
                    if self.all_ready() {
                        self.finish_special_preparation(data, now)?;
                    }
                }
            }
            (false, "addBondLayers", RoomPhase::Battle)
                if self.boss.is_none()
                    && self.seats[index].alive()
                    && self.seats[index].report.is_none() =>
            {
                if !apply_bond_packet(&mut self.seats[index].run, season, args)? {
                    return Ok(self.view_observing(index, team, data, observation(args)));
                }
            }
            (false, "selfChoicePick", RoomPhase::Preparation)
                if self.seats[index].alive() && !self.seats[index].ready =>
            {
                apply_directive_choice(&mut self.seats[index].run, data, season, args)?;
            }
            (false, "useSkill", RoomPhase::Preparation)
                if self.seats[index].alive() && !self.seats[index].ready =>
            {
                let run = &self.seats[index].run;
                let directive = run.effects.directive_id(season, &run.band_id, run.round, &run.economy);
                if season["skillInfoDataDict"][directive]["bandId"] == "band_protect" {
                    self.use_protection(index, data, season, args)?;
                } else {
                    apply_player_skill(&mut self.seats[index].run, data, season, args)?;
                    self.retry_beacon_gifts(data, season, Some(index))?;
                }
            }
            (false, "selfBattleFinish", RoomPhase::Battle)
                if self.boss.is_none() && self.seats[index].alive() =>
            {
                let seat = &mut self.seats[index];
                let round = int(args, "round");
                if round < i64::from(seat.run.round) || seat.report.is_some() {
                    return Ok(self.view_observing(index, team, data, observation(args)));
                }
                if round != i64::from(seat.run.round) {
                    return Err(RuleError::bad_request("卫戍协议战报回合不匹配"));
                }
                let max = spawn_ids(&seat.run, index).count() as i32;
                let escaped = read_escaped(&args["escaped"], |id| (1..=max).contains(&id))?;
                let tokens = escaped_tokens(data, args, index, escaped.len())?;
                let treasures: BTreeSet<_> = spawn_ids(&seat.run, index)
                    .filter_map(|(_, id, enemy)| enemy.is_treasure().then_some(id))
                    .collect();
                let no_leaks = tokens.is_empty() && escaped.iter().all(|id| treasures.contains(id));
                let mut reported = BTreeSet::new();
                let economy = &seat.run.economy;
                let characters: Vec<_> = args["characters"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|status| {
                        let Some(id) = status["instanceId"]
                            .as_i64()
                            .and_then(|id| i32::try_from(id).ok())
                        else {
                            return false;
                        };
                        economy.characters.contains_key(&id)
                            && economy.positions.get(&id).is_some_and(|position| {
                                economy.board_cells.battlefield.contains(&position.position)
                            })
                            && reported.insert(id)
                    })
                    .cloned()
                    .collect();
                if max > 0 && is_perfect_report(args, no_leaks) {
                    notice = Some(SceneNotice::PerfectBattle);
                }
                credit_bounties(&mut seat.run, args, no_leaks)?;
                seat.run.effects.record_self_battle_survivors(
                    season,
                    &mut seat.run.economy,
                    &args["characters"],
                )?;
                seat.reconnect_checkpoint = None;
                seat.last_self_report = report_key;
                seat.report = Some(RoundReport {
                    escaped,
                    tokens,
                    characters,
                    scene_lost: false,
                });
                self.advance_if_reported(data, time)?;
            }
            (false, "helpBattleFinish", RoomPhase::HelpBattle) => {
                let help = self.help.as_mut().expect("help phase has state");
                if !self.seats[index].alive()
                    || !help.defenders.contains(&index)
                    || help.done(index)
                    || args["fromRejoin"] == true
                {
                    return Ok(self.view_observing(index, team, data, observation(args)));
                }
                if int(args, "round") != i64::from(self.seats[index].run.round) {
                    return Err(RuleError::bad_request("卫戍协议联防战报回合不匹配"));
                }
                let escaped = help.read_escaped(&args["escaped"])?;
                if !data.is_legacy() || self.seats[index].run.activity_id == "act2autochess" {
                    help.record_kills(index, &args["killed"], &escaped, &self.seats, !data.is_legacy());
                }
                help.reports.insert(index, escaped);
                self.seats[index].last_help_report = report_key;
                self.advance_if_reported(data, time)?;
            }
            (false, "bossActions", RoomPhase::Battle) if self.boss.is_some() => {
                let step = i32::try_from(int(args, "step"))
                    .map_err(|_| RuleError::bad_request("无效的卫戍协议步进帧"))?;
                let boss = self.boss.as_mut().expect("checked boss phase");
                if !self.seats[index].alive() || int(args, "playerIndex") != index as i64 {
                    return Err(RuleError::bad_request("卫戍协议领袖战席位不匹配"));
                }
                let sequence = i32::try_from(int(args, "sequence"))
                    .map_err(|_| RuleError::bad_request("无效的卫戍协议动作序号"))?;
                let actions: Vec<StepAction> = serde_json::from_value(args["actions"].clone())
                    .map_err(|_| RuleError::bad_request("无效的卫戍协议领袖动作"))?;
                let before = boss.damage_by_seat(index as u8);
                let Some(applied) = boss.apply(index as u8, sequence, step, &actions, |seat| {
                    self.seats.get(usize::from(seat)).is_some_and(Seat::alive)
                })? else {
                    return Ok(self.view_observing(index, team, data, observation(args)));
                };
                notice = Some(SceneNotice::BossDamage {
                    before, after: boss.damage_by_seat(index as u8), total: boss.initial_hp,
                });
                apply_boss_bonds(&mut self.seats[index].run, season, &actions[..applied])?;
                if boss.finished() {
                    self.finish_boss(data, time)?;
                }
            }
            (false, "quit", phase) if !phase.is_lobby() => {
                // quit 已在实际退场时推进修订号；终局重试只读取结果。
                self.quit(uid, data, now, time.business)?;
                return Ok(self.view_observing(index, team, data, observation(args)));
            }
            (false, action, RoomPhase::Preparation)
                if ECONOMY_ACTIONS.contains(&action) && self.seats[index].alive() && !self.seats[index].ready =>
            {
                let beacon = (action == "useEquip" && !data.is_legacy())
                    .then(|| args["equipChessInstId"].as_i64().and_then(|id| i32::try_from(id).ok()))
                    .flatten()
                    .filter(|id| self.seats[index].run.economy.equipment.get(id)
                        .is_some_and(|item| EffectState::is_beacon(season, &item.chess_id)));
                if let Some(source_item) = beacon {
                    self.queue_beacon_gift(index, source_item, data, season, args)?;
                } else {
                    let run = &mut self.seats[index].run;
                    let before = run.economy.shop_level;
                    merge = operate_economy(run, package, data, season, action, args)?;
                    if action == "shopUpgrade" && run.economy.shop_level > before {
                        notice = Some(SceneNotice::ShopLevel(i64::from(run.economy.shop_level)));
                    }
                }
                if action != "shopFrozen" {
                    self.retry_beacon_gifts(data, season, Some(index))?;
                }
            }
            (_, "chat", _) => {
                let group = text(args, "emojiGroup");
                let emoji = text(args, "emojiId");
                if group.is_empty() || group.len() > 64 || emoji.is_empty() || emoji.len() > 64 {
                    return Err(RuleError::bad_request("无效的卫戍协议表情"));
                }
                if self.chats.len() == CHAT_HISTORY_LIMIT {
                    self.chats.pop_front();
                }
                self.chats.push_back(Chat {
                    revision: self.revision.saturating_add(1),
                    uid: uid.to_owned(),
                    group: group.to_owned(),
                    emoji: emoji.to_owned(),
                });
            }
            (false, "observe" | "cancelObserve", _) => {
                // View selection is carried on this connection. It does not modify the shared board.
                let observer = if action == "observe" {
                    args["index"].as_u64().map(|value| value as usize)
                } else {
                    None
                };
                return Ok(self.view_observing(index, team, data, observer));
            }
            _ => return Err(RuleError::bad_request("当前卫戍协议联合相位不接受该操作")),
        }
        self.changed();
        let mut view = self.view_observing(self.index(uid)?, team, data, observation(args));
        attach_golden_char_broadcast(&mut view, data, merge);
        attach_scene_notice(&mut view, data, notice);
        Ok(view)
    }

    fn change_mode(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        mode: &str,
        now: i64,
    ) -> Result<(), RuleError> {
        if mode == self.mode() {
            return Ok(());
        }
        let activity = self.activity();
        if !multi_mode(data, package, activity, mode, now) {
            return Err(RuleError::bad_request("无效的卫戍协议联合模式"));
        }
        season::refresh(state, package, data, now)?;
        let season = self.template().season(data)?;
        let config = &season["modeDataDict"][mode];
        let entry = state.get(&super::season::state_path(activity, &["mode", mode])).unwrap_or_default();
        if !super::season::mode_open(data, config, &entry, now) || entry["unlock"] != true {
            return Err(RuleError::bad_request("该卫戍协议模式未解锁"));
        }
        let mut rng = StdRng::seed_from_u64(self.seed);
        let stage = random_row(
            rows(season, "stageDatasDict")?
                .values()
                .filter(|row| list_has(&row["mode"], mode)),
            &mut rng,
        )?;
        let (boss, rounds) = schedule(data, season, mode, &mut rng)?;
        for seat in &mut self.seats {
            seat.run.mode_id = mode.to_owned();
            seat.run.stage_id = text(stage, "stageId").to_owned();
            seat.run.boss_id = boss.clone();
            seat.run.rounds = rounds.clone();
            seat.run.settlement =
                settlement::Terms::from_content(data, season, config)?;
            seat.ready = seat.run.uid == self.owner_uid;
        }
        Ok(())
    }

    fn finish_boss(&mut self, data: &AutoChessData, time: RunTime) -> Result<(), RuleError> {
        let season = self.template().season(data)?;
        let boss = self
            .boss
            .as_ref()
            .ok_or_else(|| RuleError::internal("缺少卫戍协议联合领袖战状态"))?;
        let victory = boss.hp == 0;
        let hp = i64::from(boss.team_hp);
        let layers = self
            .seats
            .iter()
            .filter(|seat| seat.alive())
            .map(|seat| i64::from(super::super::effects::active_bond_layers(&seat.run.economy)))
            .sum();
        let hidden = victory
            && self
                .seats
                .iter()
                .find(|seat| seat.alive())
                .is_some_and(|seat| can_enter_hidden(&seat.run, season, true, layers, hp));
        let shares = self.seats.iter().filter(|seat| seat.alive()).count() as i64;
        let mut position = 0;
        for (index, seat) in self.seats.iter_mut().enumerate() {
            if !seat.alive() {
                continue;
            }
            if let Some(history) = &mut seat.title_history {
                history.boss_damage = history
                    .boss_damage
                    .saturating_add(boss.damage_by_seat(index as u8));
                if !data.is_legacy() {
                    let max_hp = boss.initial_hp.max(0) as u64;
                    history.regulation.boss_max_hp =
                        history.regulation.boss_max_hp.saturating_add(max_hp);
                }
            }
            credit_boss_treasures(&mut seat.run, boss, enemy_instance_offset(index))?;
            seat.run
                .effects
                .finish_battle(season, &mut seat.run.economy)?;
            if victory {
                seat.run.pass_round = seat.run.round;
                let id = seat.run.rounds[&seat.run.round].boss_id.clone();
                let hidden = id != seat.run.boss_id;
                seat.run
                    .boss_record
                    .push(json!({"bossId": id, "isHiddenBoss": hidden}));
            }
            if hidden {
                seat.run.round += 1;
                seat.run.hp = hp / shares + i64::from(position < hp % shares);
                position += 1;
            } else {
                let code = if victory || !seat.run.boss_record.is_empty() {
                    3
                } else {
                    2
                };
                finish(&mut seat.run, time, code);
            }
        }
        if hidden {
            self.prepare_round(data, time.phase)?;
        } else {
            self.finalize(time.phase);
        }
        Ok(())
    }

    pub fn quit(&mut self, uid: &str, data: &AutoChessData, now: i64, business_now: i64) -> Result<(), RuleError> {
        let time = RunTime { phase: now, business: business_now };
        let index = self.index(uid)?;
        if !self.seats[index].alive() || self.phase.is_lobby() {
            return Ok(());
        }
        if self.template().season(data).is_err() {
            for seat in self.seats.iter_mut().filter(|seat| seat.alive()) {
                let code = if seat.run.boss_record.is_empty() {
                    1
                } else {
                    3
                };
                finish(&mut seat.run, time, code);
            }
            self.finalize(now);
            self.changed();
            return Ok(());
        }
        let others_alive = self.seats.iter().filter(|seat| seat.alive()).count() > 1;
        if others_alive && (self.matched || data.is_legacy()) && self.first_leave.is_none() {
            self.first_leave = Some(uid.to_owned());
        }
        let seat = &mut self.seats[index];
        seat.earns_rewards = !others_alive;
        finish(&mut seat.run, time, 1);
        if self.seats.iter().all(|seat| !seat.alive()) {
            self.finalize(now);
        } else if matches!(self.phase, RoomPhase::Battle | RoomPhase::HelpBattle) {
            self.advance_if_reported(data, time)?;
        } else if self.phase == RoomPhase::SpecialPreparation {
            if let Some(queue) = &self.special_queue {
                let current = usize::try_from(queue.curr_queue_index).ok()
                    .and_then(|cursor| queue.players_queue.get(cursor));
                if current.is_some_and(|entry| usize::from(entry.uid_index) == index) {
                    // 已退出席位不领超时奖励，立即开始下一席的选择时间。
                    self.pick_special(data, None, None, now)?;
                }
            } else if self.all_ready() {
                self.finish_special_preparation(data, now)?;
            }
        } else if self.all_ready() {
            match self.phase {
                RoomPhase::Loading => self.prepare_round(data, now)?,
                RoomPhase::Preparation => self.start_battle(data, time)?,
                _ => {}
            }
        }
        self.changed();
        Ok(())
    }

    pub fn battle_http(
        &mut self,
        state: &mut PlayerState,
        uid: &str,
        action: &str,
        args: &Value,
    ) -> Result<Value, RuleError> {
        let index = self.index(uid)?;
        let run = &mut self.seats[index].run;
        if self.phase.is_lobby() || text(args, "sceneId") != run.scene_id {
            if action == "multiBattleFinish" {
                tracing::warn!(round = run.round, phase = ?self.phase, reason = "scene_or_phase",
                    "卫戍联合战报拒绝");
            }
            return Err(RuleError::bad_request("卫戍协议场景不匹配"));
        }
        if action == "multiBattleStart" {
            if run.refresh_report_login(state) {
                self.changed();
            }
            return Ok(json!({"result": 0, "battleId": self.seats[index].run.battle_id}));
        }
        if let Err(error) = validate_finish_report(run, args) {
            // Log only an allow-listed stage, never transport contents or identifiers.
            tracing::warn!(round = run.round, phase = ?self.phase,
                reason = finish_report_rejection_stage(&error), "卫戍联合战报拒绝");
            return Err(error);
        }
        if !run.finished_log {
            run.finished_log = true;
            self.changed();
        }
        Ok(finish_report_response())
    }

    pub fn settle_player(
        &self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
    ) -> Result<Value, RuleError> {
        let index = self.index(uid)?;
        let seat = &self.seats[index];
        if seat.alive() {
            return Ok(json!({"result":6, "gameSettleData":null}));
        }
        let activity = self.activity();
        let receipt = ["dnExt", "autochess", "settlements", activity];
        let origin = settlement::cooperative_wire_origin(
            package, data, &seat.run, self.id(), self.scene_id(),
        );
        if let Some(value) = state
            .get(&receipt)
            .filter(|value| value["gameId"] == seat.run.scene_id)
        {
            return Ok(settlement::same_room_cooperative_response(&value, origin.as_ref()));
        }
        let first_leave = self.first_leave.as_deref() == Some(uid) || (self.matched && seat.idle_exit);
        let mut response = settlement::settle_cooperative(
            state, package, data, &seat.run, seat.earns_rewards, first_leave,
        )?;
        if !data.is_legacy() && seat.earns_rewards && seat.run.game_code == 3
            && data.active_version(now).is_some_and(|(active, _)| active == activity)
        {
            season::refresh(state, package, data, now)?;
        }
        let output = &mut response["gameSettleData"];
        let finished = self.phase == RoomPhase::Finished;
        output["gameFinished"] = json!(finished);
        // 换包后仍可按已保存的条款结算，但不能借用新包的称号目录。
        let titles = if let Some(season) = self.template().season(data).ok().filter(|_| finished) {
            let catalogue = &season["playerTitleDataDict"];
            if data.is_legacy() {
                let candidates: Vec<_> = self.seats.iter().map(Seat::title_candidate).collect();
                titles::award(catalogue, &candidates)
                    .into_iter()
                    .map(|title| title.into_iter().collect())
                    .collect()
            } else {
                let candidates: Vec<_> = self
                    .seats
                    .iter()
                    .map(|seat| seat.regulation_title_candidate(season))
                    .collect();
                titles::award_regulation(catalogue, &candidates)
            }
        } else {
            vec![Vec::new(); self.seats.len()]
        };
        output["teamInfo"] = json!(self.seats.iter().enumerate().map(|(position, member)| {
            json!({"uid":member.run.uid, "uidIndex":position, "channel":0, "passRound":member.run.pass_round,
                "gameCode": if member.alive() { 4 } else { member.run.game_code },
                "card": settlement::player_card(&member.run, member.trophy, &titles[position])})
        }).collect::<Vec<_>>());
        state.set_value(
            &receipt,
            settlement::cooperative_receipt(&response, self.id(), &seat.run.scene_id, origin.as_ref()),
        )?;
        state.set_value(
            &season::state_path(activity, &["scene", "lastMate"]),
            json!(self
                .member_ids()
                .filter(|other| *other != uid)
                .collect::<Vec<_>>()),
        )?;
        clear_team(state, activity)?;
        Ok(settlement::native_cooperative_response(response, origin.is_some()))
    }

    pub fn acknowledge_settlement(&mut self, uid: &str) -> Result<(), RuleError> {
        let index = self.index(uid)?;
        if !self.seats[index].settled {
            self.seats[index].settled = true;
            self.changed();
        }
        Ok(())
    }

    pub fn view(&self, index: usize, team: bool, data: &AutoChessData) -> Value {
        self.view_observing(index, team, data, None)
    }

    fn resolve_observer(&self, index: usize, requested: Option<usize>) -> Option<usize> {
        let target = requested?;
        let boss = self.boss.as_ref().filter(|_| self.phase == RoomPhase::Battle);
        let group = boss.and_then(|battle| battle.group_of(index));
        let available = |seat: usize| {
            seat != index && self.seats.get(seat).is_some_and(Seat::alive)
                && (group.is_none() || boss.and_then(|battle| battle.group_of(seat)) == group)
        };
        if available(target) {
            Some(target)
        } else if self.seats[index].alive() {
            None
        } else {
            (0..self.seats.len()).find(|&seat| available(seat))
        }
    }

    fn view_observing(
        &self,
        index: usize,
        team: bool,
        data: &AutoChessData,
        observer: Option<usize>,
    ) -> Value {
        let observer = self.resolve_observer(index, observer);
        let seat = &self.seats[index];
        let selected = observer.unwrap_or(index);
        let own = &seat.run;
        let mut view = own.view(team, data);
        // 全员退场时仍保留场景到达的最后一轮，个人战绩由各席独立投影。
        let view_round = self.seats.iter().map(|seat| seat.run.round).max().unwrap_or(own.round);
        let phase = serde_json::to_value(self.phase).expect("room phase");
        if team && self.phase.is_lobby() {
            view["scene"] = json!({});
        }
        view["phase"] = phase;
        let own_scene_lost = !team && observer.is_none() && match self.phase {
            RoomPhase::Battle if self.boss.is_none() => seat.waiting_after_self_report
                || seat.report.as_ref().is_some_and(|r| r.scene_lost),
            RoomPhase::HelpBattle => seat.report.as_ref().is_some_and(|r| r.scene_lost)
                || self.help.as_ref().is_some_and(|help| help.scene_lost.contains(&index)),
            _ => false,
        };
        if own_scene_lost {
            view["sceneLost"] = json!(true);
        }
        view["deadline"] = json!(self.deadline);
        if !team && self.phase == RoomPhase::Battle
            && super::super::data::is_regulation_version(&own.version_id)
        {
            if let Some(end) = self.boss.as_ref()
                .and_then(|boss| boss.normal_deadline(self.boss_started_at))
                .and_then(|deadline| boss_force_end_ts(data, &own.mode_id, view_round, deadline))
            {
                view["bossForceEndTs"] = json!(end);
            }
        }
        view["round"] = json!(view_round);
        view["current"] = json!(own.rounds.get(&view_round));
        view["seat"] = json!(index);
        view["ownerUid"] = json!(self.owner_uid);
        view["matchFlag"] = json!(self.match_open);
        view["modeRange"] = json!(self.match_range);
        view["revision"] = json!(self.revision);
        view["cooperative"] = json!(true);
        if !team && !self.delivered_beacon_gifts.is_empty() {
            let gifts: Vec<_> = self.delivered_beacon_gifts.iter()
                .filter(|gift| gift.recipient == Some(index))
                .collect();
            if !gifts.is_empty() {
                view["beaconGifts"] = json!(gifts);
            }
        }
        view["strategyUid"] = json!(
            self.seats[self.strategy_cursor.min(self.seats.len() - 1)]
                .run
                .uid
        );
        view["strategyCanSkip"] = json!(
            self.next_strategy()
                .is_some_and(|next| next != self.strategy_cursor)
                && !self.seats[self.strategy_cursor.min(self.seats.len() - 1)].passed_strategy
        );
        view["observer"] = json!(observer.map_or(-1, |index| index as i32));
        view["economy"] = json!(self.seats[selected].run.economy);
        view["observationSeat"] = json!(selected);
        if !seat.alive() {
            // 已出局的观战者可能未参与后续机变，全场效果以存活席为准。
            if let Some(active) = self.seats.iter().find(|seat| seat.alive()) {
                view["globalBattleEffects"] = json!(active.run.effects.global_battle_effects());
            }
        }
        view["specialPreparation"] = json!(self
            .special_queue
            .as_ref()
            .or(self.seats[selected].run.special_preparation.as_ref()));
        view["seats"] = json!(self
            .seats
            .iter()
            .enumerate()
            .map(|(seat_index, seat)| {
                let mut player = seat.run.view(false, data);
                if seat_index != index {
                    player["selfChoice"] = Value::Null;
                }
                player["ready"] = json!(seat.ready);
                player["finished"] = json!(!seat.alive());
                player["reported"] = json!(seat.report.is_some());
                player["bossDamage"] = json!(self.boss.as_ref().map_or(0, |boss|
                    boss.damage_by_seat(seat_index as u8).min(i32::MAX as u64)));
                player["helpReported"] = json!(self.help.as_ref().is_some_and(|help| help.done(seat_index)));
                player["trophy"] = json!(seat.trophy);
                player["passedStrategy"] = json!(seat.passed_strategy);
                player
            })
            .collect::<Vec<_>>());
        // 常规领袖休整还没有战斗实例，隐秘休整则需保留上一战历史补帧。
        if matches!(self.phase, RoomPhase::Preparation | RoomPhase::SpecialPreparation)
            && own.rounds.get(&view_round).is_some_and(|round| !round.boss_id.is_empty())
        {
            let hp = self.seats.iter().enumerate().filter(|(_, seat)| seat.alive())
                .map(|(i, seat)| seat.run.hp.saturating_add(self.pending_protection.get(&i).copied().unwrap_or(0)))
                .sum::<i64>();
            view["bossTeamHp"] = json!(hp);
        } else if let Some(boss) = &self.boss {
            view["bossTeamHp"] = json!(boss.team_hp);
        }
        view["boss"] = self.boss.as_ref().map(|boss| json!({
            "history":boss.history_for(index as u8), "lastSavedStep":boss.last_saved_step(),
            "hp":boss.initial_hp,
        })).unwrap_or(Value::Null);
        // 领袖开战后，退出席仍属于原始部署，不能重排其他席位的组号和敌波归属。
        view["groups"] = match self.boss.as_ref().filter(|_| self.phase == RoomPhase::Battle) {
            Some(boss) => json!(boss.deployment_groups()),
            None => json!(self.groups()),
        };
        if let Some(help) = self.help.as_ref() {
            let players = help
                .defenders
                .iter()
                .map(|&index| json!({
                    "seat": index,
                    "characters": self.seats[index].report.as_ref().map(|report| &report.characters),
                }))
                .collect::<Vec<_>>();
            view["help"] = json!({
                "players": players,
                "enemies": help.enemies,
            });
        }
        view
    }
}

impl HelpRound {
    fn done(&self, index: usize) -> bool {
        self.reports.contains_key(&index) || self.scene_lost.contains(&index)
    }

    fn reported_enemy(&self, value: &Value) -> Option<&HelpEnemy> {
        self.enemies.iter().find(|enemy| {
            value["instanceId"].as_i64() == Some(i64::from(enemy.instance_id))
                && value["ownerIndex"].as_u64() == Some(enemy.owner_index as u64)
                && value["enemyId"].as_str() == Some(enemy.enemy_id.as_str())
                && value["token"].as_bool() == Some(enemy.token)
        })
    }

    fn read_escaped(&self, raw: &Value) -> Result<Vec<i32>, RuleError> {
        let mut ids = BTreeSet::new();
        for value in raw
            .as_array()
            .ok_or_else(|| RuleError::bad_request("缺少卫戍协议联防战报"))?
        {
            self.reported_enemy(value)
                .filter(|enemy| ids.insert(enemy.instance_id))
                .ok_or_else(|| RuleError::bad_request("无效的卫戍协议联防漏怪实例"))?;
        }
        Ok(ids.into_iter().collect())
    }

    fn record_kills(
        &mut self, reporter: usize, raw: &Value, escaped: &[i32], seats: &[Seat], track_titles: bool,
    ) {
        let mut known_attackers = BTreeMap::new();
        let mut deployed_attackers = BTreeMap::new();
        let mut offset = 0i32;
        for &index in &self.defenders {
            let economy = &seats[index].run.economy;
            let ids = economy
                .characters
                .keys()
                .chain(economy.equipment.keys())
                .chain(economy.positions.keys());
            for id in ids.clone() {
                known_attackers.insert(id.saturating_add(offset), index);
            }
            for (&id, position) in &economy.positions {
                if economy.board_cells.battlefield.contains(&position.position) {
                    deployed_attackers.insert(id.saturating_add(offset), index);
                }
            }
            // Match SeatBoard::rebase_instances, which appends the second defence
            // board's combat instances beyond the first board's IDs.
            offset = offset.saturating_add(ids.copied().max().unwrap_or(0));
        }
        let mut title_owners = BTreeMap::new();
        let mut bounty_owners = BTreeMap::new();
        for record in raw.as_array().into_iter().flatten() {
            let Some(killer) = record["killerIndex"]
                .as_u64()
                .and_then(|id| usize::try_from(id).ok())
            else {
                continue;
            };
            let Some(enemy) = self.reported_enemy(&record["enemy"]) else {
                continue;
            };
            let Some(attacker) = record["attackerInstanceId"]
                .as_i64()
                .and_then(|id| i32::try_from(id).ok())
            else {
                continue;
            };
            if !self.defenders.contains(&killer)
                || record["enemy"]["special"].as_bool().is_some_and(|special| special != enemy.special)
                || escaped.binary_search(&enemy.instance_id).is_ok()
            {
                continue;
            }
            let source = record["damageSource"].as_u64();
            let record_owner = |owners: &mut BTreeMap<i32, Option<usize>>| {
                let owner = owners.entry(enemy.instance_id).or_insert(Some(killer));
                if *owner != Some(killer) {
                    *owner = None;
                }
            };
            if track_titles && matches!((source, attacker), (Some(1 | 2), 1..) | (Some(3), -1..))
                && known_attackers.get(&attacker).is_none_or(|&owner| owner == killer)
            {
                record_owner(&mut title_owners);
            }
            // 称号允许无法映射到棋子的伤害来源，发放赏金则必须确认部署实例。
            if !enemy.token && attacker > 0 && matches!(source, Some(0..=3))
                && deployed_attackers.get(&attacker) == Some(&killer)
            {
                record_owner(&mut bounty_owners);
            }
        }
        if track_titles {
            bounty_owners.retain(|id, killer| title_owners.get(id).is_none_or(|owner| owner == killer));
            let mut totals = BTreeMap::new();
            for killer in title_owners.into_values().flatten() {
                *totals.entry(killer).or_default() += 1;
            }
            self.kill_totals.insert(reporter, totals);
        }
        let kills: BTreeMap<_, _> = help_bounties(seats)
            .filter_map(|(id, _)| bounty_owners.get(&id).copied().flatten().map(|killer| (id, killer)))
            .collect();
        if !kills.is_empty() {
            self.bounty_kills.insert(reporter, kills);
        }
    }
}

fn help_bounties(seats: &[Seat]) -> impl Iterator<Item = (i32, i32)> + '_ {
    seats.iter().enumerate()
        .filter(|(_, seat)| !seat.run.bounties.is_empty())
        .flat_map(|(origin, seat)| {
            spawn_ids(&seat.run, origin).filter_map(move |(id, _, spawn)| {
                let effect = spawn.bounty(&seat.run.bounties)?;
                (!effect.reward_on_victory).then_some((id, i32::from(effect.coin)))
            })
        })
}

fn missed_bounty_value(
    season: &Value,
    run: &Run,
    index: usize,
    escaped: &BTreeSet<i32>,
    selected: &BTreeSet<i32>,
) -> u64 {
    let values: BTreeMap<_, _> = run
        .bounties
        .iter()
        .filter(|row| selected.contains(&row.effect_instance_id) && row.active(run.round))
        .filter_map(|row| {
            Some((
                row.effect_instance_id,
                season["effectInfoDataDict"][&row.effect.effect_id]["enemyPrice"].as_u64()?,
            ))
        })
        .collect();
    spawn_ids(run, index)
        .filter(|(id, _, _)| escaped.contains(id))
        .filter_map(|(_, _, spawn)| values.get(&spawn.effect_instance_id))
        .sum()
}

fn observation(args: &Value) -> Option<usize> {
    args["observer"]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
}

pub(super) fn escaped_tokens(data: &AutoChessData, args: &Value, seat: usize, ordinary: usize) -> Result<Vec<i32>, RuleError> {
    let Some(tokens) = args["escapedTokens"].as_array().filter(|tokens| !tokens.is_empty()) else {
        return Ok(Vec::new());
    };
    let total = ordinary + tokens.len();
    let mut ordinals = BTreeSet::new();
    let identifiers: BTreeSet<_> = rows(&data.shared, "randomEnemyAttributeDict")?.values()
        .filter_map(|row| row["extraEnemyIdentifier"].as_i64().filter(|&id| id > 0)).collect();
    // 高 16 位是衍生敌人标识，低两字节分别是漏怪序号和原席。
    read_escaped(&args["escapedTokens"], |id| {
        let ordinal = ((id >> 8) & 255) as usize;
        (id & 255) as usize == seat && total <= 255 && (1..=total).contains(&ordinal)
            && identifiers.contains(&i64::from(id >> 16)) && ordinals.insert(ordinal)
    })
}

fn read_escaped(raw: &Value, mut known: impl FnMut(i32) -> bool) -> Result<Vec<i32>, RuleError> {
    let mut ids = BTreeSet::new();
    raw.as_array()
        .ok_or_else(|| RuleError::bad_request("缺少卫戍协议战报"))?
        .iter()
        .map(|value| {
            value.as_i64()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|&id| known(id) && ids.insert(id))
                .ok_or_else(|| RuleError::bad_request("无效的卫戍协议漏怪实例"))
        })
        .collect()
}

fn spawn_ids(run: &Run, index: usize) -> impl Iterator<Item = (i32, i32, &EnemyPlan)> {
    let base = enemy_instance_offset(index);
    run.enemy_plan
        .iter()
        .filter(|row| row.round == run.round)
        .flat_map(|row| std::iter::repeat_n(row, usize::from(row.count)))
        .enumerate()
        .map(move |(position, row)| {
            let original = position as i32 + 1;
            (base + original, original, row)
        })
}

fn enemy_instance_offset(index: usize) -> i32 {
    2048 * index as i32
}

fn trophy_level(points: i64, regulation: bool) -> usize {
    // PRTS《卫戍协议·规程》r458404，序列 I 的成就奖杯从 0 杯起分八档。
    let thresholds: &[i64] = if regulation {
        &[10, 30, 60, 100, 150, 200, 300]
    } else {
        &[10, 30, 60, 100]
    };
    thresholds.partition_point(|&threshold| threshold <= points)
}

fn match_time(data: &AutoChessData) -> i64 {
    data.shared["constData"]["matchTimeMax"]
        .as_f64()
        .map_or(120, |seconds| seconds as i64)
        .max(1)
}

// A sealed NPC evaluator must produce the same ordinals the native result uses.
// These reports are fixtures for the settlement seam, not an NPC simulation.
#[cfg(test)]
#[test]
#[ignore = "requires the installed regulation package"]
fn help_wave_preserves_leak_ordinal_for_each_seat_role() {
    let package = Package::open(std::env::var_os("DTNEXT_ASSIST_TEST_PACKAGE").unwrap()).unwrap();
    let data = AutoChessData::load(&package).unwrap();
    let now = 1_797_616_273;
    let (activity, version) = data.active_version(now).unwrap();
    let season = data.season(activity, version).unwrap();
    let mode_id = "mode_multi_normal";
    let make_seat = |uid: &str| {
        let mut state = PlayerState::default_minimal();
        state.set_value(&season::state_path(activity, &["chessSquad"]), json!({})).unwrap();
        let mut run = compose_run(
            &mut state, &package, &data, uid, now, activity, version, season,
            &season["modeDataDict"][mode_id],
            &json!({"modeId": mode_id, "serverAddress": "127.0.0.1:1"}),
            RunIdentity {
                seed: 13,
                team_id: "test-team".into(),
                team_token: "test-team-unused".into(),
                scene_id: format!("test-scene-{uid}"),
                scene_token: "test-scene-unused".into(),
                battle_id: format!("test-battle-{uid}"),
            },
            true,
        ).unwrap();
        run.phase = Phase::Battle;
        load_enemies(&mut run, &json!({"roundEnemies": [
            {"round": 2, "enemyType": 0, "enemyKey": "excluded", "actionIndex": 0, "count": 1},
            {"round": 1, "enemyType": 0, "enemyKey": "repeated", "actionIndex": 0, "count": 2},
            {"round": 1, "enemyType": 0, "enemyKey": "next", "actionIndex": 1, "count": 1}
        ]})).unwrap();
        Seat::new(run, false, 0)
    };

    // Exercise both directions: the second seat may supply the leak OR defend.
    for (leaker, defender, room_instance) in [(1, 0, 2050), (0, 1, 2)] {
        let mut room = Room {
            seed: 13,
            owner_uid: "fixture-human".into(),
            phase: RoomPhase::Battle,
            deadline: now + 45,
            auto_match: false,
            match_range: 0,
            match_open: false,
            revision: 0,
            strategy_cursor: 0,
            seats: vec![make_seat("fixture-human"), make_seat("fixture-npc")],
            boss: None,
            help: None,
            pending_protection: BTreeMap::new(),
            pending_beacon_gifts: Vec::new(),
            delivered_beacon_gifts: Vec::new(),
            special_queue: None,
            disbanded: false,
            chats: VecDeque::new(),
            first_leave: None,
            matched: false,
            combat_limits: BTreeMap::from([(1, 45)]),
            boss_started_at: 0,
        };
        room.seats[leaker].report = Some(RoundReport {
            escaped: vec![2],
            ..RoundReport::default()
        });
        room.advance_if_reported(&data, RunTime::socket(&Value::Null, now)).unwrap();
        assert!(room.help.is_none(), "must wait for both seats");
        room.seats[defender].report = Some(RoundReport::default());
        room.advance_if_reported(&data, RunTime::socket(&Value::Null, now)).unwrap();

        assert!(matches!(room.phase, RoomPhase::HelpBattle));
        let help = room.help.unwrap();
        assert_eq!(help.defenders, vec![defender]);
        assert_eq!(help.enemies.len(), 1);
        let enemy = &help.enemies[0];
        assert_eq!(enemy.enemy_id, "repeated");
        assert_eq!(enemy.owner_index, leaker);
        assert_eq!(enemy.instance_id, room_instance);
        assert!(!enemy.token);
    }
}

/// Base table evidence only: these frames do not include skills, gear,
/// potential, cultivation, or combat effects, and do not imply a hit time.
#[cfg(feature = "stronghold-npc-lab")]
#[derive(Debug)]
pub struct LabFighterBase {
    pub chess_id: String,
    pub character_id: String,
    pub template_id: Option<String>,
    pub phase: u8,
    pub level: u16,
    pub skill_index: u8,
    pub skill_level: u8,
    pub potential_rank: u8,
    pub module_id: Option<String>,
    pub module_level: u8,
    pub cultivation: Option<String>,
    pub lower: LabBaseFrame,
    pub upper: LabBaseFrame,
}

#[cfg(feature = "stronghold-npc-lab")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabBaseFrame {
    pub level: u16,
    pub attack: u32,
    pub max_hp: u32,
    pub block: u8,
    pub base_attack_interval: f32,
}

// A bounded opening planner for the disabled independent-seat experiment.
// Invoke only on a test room, where the caller has identified a separate AI seat.
#[cfg(feature = "stronghold-npc-lab")]
impl Room {
    /// Look up release base frames for the actual deployed AI instance.
    /// Unevaluated loadout is explicit; callers cannot pass this as damage.
    pub fn lab_deployed_fighter_base(
        &self,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        instance: i32,
    ) -> Option<LabFighterBase> {
        use super::super::chess_pool::{definition, ordinal};

        let seat = self.seats.get(self.index(uid).ok()?)?;
        if uid == self.owner_uid || !seat.alive() || self.phase != RoomPhase::Preparation
            || data.is_legacy()
        {
            return None;
        }
        let economy = &seat.run.economy;
        let unit = economy.characters.get(&instance)?;
        let position = economy.positions.get(&instance)?;
        if !economy.board_cells.battlefield.contains(&position.position) {
            return None;
        }
        let season = self.template().season(data).ok()?;
        let chess_id = &unit.chess_id;
        let normal = season["chessNormalIdLookupDict"][chess_id]
            .as_str().unwrap_or(chess_id);
        if !season["charShopChessDatas"][normal].is_object()
            || !season["diyChessDict"][normal].is_null()
        {
            return None;
        }
        let slot = &seat.run.squad[normal];
        if !slot["assistInfo"].is_null() || slot["diyBackupChessId"].as_str()? != "" {
            return None;
        }
        let status = &season["charChessDataDict"][chess_id]["status"];
        let phase = u8::try_from(ordinal(&status["evolvePhase"], "PHASE_")?).ok()?;
        let level = u16::try_from(status["charLevel"].as_u64()?).ok()?;
        let character = slot["charId"].as_str()?;
        let template = slot["tmplId"].as_str()?;
        let phase_row = definition(package, character, template)?
            .list("Phases")?.table(usize::from(phase))?;

        let mut lower: Option<LabBaseFrame> = None;
        let mut upper = None;
        let mut previous = 0;
        for frame in phase_row.records("AttributesKeyFrames") {
            let frame_level = u16::try_from(frame.i64("Level")?).ok()?;
            if frame_level <= previous {
                return None;
            }
            previous = frame_level;
            let fields = frame.table("Data")?;
            let interval = fields.f32("BaseAttackTime")?;
            if !interval.is_finite() || interval <= 0.0 {
                return None;
            }
            let sample = LabBaseFrame {
                level: frame_level,
                attack: u32::try_from(fields.i64("Atk")?).ok()?,
                max_hp: u32::try_from(fields.i64("MaxHp")?).ok()?,
                block: u8::try_from(fields.i64("BlockCnt")?).ok()?,
                base_attack_interval: interval,
            };
            if frame_level <= level {
                lower = Some(sample);
            }
            if frame_level >= level {
                upper = Some(sample);
                break;
            }
        }

        let nonempty = |value: &str| (!value.is_empty()).then(|| value.to_owned());
        let byte = |value: &Value| u8::try_from(value.as_u64()?).ok();
        Some(LabFighterBase {
            chess_id: chess_id.clone(),
            character_id: character.to_owned(),
            template_id: nonempty(template),
            phase,
            level,
            skill_index: byte(&slot["skillIndex"])?,
            skill_level: byte(&status["skillLevel"])?,
            potential_rank: byte(&slot["potentialRank"])?,
            module_id: nonempty(slot["currentEquip"].as_str()?),
            module_level: byte(&status["equipLevel"])?,
            cultivation: nonempty(slot["cultivateEffect"].as_str()?),
            lower: lower?,
            upper: upper?,
        })
    }

    pub fn lab_prepare_opening_piece(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
        deployment_cells: &[i32],
    ) -> Result<Option<(crate::autochess::economy::Character, crate::autochess::economy::Position)>, RuleError> {
        let index = self.index(uid)?;
        let seat = &self.seats[index];
        let economy = &seat.run.economy;
        let season = self.template().season(data)?;
        // Intentionally handle only the first unit. Do not replace a token-bearing
        // layout with a partial character-only snapshot, or guess about merges.
        if self.phase != RoomPhase::Preparation || uid == self.owner_uid || !seat.alive()
            || seat.ready || self.deadline <= now || data.is_legacy()
            || !economy.characters.is_empty() || !economy.overflow_character_rewards.is_empty()
            || economy.deployment_count() > 0 || economy.max_deployment(season) == 0
        {
            return Ok(None);
        }
        // The caller supplies terrain-compatible cells from the sealed field plan;
        // the existing board still owns bounds and the usual placement checks.
        let Some(cell) = deployment_cells.iter().copied()
            .find(|cell| economy.board_cells.battlefield.contains(cell))
        else {
            return Ok(None);
        };
        let Some(offer) = economy.goods.values()
            .filter(|offer| offer.price >= 0 && offer.price <= economy.coin
                && season["charShopChessDatas"][&offer.chess_id].is_object()
                && season["diyChessDict"][&offer.chess_id].is_null())
            .min_by_key(|offer| (offer.price, offer.slot_id))
            .cloned()
        else {
            return Ok(None);
        };

        let mut args = json!({
            "serverId": seat.run.scene_id,
            "serverToken": seat.run.scene_token,
            "slotId": offer.slot_id,
            "isSpecial": false,
        });
        self.socket(state, package, data, uid, now, "shopBuy", &args)?;
        let economy = &self.seats[index].run.economy;
        let unit = economy.characters.values().find(|unit| unit.chess_id == offer.chess_id)
            .ok_or_else(|| RuleError::internal("opening purchase did not enter the seat reserve"))?
            .clone();
        let pose = crate::autochess::economy::Position {
            inst_id: unit.inst_id, position: cell, direction: 0, chess_type: offer.chess_type,
        };
        args["positions"] = json!([pose]);
        args["deployCount"] = json!(1);
        self.socket(state, package, data, uid, now, "changePosition", &args)?;
        let placed = *self.seats[index].run.economy.positions.get(&unit.inst_id)
            .filter(|position| position.position == cell)
            .ok_or_else(|| RuleError::internal("opening purchase did not reach the selected cell"))?;
        Ok(Some((unit, placed)))
    }
}


#[cfg(feature = "stronghold-npc-lab")]
#[test]
#[ignore = "requires the installed regulation package"]
fn independent_opening_piece_uses_room_rules() {
    let package = Package::open(std::env::var_os("DTNEXT_ASSIST_TEST_PACKAGE").unwrap()).unwrap();
    let data = AutoChessData::load(&package).unwrap();
    let now = 1_797_616_273;
    let (activity, version) = data.active_version(now).unwrap();
    let season = data.season(activity, version).unwrap();
    let mode_id = "mode_multi_normal";
    let make_seat = |uid: &str| {
        let mut state = PlayerState::default_minimal();
        super::super::chess_pool::sync(&mut state, &package, &data, activity, version).unwrap();
        let run = compose_run(
            &mut state, &package, &data, uid, now, activity, version, season,
            &season["modeDataDict"][mode_id],
            &json!({"modeId": mode_id, "serverAddress": "127.0.0.1:1"}),
            RunIdentity {
                seed: 13,
                team_id: "test-team".into(),
                team_token: "test-team-unused".into(),
                scene_id: format!("test-scene-{uid}"),
                scene_token: format!("test-scene-token-{uid}"),
                battle_id: format!("test-battle-{uid}"),
            },
            true,
        ).unwrap();
        Seat::new(run, false, 0)
    };
    let mut room = Room {
        seed: 13,
        owner_uid: "fixture-human".into(),
        phase: RoomPhase::Loading,
        deadline: now + 45,
        auto_match: false,
        match_range: 0,
        match_open: false,
        revision: 0,
        strategy_cursor: 0,
        seats: vec![make_seat("fixture-human"), make_seat("fixture-npc")],
        boss: None,
        help: None,
        pending_protection: BTreeMap::new(),
        pending_beacon_gifts: Vec::new(),
        delivered_beacon_gifts: Vec::new(),
        special_queue: None,
        disbanded: false,
        chats: VecDeque::new(),
        first_leave: None,
        matched: false,
        combat_limits: BTreeMap::from([(1, 45)]),
        boss_started_at: 0,
    };
    room.prepare_round(&data, now).unwrap();
    assert!(room.phase == RoomPhase::Preparation);
    let mut state = PlayerState::default_minimal();
    room.seats[0].ready = true;
    let human = serde_json::to_value(&room.seats[0]).unwrap();
    let bot = &room.seats[1].run.economy;
    assert!(bot.characters.is_empty());
    let coin_before = bot.coin;
    let offers = bot.goods.clone();
    let cell = *bot.board_cells.battlefield.first().unwrap();
    assert!(room.lab_prepare_opening_piece(&mut state, &package, &data, "fixture-human", now, &[cell]).unwrap().is_none());
    assert!(room.lab_prepare_opening_piece(&mut state, &package, &data, "fixture-npc", now, &[-999]).unwrap().is_none());
    assert_eq!(room.seats[1].run.economy.coin, coin_before);
    let (unit, pose) = room.lab_prepare_opening_piece(&mut state, &package, &data, "fixture-npc", now, &[cell]).unwrap().unwrap();
    let bot = &room.seats[1].run.economy;
    let offer = offers.values()
        .find(|offer| offer.chess_id == unit.chess_id && !bot.goods.contains_key(&offer.slot_id))
        .unwrap();
    assert_eq!(bot.coin, coin_before - offer.price);
    assert_eq!(pose.inst_id, unit.inst_id);
    assert_eq!(pose.position, cell);
    assert_eq!(bot.deployment_count(), 1);
    assert_eq!(serde_json::to_value(&room.seats[0]).unwrap(), human);
    let normal = season["chessNormalIdLookupDict"][&unit.chess_id].as_str().unwrap_or(&unit.chess_id);
    assert!(room.lab_deployed_fighter_base(&package, &data, "fixture-human", unit.inst_id).is_none());
    assert!(room.lab_deployed_fighter_base(&package, &data, "fixture-npc", i32::MAX).is_none());
    let base = room.lab_deployed_fighter_base(&package, &data, "fixture-npc", unit.inst_id).unwrap();
    assert_eq!(base.chess_id, unit.chess_id);
    let slot = &room.seats[1].run.squad[normal];
    assert_eq!(base.character_id, slot["charId"].as_str().unwrap());
    assert_eq!(base.template_id.as_deref(), None);
    assert_eq!((base.phase, base.level, base.skill_index, base.skill_level), (1, 55, 0, 4));
    assert_eq!((base.potential_rank, base.cultivation.as_deref()), (0, None));
    assert_eq!(base.module_id.as_deref(), Some(slot["currentEquip"].as_str().unwrap()));
    assert_eq!(base.module_level, 0);
    assert_eq!((base.lower.level, base.lower.attack, base.lower.block), (1, 407, 2));
    assert_eq!((base.upper.level, base.upper.attack, base.upper.block), (70, 551, 2));
    assert!(base.upper.max_hp > base.lower.max_hp);
    assert!(base.lower.base_attack_interval > 0.0);
    Room::refresh_character_stock(&mut room.seats, 0, season);
    assert_eq!(room.seats[0].run.economy.shared_character_copies().get(normal), Some(&1));
    assert_eq!(serde_json::to_value(&room.seats[0]).unwrap(), human);

    // Check the shared-pool observer with a separate fixture DIY instance.
    let diy_id = season["diyChessDict"].as_object().unwrap().keys().next().unwrap();
    let mut diy = unit.clone();
    diy.inst_id = i32::MAX;
    diy.chess_id.clone_from(diy_id);
    room.seats[1].run.economy.characters.insert(diy.inst_id, diy);
    Room::refresh_character_stock(&mut room.seats, 0, season);
    assert!(!room.seats[0].run.economy.shared_character_copies().contains_key(diy_id));
    assert!(room.lab_prepare_opening_piece(&mut state, &package, &data, "fixture-npc", now, &[cell]).unwrap().is_none());
}
