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
        let status = claim_availability(state, pkg, meta, gate);
        if status == MissionStatus::InProgress && completed(state) {
            MissionStatus::Claimable
        } else {
            status
        }
    }

    fn claim_availability(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        gate: impl FnOnce(&mut PlayerState) -> ClaimGate,
    ) -> MissionStatus {
        let tracked = tracking_status(state, pkg, meta);
        if tracked != MissionStatus::InProgress {
            return tracked;
        }
        match gate(state) {
            ClaimGate::Locked => MissionStatus::Locked,
            ClaimGate::Expired => MissionStatus::Expired,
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

    pub fn claim_progress(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        gate: impl FnOnce(&mut PlayerState) -> ClaimGate,
    ) -> Option<MissionProgress> {
        if claim_availability(state, pkg, meta, gate) != MissionStatus::InProgress {
            return None;
        }
        completed_progress(state, meta)
    }

    pub fn claimable_progress(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
        claim_progress(state, pkg, meta, |_| ClaimGate::Open).is_some()
    }

    pub enum ProgressUpdate {
        /// 达标后停计。
        Increment(i64),
        /// 非周期战报允许在已达标后继续增加。
        Accumulate(i64),
        /// 按内容定义回算目标，保留存档中的超额进度。
        Maximum(i64),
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
            if let Some(tiers) = index.periodic_tiers.get(&meta.id) {
                return self.apply_tiers(state, tiers);
            }
            // 导入后可能先收到业务事件，再进行首次同步。缺失进度不能吞掉这次事件。
            let mut current = first_progress(state, meta).unwrap_or_default();
            if current.target <= 0 {
                current.target = target_of(meta).max(1);
            }
            current.value = current.value.max(0);
            let mut next = current;
            match self {
                Self::Increment(delta) if delta > 0 => {
                    if current.reached() {
                        return Ok(false);
                    }
                    next.value = current.value.saturating_add(delta);
                }
                Self::Accumulate(delta) if delta > 0 => {
                    next.target = target_of(meta).max(1);
                    next.value = current.value.saturating_add(delta);
                }
                Self::Maximum(observed) if observed >= 0 => {
                    next.target = target_of(meta);
                    next.value = current.value.max(observed);
                }
                _ => return Ok(false),
            }
            if next == current {
                return Ok(false);
            }
            next.write(state, meta, MISSION_STATE_ACTIVE)
        }

        fn apply_tiers(
            self,
            state: &mut PlayerState,
            tiers: &[Arc<MissionDef>],
        ) -> RuleResult<bool> {
            // 领取前置只改变可领状态。同条件各档共享累计值，分别按目标封顶。
            let mut total = 0;
            let mut pending = Vec::with_capacity(tiers.len());
            for tier in tiers {
                let phase = state_of(state, &tier.ty, &tier.id);
                if matches!(phase, MISSION_STATE_LOCKED | MISSION_STATE_ACTIVE) {
                    total = total.max(saved_value(state, tier));
                    pending.push((tier, phase));
                }
            }
            let value = match self {
                Self::Increment(delta) | Self::Accumulate(delta) if delta > 0 => total.saturating_add(delta),
                Self::Maximum(observed) if observed >= 0 => total.max(observed),
                _ => return Ok(false),
            };
            let mut changed = false;
            for (tier, phase) in pending {
                changed |= set_node(state, tier, phase, target_of(tier), value)?;
            }
            Ok(changed)
        }
    }
