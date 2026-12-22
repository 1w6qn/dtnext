mod execution {
    use super::*;

    macro_rules! mission_templates {
    ($($name:ident),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
        pub enum MissionTemplate { $($name),+ }

        impl MissionTemplate {
            pub(super) fn parse(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($name) => Some(Self::$name),)+
                    _ => None,
                }
            }

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$name => stringify!($name),)+ }
            }
        }
    };
}

    mission_templates! {
        BoostPotential, SquadFormation, ChangeSquadName, EditBusinessCard, SetBuildingAssist,
        SendClue, VisitBuilding, RecoverCharBaseAp, NormalGacha, BoostNormalGacha, BuyShopItem,
        DiyComfort, ManufactureItem, DeliveryOrder, WorkshopSynthesis, UpgradeSkill,
        ReceiveSocialPoint, GainIntimacy, UpgradeSpecialization, AccelerateOrder,
        StartInfoShare, WorkshopExBonus, CompleteBreakReward, GainTeamChar, SetAssistCharList,
        EvolveChar, UpgradeChar, CompleteMainStage, CompleteStage, CompleteAnyStage,
        CompleteStageAnyType, StageWithAssistChar, StageWithReplay, TakeOverReplay,
        CompleteCampaign, StageWithEnemyKill, BattleWithEnemyKill, EnemyKillInAnyStage,
        CostAp, Rlv2SettleGame, Rlv2SettleGameTimes,
    }

    pub struct MissionExecutor<'a> {
        state: &'a mut PlayerState,
        package: &'a Package,
        index: Arc<MissionIndex>,
        external: fn(&Package, &MissionDef) -> bool,
    }

    impl<'a> MissionExecutor<'a> {
        pub fn new(state: &'a mut PlayerState, package: &'a Package) -> Self {
            Self {
                state,
                package,
                index: mission_index(package),
                external: |_, _| false,
            }
        }

        pub fn excluding(mut self, external: fn(&Package, &MissionDef) -> bool) -> Self {
            self.external = external;
            self
        }

        pub fn apply(
            &mut self,
            template: MissionTemplate,
            mut evaluate: impl FnMut(&mut PlayerState, &MissionDef) -> Option<ProgressUpdate>,
        ) -> RuleResult<usize> {
            let Some(tasks) = self.index.by_template.get(&template) else {
                return Ok(0);
            };
            let mut touched = 0;
            for meta in tasks {
                if !tracking(self.state, self.package, meta) || (self.external)(self.package, meta)
                {
                    continue;
                }
                let Some(update) = evaluate(self.state, meta) else {
                    continue;
                };
                touched += usize::from(update.apply(self.state, &self.index, meta)?);
            }
            Ok(touched)
        }
    }

    pub fn tracking(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
        tracking_status(state, pkg, meta) == MissionStatus::InProgress
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum MissionStatus {
        Locked,
        InProgress,
        Claimable,
        Claimed,
        Expired,
    }

    /// 期次、入场和奖励接收者属于玩法，不写回客户端任务状态。
    pub enum ClaimGate {
        Open,
        Locked,
        Expired,
    }

    pub fn claim_status(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        gate: impl FnOnce(&mut PlayerState) -> ClaimGate,
        completed: impl FnOnce(&mut PlayerState) -> bool,
    ) -> MissionStatus {
        let tracked = tracking_status(state, pkg, meta);
        if tracked != MissionStatus::InProgress {
            return tracked;
        }
        match gate(state) {
            ClaimGate::Locked => MissionStatus::Locked,
            ClaimGate::Expired => MissionStatus::Expired,
            ClaimGate::Open if completed(state) => MissionStatus::Claimable,
            ClaimGate::Open => MissionStatus::InProgress,
        }
    }

    fn tracking_status(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> MissionStatus {
        match state_of(state, &meta.ty, &meta.id) {
            MISSION_STATE_CLAIMED => MissionStatus::Claimed,
            MISSION_STATE_ACTIVE if conditions_met(state, pkg, meta) => MissionStatus::InProgress,
            _ => MissionStatus::Locked,
        }
    }

    pub fn claimable_progress(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
        claim_status(
            state,
            pkg,
            meta,
            |_| ClaimGate::Open,
            |state| progress_full(state, meta),
        ) == MissionStatus::Claimable
    }
    pub enum ProgressUpdate {
        /// 达标后停计。未领取的周期链头须继续记录后继所需的累计量。
        Increment(i64),
        /// 战报累计允许在已达标后继续增加。
        Accumulate(i64),
        /// 按内容定义回算目标，保留存档中的超额进度。
        Maximum(i64),
        /// 技能等级只在未达标时更新，沿用存档目标。
        Level(i64),
    }

    impl ProgressUpdate {
        pub fn reconcile(
            state: &mut PlayerState,
            pkg: &Package,
            meta: &MissionDef,
            evaluate: impl FnOnce(&mut PlayerState, &Package, &MissionDef) -> i64,
        ) -> RuleResult<bool> {
            if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE {
                return Ok(false);
            }
            let observed = evaluate(state, pkg, meta);
            if observed < 0 {
                return Ok(false);
            }
            Self::Maximum(observed).apply(state, &mission_index(pkg), meta)
        }

        fn apply(
            self,
            state: &mut PlayerState,
            index: &MissionIndex,
            meta: &MissionDef,
        ) -> RuleResult<bool> {
            // 导入后可能先收到业务事件，再进行首次同步。缺失进度不能吞掉这次事件。
            let (target, value) = first_progress(state, meta).unwrap_or_default();
            let target = if target > 0 {
                target
            } else {
                target_of(meta).max(1)
            };
            let value = value.max(0);
            let (next_target, next) = match self {
                Self::Increment(delta) if delta > 0 => {
                    let required = MissionTarget::new(meta, target).required();
                    let limit = index.periodic_limits.get(&meta.id).copied().unwrap_or(0);
                    if required <= 0 || value >= required.max(limit) {
                        return Ok(false);
                    }
                    (target, value.saturating_add(delta))
                }
                Self::Accumulate(delta) if delta > 0 => {
                    (target_of(meta).max(1), value.saturating_add(delta).max(0))
                }
                Self::Maximum(observed) if observed >= 0 => (target_of(meta), value.max(observed)),
                Self::Level(level) if value < target && level > value => (target, level),
                _ => return Ok(false),
            };
            if next == value && next_target == target {
                return Ok(false);
            }
            write_node(state, meta, MISSION_STATE_ACTIVE, next_target, next)
        }
    }
}

pub mod mission_only {
    use super::*;
    use crate::some_or;

    pub const ID: &str = "0D5act";
    const ACTIVITY_TYPE: &str = "MISSION_ONLY";
    const ACTIVITY_PATH: &[&str] = &["activity", ACTIVITY_TYPE, ID];
    pub const GROUP_PATH: &[&str] = &["mission", "missionGroups", ID];

    pub fn reward_open(pkg: &Package, now: i64) -> bool {
        mission_window(pkg, ID, ACTIVITY_TYPE)
            .is_some_and(|(_, start, _, claim)| (start..=claim).contains(&now))
    }

    pub fn has_entry(state: &mut PlayerState) -> bool {
        state.contains(ACTIVITY_PATH)
    }

    #[derive(Default)]
    struct Progress {
        ap: i64,
        kills: i64,
        gold: i64,
        char_exp: i64,
    }

    impl Progress {
        fn objective(&self, meta: &MissionDef) -> Option<(i64, i64)> {
            let delta = match (meta.template.as_str(), param_at(meta, 0)) {
                ("CostAp", "0") => self.ap,
                ("StageWithEnemyKill", "1") => self.kills,
                ("CostGold", "0") => self.gold,
                ("UpgradeChar", "2") => self.char_exp,
                _ => return None,
            };
            let target = param_at(meta, 1).parse().ok()?;
            (target > 0).then_some((delta, target))
        }
    }

    fn update(state: &mut PlayerState, pkg: &Package, now: i64, progress: Progress) -> RuleResult {
        let (group, missions) = some_or!(activity_missions(pkg, ID), return Ok(()));
        if !group_unlocked(state, &group) || (group.start_ts >= 0 && now < group.start_ts) {
            return Ok(());
        }
        state.set_if_missing(ACTIVITY_PATH, || json!({}))?;
        ensure_group_marker(state, ID)?;
        for meta in &missions {
            let (mut delta, target) = some_or!(progress.objective(meta), continue);
            let status = state_of(state, ACTIVITY_MISSION_TYPE, &meta.id);
            if status == MISSION_STATE_CLAIMED || !conditions_met(state, pkg, meta) {
                continue;
            }
            if (group.end_ts >= 0 && now > group.end_ts)
                || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
            {
                delta = 0;
            }
            let value = saved_value(state, meta).max(0);
            let next = value.max(value.saturating_add(delta.max(0)).min(target));
            write_node(state, meta, MISSION_STATE_ACTIVE, target, next)?;
        }
        Ok(())
    }

    pub fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        if reward_open(pkg, now) {
            update(state, pkg, now, Progress::default())?;
        } else {
            state.remove_value_with_delta(ACTIVITY_PATH)?;
        }
        Ok(())
    }

    fn record(state: &mut PlayerState, pkg: &Package, now: i64, progress: Progress) -> RuleResult {
        if mission_window(pkg, ID, ACTIVITY_TYPE)
            .is_some_and(|(_, start, end, _)| (start..=end).contains(&now))
        {
            update(state, pkg, now, progress)?;
        }
        Ok(())
    }

    pub fn record_battle(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        ap: i64,
        kills: i64,
    ) -> RuleResult {
        if ap <= 0 && kills <= 0 {
            return Ok(());
        }
        record(
            state,
            pkg,
            now,
            Progress {
                ap,
                kills,
                ..Progress::default()
            },
        )
    }

    pub fn record_gold(state: &mut PlayerState, pkg: &Package, now: i64, gold: i64) -> RuleResult {
        if gold <= 0 {
            return Ok(());
        }
        crate::backflow::advance(state, pkg, now, crate::backflow::Progress::Gold, gold)?;
        record(
            state,
            pkg,
            now,
            Progress {
                gold,
                ..Progress::default()
            },
        )
    }

    pub fn record_char_exp(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        char_exp: i64,
    ) -> RuleResult {
        if char_exp <= 0 {
            return Ok(());
        }
        record(
            state,
            pkg,
            now,
            Progress {
                char_exp,
                ..Progress::default()
            },
        )
    }

    pub fn objective_complete(state: &mut PlayerState, meta: &MissionDef) -> bool {
        Progress::default()
            .objective(meta)
            .is_some_and(|(_, target)| {
                first_progress(state, meta).is_some_and(|(_, value)| value >= target)
            })
    }
}
