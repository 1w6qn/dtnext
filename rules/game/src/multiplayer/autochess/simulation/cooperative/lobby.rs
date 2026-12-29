use super::*;

fn admit(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    uid: &str,
    now: i64,
    args: &Value,
    identity: RunIdentity,
    invited: bool,
) -> RuleResult<Seat> {
    let activity = text(args, "activityId");
    let mode = text(args, "modeId");
    RuleError::reject_if(
        !multi_mode(data, package, activity, mode, now),
        "当前卫戍协议模式不可联合",
    )?;
    season::check_entry(state, activity)?;
    let (active, version) = season::active_version(data, now)?;
    if let Some(run) = Run::read(state, activity)? {
        RuleError::reject_if(
            !run.stale_lobby(data, version),
            "请先结束当前卫戍协议个人模拟",
        )?;
        state.remove_value(&Run::path(activity))?;
        clear_team(state, activity)?;
    }
    season::refresh(state, package, data, now)?;
    let content = data
        .season(active, version)
        .or_internal("missing AutoChess season")?;
    let config = &content["modeDataDict"][mode];
    let entry = state
        .get(&season::state_path(active, &["mode", mode]))
        .unwrap_or_default();
    if !season::mode_open(data, config, &entry, now) || (!invited && entry["unlock"] != true) {
        return Err(RuleError::bad_request("当前卫戍协议模式不可进入"));
    }
    RuleError::reject_if(
        state.get_i64_or_zero(&season::state_path(active, &["match", "bannedUntilTs"]))
            > args["phaseNow"].as_i64().unwrap_or(now),
        "当前处于卫戍协议匹配限制",
    )?;
    let trophy = state.get_i64_or_zero(&season::state_path(active, &["trophyNum"]));
    let run = compose_run(
        state, package, data, uid, now, active, version, content, config, args, identity, true,
    )?;
    let mut seat = Seat::new(run, false, trophy);
    seat.release_hint = ReleaseHint::read(&args["releaseHint"]);
    Ok(seat)
}

fn replaceable_queue(phase: RoomPhase, auto_match: bool, members: usize) -> bool {
    phase == RoomPhase::Matching && auto_match && members == 1
}

impl Room {
    pub fn new(
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
        args: &Value,
        identity: RunIdentity,
        auto_match: bool,
    ) -> RuleResult<Self> {
        let seed = identity.seed;
        let range = int(args, "matchOpt");
        RuleError::reject_if(
            !(0..=1).contains(&range) || text(args, "serverAddress").is_empty(),
            "无效的卫戍协议匹配配置",
        )?;
        let mut seat = admit(state, package, data, uid, now, args, identity, false)?;
        seat.ready = true;
        seat.search_range = auto_match.then_some(range);
        let now = args["phaseNow"].as_i64().unwrap_or(now);
        let (phase, deadline) = if auto_match {
            (RoomPhase::Matching, now.saturating_add(data.match_seconds()))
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
        let regulation = self.template().is_regulation();
        let level = trophy_level(trophy, regulation);
        self.seats.iter().all(|seat| {
            let option = if seat.run.uid == self.owner_uid {
                Some(i64::from(self.match_range))
            } else {
                seat.search_range
            };
            option.is_none_or(|opt| {
                (opt == 0 && range == 0)
                    || trophy_level(seat.trophy, regulation).abs_diff(level) <= 1
            })
        })
    }

    pub fn player_trophy(state: &mut PlayerState, activity: &str) -> i64 {
        state.get_i64_or_zero(&season::state_path(activity, &["trophyNum"]))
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
    ) -> RuleResult<i64> {
        let invited = search_range.is_none();
        if !invited {
            // 私人邀请允许进大厅查看版本冲突，随机匹配不能补满冲突房间。进入简报前须复核全员版本。
            let expected = self.expected_release(Some(package));
            if ReleaseHint::read(release_hint)
                .is_some_and(|hint| hint.conflicts(&expected).next().is_some())
            {
                return Ok(4);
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
            self.preflight(package, data)?;
            self.start_briefing(
                package,
                data,
                RunTime {
                    phase: phase_now,
                    business: now,
                },
            )?;
        }
        self.changed();
        Ok(0)
    }

    pub fn team(&self, uid: &str) -> RuleResult<Value> {
        Ok(self.seats[self.index(uid)?].run.team_info())
    }

    pub fn pending_match(&self, uid: &str) -> RuleResult<bool> {
        // 自建同盟停止搜寻后，留下的补位者已是正式成员，后续搜寻不再等待领票。
        let seat = &self.seats[self.index(uid)?];
        Ok(self.phase == RoomPhase::Matching && seat.search_range.is_some())
    }

    pub fn match_result(&self, uid: &str) -> RuleResult<Value> {
        Ok(
            json!({"result": 0, "team": if self.pending_match(uid)? { Value::Null } else { self.team(uid)? }}),
        )
    }

    // 切换模式只可替换未匹配的单人队列，不能覆盖共享大厅或战斗。
    pub fn can_replace_unmatched_queue(&self, uid: &str) -> bool {
        !self.disbanded
            && self.owner_uid == uid
            && replaceable_queue(self.phase, self.auto_match, self.seats.len())
    }

    pub fn cancel_queue(&mut self, uid: &str, now: i64) -> RuleResult<bool> {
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

    pub(super) fn remove_lobby_member(&mut self, uid: &str, now: i64) -> RuleResult {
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

    pub(super) fn to_building(&mut self, now: i64) {
        for seat in &mut self.seats {
            seat.search_range = None;
        }
        self.phase = RoomPhase::Building;
        self.deadline = now.saturating_add(BUILDING_TTL_SECONDS);
    }

    pub(super) fn change_mode(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        mode: &str,
        now: i64,
    ) -> RuleResult {
        if mode == self.mode() {
            return Ok(());
        }
        let activity = self.activity();
        RuleError::reject_if(
            !multi_mode(data, package, activity, mode, now),
            "无效的卫戍协议联合模式",
        )?;
        season::refresh(state, package, data, now)?;
        let season = self.template().season(data)?;
        let config = &season["modeDataDict"][mode];
        let entry = state
            .get(&super::super::season::state_path(activity, &["mode", mode]))
            .unwrap_or_default();
        RuleError::reject_if(
            !super::super::season::mode_open(data, config, &entry, now) || entry["unlock"] != true,
            "该卫戍协议模式未解锁",
        )?;
        let mut rng = StdRng::seed_from_u64(self.seed);
        let (stage, boss, rounds) = schedule(data, season, mode, &mut rng)?;
        for seat in &mut self.seats {
            seat.run.mode_id = mode.to_owned();
            seat.run.stage_id.clone_from(&stage);
            seat.run.boss_id = boss.clone();
            seat.run.rounds = rounds.clone();
            seat.run.settlement = settlement::Terms::from_content(data, season, config)?;
            seat.ready = seat.run.uid == self.owner_uid;
        }
        Ok(())
    }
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
