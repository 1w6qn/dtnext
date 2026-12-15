use super::*;

pub(super) struct Trial<'a> {
    level: &'a Value,
    pub mechanics: BTreeSet<String>,
    pub warnings: BTreeSet<String>,
    pub reserved: BTreeSet<Cell>,
    stove_routes: BTreeMap<usize, bool>,
}

impl<'a> Trial<'a> {
    pub fn new(level: &'a Value) -> Self {
        Self {
            level,
            mechanics: BTreeSet::new(),
            warnings: BTreeSet::new(),
            reserved: BTreeSet::new(),
            stove_routes: BTreeMap::new(),
        }
    }

    pub fn predefined(&mut self, kind: &str, action: &Value) -> Result<()> {
        let key = action["key"].as_str().context("预设动作缺少 key")?;
        let alias = if kind == "TRIGGER_PREDEFINED" {
            key.split(':').next().unwrap_or_default()
        } else {
            key
        };
        let field = if alias.starts_with("trap_") {
            "tokenInsts"
        } else if kind == "ACTIVATE_PREDEFINED" && alias.starts_with("char_") {
            "characterInsts"
        } else {
            bail!(NativeOnly(format!("未知预设动作 {kind} {key}")));
        };
        let Some(instance) = array(&self.level["predefines"][field])?
            .iter()
            .find(|instance| instance["alias"] == alias)
        else {
            bail!(NativeOnly(format!("预设动作 {kind} 未找到实例 {alias}")));
        };
        let id = instance["inst"]["characterKey"]
            .as_str()
            .context("预设实例缺少 characterKey")?;
        self.reserved.insert(cell(&instance["position"])?);
        self.mechanics.insert(format!("{kind}:{id}"));
        self.warnings.insert(format!(
            "试跑为预设单位 {id} 保留占格，不模拟其激活或触发效果"
        ));
        Ok(())
    }

    pub fn branches(&mut self, pkg: &Package) -> Result<()> {
        let branches = self.level["branches"]
            .as_object()
            .context("branches 应为对象")?;
        let extra = array(&self.level["extraRoutes"])?;
        for (name, branch) in branches {
            for phase in array(&branch["phases"])? {
                for action in array(&phase["actions"])? {
                    let kind = schedule_tag(&action["actionType"], ACTIONS)?;
                    model_supports!(
                        action["forceBlockWaveInBranch"] != true
                            && action["blockFragment"] != true
                            && action["managedByScheduler"] != false,
                        "分支 {name} 可能阻塞波次或改变排程"
                    );
                    if kind == "ACTIVATE_PREDEFINED" {
                        self.predefined(kind, action)?;
                        continue;
                    }
                    // PRTS OR-1（国服 2.8.01）：火灶产生沿途伤害，双方火焰均非歼灭目标。
                    // 这两种火焰的路线从火灶旁起步，索引指向 extraRoutes。
                    let id = action["key"].as_str().unwrap_or_default();
                    let hostile = match (kind, name.as_str(), id) {
                        ("SPAWN", "summon_cjblon", "enemy_10062_cjblon") => true,
                        ("SPAWN", "summon_cjglon", "enemy_10061_cjglon") => false,
                        _ => bail!(NativeOnly("暂不支持动态出兵分支 branches".into())),
                    };
                    let fields = enemy_fields(pkg, id, self.level, LevelUse::StaticBattle)?;
                    model_supports!(
                        fields["notCountInTotal"] == true
                            && integer(&fields, "lifePointReduce", 1)? == 0,
                        "分支 {name} 可能影响作战目标"
                    );
                    let index: usize = integer(action, "routeIndex", -1)?.try_into()?;
                    ensure!(index < extra.len(), "分支 {name} 额外路线不存在");
                    self.stove_routes
                        .entry(index)
                        .and_modify(|v| *v |= hostile)
                        .or_insert(hostile);
                    self.mechanics.insert(format!("branches:{name}"));
                }
            }
        }
        model_supports!(
            self.stove_routes.len() == extra.len(),
            "暂不支持额外生成单位使用的 extraRoutes"
        );
        Ok(())
    }

    pub fn reserve_stove_paths(&mut self, grid: &Grid) -> Result<()> {
        for (&index, &hostile) in &self.stove_routes {
            let route = load_route(
                &self.level["extraRoutes"][index],
                grid,
                self.level["options"]["reachableCheckIgnoreStartTile"] == true,
                LevelUse::StaticBattle,
                &mut self.warnings,
            )?;
            if hostile {
                for point in route.points {
                    if let Waypoint::Move(pos) | Waypoint::Appear(pos) = point {
                        self.reserved.insert(pos);
                    }
                }
            }
            self.warnings.insert(
                "试跑不主动使用火灶，避开废弃火灶的路径格，不估算沿途真实伤害和火焰相消".into(),
            );
        }
        Ok(())
    }

    pub fn environment(&mut self, difficulty: u64) -> Result<()> {
        for rune in array(&self.level["runes"])? {
            if rune["key"] != "env_system_new" || !runes::applies(rune, difficulty)? {
                continue;
            }
            let id = array(&rune["blackboard"])?
                .iter()
                .find(|entry| entry["key"] == "key")
                .and_then(|entry| entry["valueStr"].as_str())
                .context("环境符文缺少系统标识")?;
            // 国服 2.8.01，PRTS ZT-2、HS-1、BB-2、AS-1、TL-1。只允许已辨明的环境变化。
            let warning = match id {
                "env_008_act29side_audio_type_switcher" => "不操作调谐节点，不模拟变奏与增益",
                "env_010_act31side_pollute" => "不模拟田地病害传播、治疗与伤害",
                "env_012_act33side" => "不在接驳地块部署，不模拟稳固锁链",
                "env_017_act35side" => "不模拟结晶导致的我方攻速降低和敌方属性增益",
                "env_048_act55side_trench" => "不操作翻板，不模拟战壕减伤、仇恨变化及晕眩",
                _ => bail!(NativeOnly(format!("环境系统 {id} 需要原生推演"))),
            };
            self.mechanics.insert(format!("env_system_new:{id}"));
            self.warnings.insert(format!("试跑{warning}"));
        }
        Ok(())
    }
}
