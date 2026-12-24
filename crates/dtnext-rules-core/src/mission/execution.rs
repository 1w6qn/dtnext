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
