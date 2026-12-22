mod daily {
    //! 日常排班偏好。默认空值不改变旧配置的序列化，也不进入最优性核验的决策空间。
    use super::*;

    #[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct DailyOptions {
        /// 当前所在岗位不动；空闲干员保持空闲。
        pub locked_staff: BTreeSet<i64>,
        /// 固定贸易策略。制造配方由 room_production.keep 控制。
        pub fixed_trades: BTreeSet<String>,
        /// 使用者给每次调一间房估的操作代价；单位为当前收益目标，不是游戏消耗。
        pub cost_per_room: u32,
        pub reserve_drones: i64,
        pub timeline: bool,
        pub material_floor: BTreeMap<String, i64>,
        pub compare_regular: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub until: Option<i64>,
    }

    impl DailyOptions {
        pub(super) fn is_empty(&self) -> bool {
            self == &Self::default()
        }

        pub(super) fn validate(&self, rooms: &[Room], state: &mut PlayerState) -> Result<()> {
            for id in &self.locked_staff {
                ensure!(
                    *id > 0 && state.contains(&["building", "chars", &id.to_string()]),
                    "存档里找不到锁定干员 #{id}，请刷新后重新选择"
                );
            }
            for slot in &self.fixed_trades {
                ensure!(
                    rooms.iter().any(|r| &r.id == slot && r.kind == "TRADING"),
                    "锁定的贸易站 {slot} 已不存在"
                );
            }
            ensure!(self.reserve_drones >= 0, "无人机保留量不能为负");
            Ok(())
        }

        pub(super) fn funds_available(&self, state: &mut PlayerState) -> bool {
            self.material_floor
                .iter()
                .all(|(id, floor)| state.inventory_count(id) >= *floor)
        }

        pub(super) fn preserves_staff(
            &self,
            before: &BTreeMap<String, Vec<i64>>,
            after: &BTreeMap<String, Vec<i64>>,
        ) -> bool {
            if self.locked_staff.is_empty() {
                return true;
            }
            let pins = |rooms: &BTreeMap<String, Vec<i64>>| {
                let mut positions = BTreeMap::new();
                for (room, ids) in rooms {
                    for (position, id) in ids.iter().enumerate() {
                        if self.locked_staff.contains(id) {
                            positions.insert(*id, (room.to_owned(), position));
                        }
                    }
                }
                positions
            };
            pins(before) == pins(after)
        }
    }
}

mod history {
    //! Shared immutable action history; candidate forks only clone the tail pointer.
    use super::Step;
    use serde::{Serialize, Serializer};
    use std::{
        collections::hash_map::DefaultHasher,
        hash::{Hash, Hasher},
        rc::Rc,
    };

    #[derive(Clone, Default)]
    pub(super) struct History {
        tail: Option<Rc<Link>>,
        len: usize,
    }
    struct Link {
        previous: Option<Rc<Link>>,
        step: Step,
        action_hash: u64,
    }
    impl History {
        pub(super) fn kept_staff(&self) -> bool {
            self.tail
                .as_ref()
                .is_none_or(|link| link.step.staff_rooms_changed == 0)
        }

        pub(super) fn push(&mut self, step: Step) {
            let mut hash = DefaultHasher::new();
            self.hash_value().hash(&mut hash);
            step.actions.hash(&mut hash);
            self.tail = Some(Rc::new(Link {
                previous: self.tail.clone(),
                step,
                action_hash: hash.finish(),
            }));
            self.len += 1;
        }
        pub(super) fn iter(&self) -> impl Iterator<Item = &Step> {
            let mut steps = Vec::with_capacity(self.len);
            let mut link = self.tail.as_deref();
            while let Some(current) = link {
                steps.push(&current.step);
                link = current.previous.as_deref();
            }
            steps.into_iter().rev()
        }
        fn hash_value(&self) -> Option<u64> {
            self.tail.as_ref().map(|link| link.action_hash)
        }
    }
    impl PartialEq for History {
        fn eq(&self, other: &Self) -> bool {
            if self.len != other.len || self.hash_value() != other.hash_value() {
                return false;
            }
            let mut left = self.tail.as_ref();
            let mut right = other.tail.as_ref();
            while let (Some(a), Some(b)) = (left, right) {
                if Rc::ptr_eq(a, b) {
                    return true;
                }
                if a.step.actions != b.step.actions {
                    return false;
                }
                left = a.previous.as_ref();
                right = b.previous.as_ref();
            }
            true
        }
    }
    impl Eq for History {}
    impl Hash for History {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.len.hash(state);
            self.hash_value().hash(state);
        }
    }
    impl Serialize for History {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.collect_seq(self.iter())
        }
    }
}

pub(crate) mod resume {
    //! 只读续排：原快照未变时逐步重放已确认动作；改用实际存档时不与旧历史拼接。
    use super::*;
    use anyhow::Context;
    use std::io::Read;
    use std::path::Path;

    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Visit {
        at: i64,
        settle: Vec<Value>,
        start: Vec<Value>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Request {
        snapshot_digest: String,
        content_hash: String,
        current: bool,
        origin: i64,
        at: i64,
        end: i64,
        confirmed: Vec<Visit>,
        remaining: Vec<i64>,
    }

    pub(crate) fn prepare(
        path: &Path,
        digest: &str,
        source: &PlayerState,
        package: &Package,
        options: &mut Options,
    ) -> Result<(PlayerState, Value)> {
        const LIMIT: u64 = 2 * 1024 * 1024;
        let file = std::fs::File::open(path)?;
        ensure!(file.metadata()?.is_file(), "续排记录必须为本地文件");
        let mut data = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut data)?;
        ensure!(data.len() as u64 <= LIMIT, "续排记录过大");
        let request: Request = dtnext_json::from_slice(&data).context("无法读取续排记录")?;
        ensure!(
            request.content_hash == package.content_hash,
            "原方案资源版本已变，请重新规划"
        );
        ensure!(
            request.origin > 0
                && request.origin <= request.at
                && request.at < request.end
                && request.end - request.origin <= 168 * 3600,
            "续排区间不合法或已结束"
        );
        ensure!(
            request.confirmed.len() <= 169
                && request
                    .confirmed
                    .windows(2)
                    .all(|pair| pair[0].at < pair[1].at)
                && request
                    .confirmed
                    .iter()
                    .all(|v| (request.origin..=request.at).contains(&v.at)
                        && v.start.len() + v.settle.len() <= 1024),
            "已确认操作时间或长度无效"
        );
        ensure!(
            request.remaining.len() <= 168
                && request.remaining.windows(2).all(|p| p[0] < p[1])
                && request
                    .remaining
                    .iter()
                    .all(|&t| t > request.at && t <= request.end),
            "余下上线时刻无效"
        );
        let mut state = source.fork();
        let clock = rules::accrue::building_clock(&mut state)
            .or_else(|| state.get_i64(&["status", "lastRefreshTs"]))
            .context("存档缺少基建时钟")?;
        let mut stats = replay::Verified::default();
        let mut room_changes = 0usize;
        let prior_settings;
        let start = if request.current {
            ensure!(
                request.confirmed.is_empty(),
                "使用实际快照时不能同时复用历史操作"
            );
            ensure!(
                clock >= request.at,
                "实际快照尚未到本班次，请进入基建刷新，或使用模拟续排"
            );
            ensure!(clock < request.end, "存档时钟已超过本次计划，请新建计划");
            // 当前存档无法区分已用无人机来自期初库存还是自然恢复，不能重置总额度。
            if !options.drain_natural_drones {
                options.max_drones = 0;
            }
            // 不知道实际已消耗的材料，绝不为剩余时段重新发一份预算。
            options.orundum = None;
            options.daily.material_floor.clear();
            options.daily.compare_regular = false;
            options.min_lmd = options.min_lmd.max(0);
            prior_settings = serde_json::to_value(&*options)?;
            clock
        } else {
            ensure!(
                request.snapshot_digest == digest && request.origin >= clock,
                "原快照已变，不能套用旧动作，请选「以实际存档续排」"
            );
            let formulas = rules::load_manufact_formulas(package);
            let constants = rules::accrue::load_building_constants(package)
                .ok_or_else(|| anyhow::anyhow!("内容包没有提供基建结算参数"))?;
            let trading = rules::load_trading_constants(package)
                .ok_or_else(|| anyhow::anyhow!("内容包缺少贸易站规则"))?;
            let clue = rules::clue::load_clue_constants(package)?;
            let tick = BuildingTickResources {
                formulas: &formulas,
                constants: Some(&constants),
                trading: Some(&trading),
                clue: Some(&clue),
                package: Some(package),
            };
            building::tick_elapsed(&mut state, tick, request.origin, CURRENT_VERSION)?;
            let bars = state.inventory_count(GOLD_BAR).max(0);
            let historical = Options {
                gold_reserve: Some(0),
                ..Options::default()
            };
            let model = Model::from_building(package, &historical, tick, &mut state, bars, false)?;
            options.gold_reserve.get_or_insert(bars);
            prior_settings = serde_json::to_value(&*options)?;
            let [initial_lmd, initial_exp, initial_orundum] = model.balances(&mut state)?;
            let initial_materials = options
                .orundum
                .iter()
                .flat_map(|o| o.material_budget.keys())
                .map(|id| (id.clone(), state.inventory_count(id)))
                .collect::<BTreeMap<_, _>>();
            let mut through = request.origin;
            for visit in &request.confirmed {
                if visit.at == request.at {
                    ensure!(
                        visit.settle.is_empty()
                            && visit
                                .start
                                .iter()
                                .all(|op| op["route"] == "/building/assignChar"),
                        "错过的班次只接受实际换人，不假定已交单或已收货"
                    );
                }
                if visit.at > through {
                    model.tick(&mut state, visit.at)?;
                }
                let mut changed = BTreeSet::new();
                for (opening, actions) in [(false, &visit.settle), (true, &visit.start)] {
                    for action in actions {
                        model
                            .replay_action(
                                &mut state,
                                action,
                                visit.at,
                                opening,
                                &mut changed,
                                &mut stats,
                            )
                            .with_context(|| {
                                format!("{} 的历史操作无法复演，请选择实际存档", visit.at)
                            })?;
                    }
                }
                through = visit.at;
                room_changes += changed.len();
            }
            if through < request.at {
                model.tick(&mut state, request.at)?;
            }
            options.max_drones = options.max_drones.saturating_sub(stats.drones_spent).max(0);
            if let Some(cap) = &mut options.max_total_staff_room_changes {
                *cap = cap.saturating_sub(room_changes);
            }
            let [lmd, exp, orundum] = model.balances(&mut state)?;
            if let Some(plan) = &mut options.orundum {
                let earned = orundum.saturating_sub(initial_orundum).max(0);
                plan.min = plan.min.saturating_sub(earned);
                for (id, cap) in &mut plan.material_budget {
                    let used = initial_materials[id]
                        .saturating_sub(state.inventory_count(id))
                        .max(0);
                    *cap = cap.saturating_sub(used).max(0);
                }
                if plan.min <= 0 {
                    options.orundum = None;
                    options.daily.material_floor.clear();
                    options.daily.compare_regular = false;
                }
            }
            let gain = lmd.saturating_sub(initial_lmd);
            let exp = exp.saturating_sub(initial_exp);
            options.min_lmd = options.min_lmd.saturating_sub(gain);
            if options.orundum.is_none() {
                options.min_lmd = options.min_lmd.max(0);
            }
            options.min_exp = options.min_exp.saturating_sub(exp).max(0);
            request.at
        };
        let visits: Vec<_> = request
            .remaining
            .into_iter()
            .filter(|t| *t > start)
            .collect();
        ensure!(!visits.is_empty(), "原计划没有剩余上线时刻，请另建计划");
        options.start = Some(start);
        options.shift_pattern.clear();
        options.daily.until = Some(request.end);
        options.visit_schedule = Some(VisitSchedule::Explicit(schedule::ExplicitVisits {
            timestamps: visits,
        }));
        let info = json!({
            "origin": if request.current { start } else { request.origin }, "at":request.at,
            "current":request.current, "confirmed":request.confirmed, "spentDrones":stats.drones_spent,
            "roomChanges":room_changes, "remainingFrom":start, "sourceClock":clock,
            "stockAtStart":state.inventory_count(GOLD_BAR), "priorSettings":prior_settings,
        });
        Ok((state, info))
    }
}
