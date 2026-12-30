use super::*;

#[derive(Default)]
pub(super) struct Passives<'a> {
    pub deploy: deploy_talents::PassiveEffects,
    pub specialty_module: Option<specialties::Module>,
    pub trait_data: Option<Record<'a>>,
    pub doll_talent: Option<Record<'a>>,
    pub flying_guard: Option<FlyingGuard>,
    pub flight_block_radius: Option<f32>,
    pub flight_block: i32,
    pub range: Option<&'a str>,
    pub targets: Option<u8>,
    pub bonuses: Bonuses,
    pub strike_proc: Option<AttackProc>,
    pub physical_dodge: f32,
    pub arts_dodge: f32,
    pub speed_above_half: f32,
    pub regen_ratio: f32,
    pub defense_penetration: i32,
    pub physical_dealt: Option<f32>,
    pub physical_taken: Option<f32>,
    pub mass_arts: Option<MassArts>,
    pub air_damage: Option<f32>,
    pub blocked_damage: Option<f32>,
    pub adjacent_scale: Option<f32>,
    pub primary_damage: Option<f32>,
    pub afterimage: Option<Afterimage>,
    pub shadow: Option<Shadow>,
    pub last_stand: Option<LastStand>,
    pub training: Option<Training>,
    pub health_aura: Option<(f32, f32)>,
    pub healing_over_time: Option<HealingOverTime>,
    pub extra_arts: Option<ExtraArts>,
    pub arts_debuff: Option<ArtsDebuff>,
    pub necrosis_ratio: f32,
    pub deploy_buff: Option<(u8, f32, f32)>,
}

#[derive(Clone, Copy, Default, Debug, Serialize)]
pub(crate) struct Bonuses {
    attack: f32,
    defense: f32,
    hp: f32,
    speed: f32,
    interval: f32,
    res: i32,
    cost: i32,
    respawn: i32,
    initial_sp: u32,
    sp_rate: f32,
}

pub(super) fn active<'a>(bundle: Record<'a>, m: &Member) -> Option<Record<'a>> {
    let grade = (i64::from(m.phase), i64::from(m.level));
    bundle
        .records("Candidates")
        .filter(|c| {
            c.i64("RequiredPotentialRank").unwrap_or_default()
                <= i64::from(m.potential_rank.unwrap_or(0))
                && c.table("UnlockCondition").is_none_or(|condition| {
                    (
                        condition.i64("Phase").unwrap_or_default(),
                        condition.i64("Level").unwrap_or_default(),
                    ) <= grade
                })
        })
        .last()
}

// 描述只确定作用对象与条件，数值读当前养成档的黑板。
pub(super) fn pattern(text: &str) -> String {
    let mut shape = String::new();
    for c in description(text).chars() {
        if c.is_ascii_digit() || c == '.' {
            if !shape.ends_with('#') {
                shape.push('#');
            }
        } else {
            shape.push(if c == '％' { '%' } else { c });
        }
    }
    shape
}

impl<'a> Passives<'a> {
    fn add_physical_dodge(&mut self, probability: f32) {
        self.physical_dodge += (1. - self.physical_dodge) * probability;
    }

    fn attack_trait(&mut self, kind: &str, row: Record<'_>) -> bool {
        let Some(values) = blackboard(row) else {
            return false;
        };
        let Some(&scale) = values.get("atk_scale") else {
            return false;
        };
        if values.len() != 1 || scale < 1. || row.nonempty_str("RangeId").is_some() {
            return false;
        }
        let replace = description(row.str("OverrideDescripton").unwrap_or_default());
        let extra = description(row.str("AdditionalDescription").unwrap_or_default());
        match (kind, replace.as_str(), extra.as_str()) {
            ("fastshot", "", "攻击空中单位时攻击力提升至{atk_scale:0%}") => {
                self.air_damage = Some(scale)
            }
            (
                "centurion",
                "同时攻击阻挡的所有敌人，攻击被阻挡的敌人攻击力提升至{atk_scale:0%}",
                "",
            ) => self.blocked_damage = Some(scale),
            _ => return false,
        }
        true
    }

    fn healer_module(&mut self, row: Record<'a>, display: &str) -> bool {
        if row.bool("IsHideTalent") != Some(true)
            || row.i64("TalentIndex") != Some(-1)
            || row.nonempty_str("TokenKey").is_some()
            || row.list("ValidModeIndices").is_some_and(|m| !m.is_empty())
        {
            return false;
        }
        let Some(mut vars) = blackboard(row) else {
            return false;
        };
        match display {
            "攻击范围扩大" if row.bool("DisplayRangeId") == Some(true) => {
                let Some(range) = row.nonempty_str("RangeId") else {
                    return false;
                };
                self.range = Some(range);
            }
            "同时恢复四个友方单位的生命" if row.nonempty_str("RangeId").is_none() => {
                if vars.remove("attack@max_target") != Some(4.)
                    || vars.remove("skill@max_target").is_some_and(|v| v != 4.)
                {
                    return false;
                }
                self.targets = Some(4);
            }
            _ => return false,
        }
        vars.is_empty()
    }

    fn adjacent_module(&mut self, display: Record<'a>, talent: Record<'a>) -> bool {
        if self.adjacent_scale.is_some()
            || talent.i64("TalentIndex") != Some(-1)
            || talent.nonempty_str("PrefabKey") != Some("10")
            || talent.nonempty_str("TokenKey").is_some()
            || talent
                .list("ValidModeIndices")
                .is_some_and(|v| !v.is_empty())
            || talent.nonempty_str("Description").is_some()
            || talent.nonempty_str("UpgradeDescription").is_some()
            || talent.nonempty_str("RangeId").is_some()
            || display.nonempty_str("OverrideDescripton").is_some()
            || display.nonempty_str("RangeId").is_some()
            || description(display.str("AdditionalDescription").unwrap_or_default())
                != "攻击周围8格的敌人时攻击力提升至{atk_scale:0%}"
        {
            return false;
        }
        let Some(vars) = blackboard(talent) else {
            return false;
        };
        if vars.len() != 1 || blackboard(display).as_ref() != Some(&vars) {
            return false;
        }
        self.adjacent_scale = vars.get("atk_scale").copied().filter(|&v| v >= 1.);
        self.adjacent_scale.is_some()
    }

    fn fighter_trait(&mut self, row: Record<'_>) -> bool {
        if row.nonempty_str("AdditionalDescription").is_some()
            || row.nonempty_str("RangeId").is_some()
        {
            return false;
        }
        let Some(mut values) = blackboard(row) else {
            return false;
        };
        let text = row.str("OverrideDescripton").unwrap_or_default();
        match description(text).as_str() {
            "能够阻挡一个敌人，生命值高于50%时攻击速度+{attack_speed}" => {
                if values.remove("hp_ratio").is_some_and(|v| v != 0.5) {
                    return false;
                }
                let Some(speed) = values.remove("attack_speed") else {
                    return false;
                };
                if !values.is_empty() {
                    return false;
                }
                self.speed_above_half += speed;
            }
            _ if pattern(text) == "能够阻挡一个敌人，拥有#%的物理闪避" => {
                let Some(p) = values.remove("prob") else {
                    return false;
                };
                if !values.is_empty() || !(0.0..=1.).contains(&p) {
                    return false;
                }
                self.add_physical_dodge(p);
            }
            _ => return false,
        }
        true
    }

    pub fn load(
        pkg: &Package,
        row: Record<'a>,
        member: &Member,
        module: Option<Record<'a>>,
        kind: &str,
        gaps: &mut Vec<String>,
    ) -> Self {
        let mut result = Self {
            trait_data: row.table("Trait").and_then(|t| active(t, member)),
            ..Self::default()
        };
        let mut talents: Vec<_> = row
            .records("Talents")
            .map(|group| active(group, member))
            .collect();
        if let Some(phase) = module {
            if phase.records("TokenAttributeBlackboard").next().is_some() {
                gaps.push("module:token_attributes".into());
            }
            let display = phase.records("Parts").find_map(|part| {
                let target = part.i64("Target")?;
                if pkg.enum_name("enum__Torappu_UniEquipTarget", target)? != "DISPLAY"
                    || part.bool("IsToken") == Some(true)
                    || part.nonempty_str("ValidInGameTag").is_some()
                    || part.nonempty_str("ValidInMapTag").is_some()
                {
                    return None;
                }
                active(part.table("OverrideTraitDataBundle")?, member)
            });
            let trait_display = display.and_then(|row| {
                let text = row
                    .nonempty_str("OverrideDescripton")
                    .or_else(|| row.nonempty_str("AdditionalDescription"))?;
                Some(description(text))
            });
            for (index, part) in phase.records("Parts").enumerate() {
                let target = part
                    .i64("Target")
                    .and_then(|v| pkg.enum_name("enum__Torappu_UniEquipTarget", v));
                let gap = || format!("module:part:{index}:{}", target.unwrap_or("unknown"));
                if matches!(target, Some("DISPLAY" | "NONE")) {
                    continue;
                }
                if part.bool("IsToken") == Some(true)
                    || part.nonempty_str("ValidInGameTag").is_some()
                    || part.nonempty_str("ValidInMapTag").is_some()
                {
                    gaps.push(gap());
                    continue;
                }
                match target {
                    Some("TRAIT") if matches!(kind, "fastshot" | "centurion") => {
                        if let Some(t) = part
                            .table("OverrideTraitDataBundle")
                            .and_then(|b| active(b, member))
                            && !result.attack_trait(kind, t)
                        {
                            gaps.push(gap());
                        }
                    }
                    Some("TRAIT") if kind == "fighter" => {
                        if let Some(t) = part
                            .table("OverrideTraitDataBundle")
                            .and_then(|b| active(b, member))
                            && !result.fighter_trait(t)
                        {
                            gaps.push(gap());
                        }
                    }
                    Some("TRAIT_DATA_ONLY")
                        if matches!(
                            kind,
                            "instructor"
                                | "incantationmedic"
                                | "charger"
                                | "healer"
                                | "reaper"
                                | "funnel"
                                | "stalker"
                                | "blessing"
                                | "merchant"
                                | "reaperrange"
                                | "bombarder"
                                | "wandermedic"
                                | "chain"
                                | "chainhealer"
                                | "mystic"
                                | "hunter"
                                | "dollkeeper"
                        ) =>
                    {
                        if let Some(t) = part
                            .table("OverrideTraitDataBundle")
                            .and_then(|b| active(b, member))
                        {
                            result.trait_data = Some(t);
                        }
                    }
                    Some("TRAIT") if matches!(kind, "phalanx" | "fortress") => {
                        if let Some(t) = part
                            .table("OverrideTraitDataBundle")
                            .and_then(|b| active(b, member))
                        {
                            result.trait_data = Some(t);
                        }
                    }
                    Some("TALENT" | "TALENT_DATA_ONLY") => {
                        let Some(c) = part
                            .table("AddOrOverrideTalentDataBundle")
                            .and_then(|b| active(b, member))
                        else {
                            continue;
                        };
                        if c.i64("TalentIndex") == Some(-1)
                            && c.list("ValidModeIndices").is_none_or(|ids| ids.is_empty())
                            && result.specialty_module.is_none()
                            && let Some(module) =
                                display.and_then(|d| specialties::module(kind, d, c))
                        {
                            result.specialty_module = Some(module);
                            continue;
                        }
                        if kind == "ringhealer"
                            && let Some(text) = &trait_display
                            && result.healer_module(c, text)
                        {
                            continue;
                        }
                        if kind == "loopshooter"
                            && display.is_some_and(|d| result.adjacent_module(d, c))
                        {
                            continue;
                        }
                        if kind == "corecaster"
                            && let Some(text) = &trait_display
                            && let Some(ratio) = conditional::necrosis(c, text)
                        {
                            result.necrosis_ratio = ratio;
                            continue;
                        }
                        let base = c
                            .i64("TalentIndex")
                            .and_then(|i| usize::try_from(i).ok())
                            .and_then(|i| talents.get_mut(i));
                        if let Some(Some(base)) = base
                            && (base.nonempty_str("PrefabKey") == c.nonempty_str("PrefabKey")
                                || (kind == "corecaster"
                                    && conditional::replaces_extra_arts(*base, c)))
                            && c.list("ValidModeIndices").is_none_or(|ids| ids.is_empty())
                        {
                            *base = c;
                        } else {
                            gaps.push(gap());
                        }
                    }
                    _ => gaps.push(gap()),
                }
            }
        }
        for (index, candidate) in talents.into_iter().enumerate() {
            if kind == "dollkeeper" && index == 0 {
                result.doll_talent = candidate;
                continue;
            }
            if let Some(candidate) = candidate
                && !result.include(pkg, candidate, member, kind, gaps)
            {
                let name = candidate
                    .nonempty_str("Name")
                    .or_else(|| candidate.nonempty_str("PrefabKey"))
                    .unwrap_or("unknown");
                gaps.push(format!("talent:{index}:{name}"));
            }
        }
        result
    }

    fn attack_proc(
        &mut self,
        shape: &str,
        values: &BTreeMap<&str, f32>,
        prob: f32,
        scale: f32,
    ) -> bool {
        if self.strike_proc.is_some() || !(0.0..=1.).contains(&prob) || scale <= 0. {
            return false;
        }
        let extra = |keys: &[&str]| {
            keys.len() + 2 == values.len() && keys.iter().all(|key| values.contains_key(key))
        };
        let mut proc = AttackProc {
            prob,
            scale,
            enemy_attack: 0.,
            duration: 0,
        };
        let complete = match shape {
            "攻击时，#%几率当次攻击的攻击力提升至#%" | "攻击时有#%的概率使攻击力提升至#%"
                if extra(&[])
                    || (extra(&["def", "defdown_duration"])
                        && values["defdown_duration"] == 0.) =>
            {
                true
            }
            "攻击速度+#，攻击时有#%的概率攻击力提升至#%" | "攻击速度+#"
                if extra(&["attack_speed"]) && (prob == 0. || shape != "攻击速度+#") =>
            {
                self.bonuses.speed += values["attack_speed"];
                true
            }
            "攻击时有#%的几率攻击力提升至#%，并在#秒内使目标攻击力降低#%（不可叠加）"
                if extra(&["atk", "duration"]) && (-1.0..0.).contains(&values["atk"]) =>
            {
                let Ok(duration) = crate::stage::frames(values["duration"]) else {
                    return false;
                };
                proc.enemy_attack = values["atk"];
                proc.duration = duration;
                true
            }
            // 已确认的基础重击保留；附带的控制、破防、额外目标仍计入缺口。
            "攻击时，#%几率当次攻击的攻击力提升至#%，并晕眩敌人#秒"
            | "攻击时，#%几率当次攻击的攻击力提升至#%，并使敌人晕眩#秒"
                if extra(&["stun"]) =>
            {
                false
            }
            "攻击时，#%几率当次攻击的攻击力提升至#%，并使命中目标的防御力下降#%，持续#秒"
                if extra(&["def", "defdown_duration"]) =>
            {
                false
            }
            "攻击时有#%的几率攻击力提升至#%，并将目标稍微地击退" if extra(&["force"]) => {
                false
            }
            "每次攻击有#%的概率攻击力提升至#%，且额外攻击一个目标" if extra(&[]) => {
                false
            }
            _ => return false,
        };
        self.strike_proc = (prob > 0.).then_some(proc);
        complete
    }

    fn include(
        &mut self,
        pkg: &Package,
        row: Record<'a>,
        member: &Member,
        kind: &str,
        gaps: &mut Vec<String>,
    ) -> bool {
        if self.deploy.include(row) {
            return true;
        }
        let Some(mut values) = blackboard(row) else {
            return false;
        };
        let text = row
            .nonempty_str("UpgradeDescription")
            .or_else(|| row.str("Description"))
            .unwrap_or_default();
        if kind == "skybreaker"
            && row.str("PrefabKey") == Some("-1")
            && row.bool("IsHideTalent") == Some(true)
            && row.nonempty_str("TokenKey").is_none()
            && row.nonempty_str("RangeId").is_none()
            && text.is_empty()
        {
            // 部署起飞由分支处理。模组的对地倍率仅在技能降落时生效。
            if values.len() == 1 && values.get("atk_scale").is_some_and(|&v| v > 1.) {
                gaps.push("module:skybreaker:landing_ground_atk_scale".into());
                return true;
            }
            return values.is_empty();
        }
        if let Some(key) = row.nonempty_str("TokenKey") {
            if !values.is_empty()
                || description(text)
                    != "部署后立刻在攻击范围内召唤一个魂灵之影，在魂灵之影周围时获得迷彩"
            {
                return false;
            }
            match Shadow::load(pkg, key, member) {
                Ok(shadow) => self.shadow = Some(shadow),
                Err(error) => gaps.push(format!("token:{key}:{error}")),
            }
            return true;
        }
        if values.is_empty() {
            return false;
        }
        let shape = pattern(text);
        if kind == "watchman"
            && let Some(&block) = values.get("block_cnt")
            && let Some(count) = skills::bounded_integer(block, 16)
        {
            if shape == "攻击范围内飞行的友方单位获得#%的庇护，阻挡数+#"
                && values.len() == 2
                && let Some(&taken) = values.get("damage_resistance")
                && (0. ..=1.).contains(&taken)
            {
                self.flying_guard = Some(FlyingGuard {
                    block: count as u8,
                    damage_taken: 1. - taken,
                });
                return true;
            }
            if shape
                == "生命上限和防御力+#%，阻挡数+#，阻挡范围扩大，部署后生命修复单元升空，自身起飞"
                && values.len() == 4
                && let (Some(&hp), Some(&defense), Some(&radius)) = (
                    values.get("max_hp"),
                    values.get("def"),
                    values.get("block_radius_scale"),
                )
                && hp > 0.
                && defense > 0.
                && radius > 0.
            {
                self.bonuses.hp += hp;
                self.bonuses.defense += defense;
                self.flight_block = count as i32;
                self.flight_block_radius = Some(radius);
                gaps.push("trait:watchman:heal_free_and_special_target_filter".into());
                return true;
            }
        }
        if kind == "skywalker"
            && shape == "在地面时防御力+#%，起飞后攻击敌人时攻击力提升至#%"
            && values.len() == 2
            && let (Some(&defense), Some(&scale)) = (values.get("def"), values.get("atk_scale"))
            && defense > 0.
            && scale > 1.
        {
            self.bonuses.defense += defense;
            return true;
        }
        if kind == "skywalker"
            && let Some(owner) = shape.strip_suffix("攻击额外造成相当于攻击力#%的法术伤害，攻击重量较轻（小于等于#）的敌人时则额外造成相当于攻击力#%的法术伤害；处于起飞状态时使攻击范围内的敌人失重")
            && pkg.character_or_patch(&member.id).and_then(|c| c.nonempty_str("Name")) == Some(owner)
            && values.len() == 3
            && let (Some(&limit), Some(&light), Some(&heavy)) = (
                values.get("mass_level"),
                values.get("atk_scale_hi"),
                values.get("atk_scale_lo"),
            )
            && (0. ..i32::MAX as f32).contains(&limit) && limit.fract() == 0.
            && light > heavy && heavy > 0.
        {
            self.mass_arts = Some(MassArts { threshold: limit as i32, light, heavy });
            gaps.push("talent:skywalker:airborne_weightless".into());
            return true;
        }
        if kind == "skybreaker"
            && shape == "造成的物理伤害+#%，受到的物理伤害-#%"
            && values.len() == 2
            && let (Some(&scale), Some(&resistance)) =
                (values.get("damage_scale"), values.get("damage_resistance"))
            && scale > 1.
            && (0. ..=1.).contains(&resistance)
        {
            self.physical_dealt = Some(scale);
            self.physical_taken = Some(1. - resistance);
            return true;
        }
        if self.conditional(&shape, &values, gaps) {
            return true;
        }
        if let Some(&scale) = values.get("attack@main_atk_scale")
            && scale >= 1.
            && matches!(
                shape.as_str(),
                "攻击时对主目标的攻击力提升至#%并为其附着残影，残影受到维什戴尔的余震影响时有#%概率爆炸，对周围所有敌人造成#%攻击力的物理伤害并使其晕眩#秒"
                    | "攻击时为主目标附着残影，残影受到维什戴尔的余震影响时有#%概率爆炸，对周围所有敌人造成#%攻击力的物理伤害并使其晕眩#秒"
            )
        {
            self.primary_damage = Some(scale);
            if values.len() == 5
                && let (Some(&prob), Some(&scale), Some(&radius), Some(&seconds)) = (
                    values.get("attack@prob"),
                    values.get("attack@bomb_atk_scale"),
                    values.get("attack@range_radius"),
                    values.get("attack@stun"),
                )
                && (0.0..=1.).contains(&prob)
                && scale > 0.
                && radius > 0.
                && let Ok(stun) = crate::stage::frames(seconds)
            {
                self.afterimage = Some(Afterimage {
                    prob,
                    scale,
                    radius,
                    stun,
                });
                return true;
            }
            return false;
        }
        if shape == "在生命值低于#%时，仅一次回复#%的生命值并在#秒内使生命值不低于#%"
            && values.len() == 4
            && let (Some(&threshold), Some(&heal), Some(&floor), Some(&seconds)) = (
                values.get("hp_ratio"),
                values.get("huang_t_1[heal].hp_ratio"),
                values.get("huang_t_1[lock].min_hp_ratio"),
                values.get("huang_t_1[lock].duration"),
            )
            && [threshold, heal, floor].iter().all(|&v| v > 0. && v <= 1.)
            && let Ok(duration) = crate::stage::frames(seconds)
            && duration > 0
        {
            self.last_stand = Some(LastStand {
                threshold,
                heal,
                floor,
                duration,
            });
            return true;
        }
        if matches!(
            shape.as_str(),
            "攻击飞行目标时，攻击力+#%" | "攻击空中目标时，攻击力提升至#%"
        ) && values.len() == 1
            && let Some(&scale) = values.get("atk_scale")
            && scale >= 1.
        {
            self.air_damage = Some(self.air_damage.unwrap_or(1.) * scale);
            return true;
        }
        if let Some(recipients) = shape
            .strip_prefix("攻击力+#%，生命上限+#%。置入战场后这个效果会同样赋予给")
            .and_then(|s| s.strip_suffix("随机友方单位"))
            && values.len() == 2
            && let (Some(&atk), Some(&hp)) = (values.get("atk"), values.get("max_hp"))
        {
            match recipients {
                "一名" => self.deploy_buff = Some((1, atk, hp)),
                "两名" => self.deploy_buff = Some((2, atk, hp)),
                _ => gaps.push("talent:deploy_buff:recipient_count".into()),
            }
            self.bonuses.attack += atk;
            self.bonuses.hp += hp;
            let declared = description(text).replace('％', "%");
            let rates = declared
                .strip_prefix("攻击力+")
                .and_then(|s| s.split_once("%，生命上限+"))
                .and_then(|(atk, rest)| {
                    Some((
                        atk.parse::<f32>().ok()?,
                        rest.split_once("%。")?.0.parse::<f32>().ok()?,
                    ))
                });
            if rates.is_none_or(|(a, h)| {
                (a - atk * 100.).abs() > 0.001 || (h - hp * 100.).abs() > 0.001
            }) {
                gaps.push("talent:deploy_buff:description_conflict".into());
            }
            return true;
        }
        if shape == "攻击时同时攻击两个目标"
            && values.len() == 1
            && values.get("attack@max_target") == Some(&2.)
        {
            self.targets = Some(2);
            return true;
        }
        if let Some(penetration) = values.remove("def_penetrate_fixed") {
            if penetration.fract() != 0. || !(0.0..i32::MAX as f32).contains(&penetration) {
                return false;
            }
            match shape.as_str() {
                "攻击时无视目标#的防御力" | "攻击无视目标#防御力" if values.is_empty() =>
                    {}
                "自身生命上限+#%，攻击无视目标#的防御力"
                    if values.len() == 1 && values.contains_key("max_hp") =>
                {
                    self.bonuses.hp += values["max_hp"];
                }
                _ => return false,
            }
            self.defense_penetration += penetration as i32;
            return true;
        }
        if let Some(&prob) = values.get("prob") {
            if let Some(&scale) = values.get("atk_scale") {
                return self.attack_proc(&shape, &values, prob, scale);
            }
            if !(0.0..=1.).contains(&prob) {
                return false;
            }
            values.remove("prob");
            match shape.as_str() {
                "获得#%的法术闪避" if values.is_empty() => {
                    self.arts_dodge += (1. - self.arts_dodge) * prob;
                }
                "获得#%的物理闪避" if values.is_empty() => self.add_physical_dodge(prob),
                "防御力+#%，获得#%的物理闪避"
                    if values.len() == 1 && values.contains_key("def") =>
                {
                    self.bonuses.defense += values["def"];
                    self.add_physical_dodge(prob);
                }
                "攻击力+#%，防御力+#%，物理闪避+#%"
                    if values.len() == 2
                        && values.contains_key("atk")
                        && values.contains_key("def") =>
                {
                    self.bonuses.attack += values["atk"];
                    self.bonuses.defense += values["def"];
                    self.add_physical_dodge(prob);
                }
                "装备技能#时获得#%的物理和法术闪避，装备技能#时获得+#%攻击力"
                    if values.len() == 1
                        && values.contains_key("atk")
                        && description(text).starts_with("装备技能1时")
                        && description(text).contains("装备技能2时") =>
                {
                    if member.skill_level.is_some_and(|rank| rank > 0) {
                        match member.skill.unwrap_or(1) {
                            1 => {
                                self.add_physical_dodge(prob);
                                self.arts_dodge += (1. - self.arts_dodge) * prob;
                            }
                            2 => self.bonuses.attack += values["atk"],
                            _ => return false,
                        }
                    }
                }
                "获得#%的物理闪避，闪避成功后攻击速度+#（持续#秒，不可叠加）"
                | "自身和周围#格内的高台干员获得#%的物理闪避" => {
                    self.add_physical_dodge(prob);
                    return false;
                }
                _ => return false,
            }
            return true;
        }
        let full = match shape.as_str() {
            "生命上限+#%，每秒回复最大生命#%的生命" | "自身的技力自然回复速度+#/秒" => {
                true
            }
            "攻击力+#%"
            | "防御力+#%"
            | "生命上限+#%"
            | "法术抗性+#"
            | "攻击速度+#"
            | "自身与浮游单元的攻击速度+#"
            | "自身部署费用-#"
            | "再部署时间-#秒"
            | "自身再部署时间-#秒"
            | "自身再部署时间-#秒，自身部署费用-#"
            | "部署后立即获得#点技力"
            | "生命上限和防御力各+#%"
            | "生命上限+#%，攻击力+#%"
            | "生命值+#%，攻击力+#%"
            | "攻击力+#%，攻击速度+#"
            | "攻击速度+#，攻击力+#%"
            | "攻击力+#%，防御力+#%"
            | "防御力-#%，但最大生命值+#%"
            | "防御力-#%，但攻击速度+#"
            | "攻击间隔略微增大，但攻击力+#%" => true,
            "攻击范围扩大，但攻击间隔略微增大" if row.nonempty_str("RangeId").is_some() => {
                true
            }
            "攻击速度+#，优先攻击使用远程武器的敌人" | "攻击力+#%，优先攻击防御力最高的敌人" => {
                false
            }
            _ => return false,
        };
        if values.keys().any(|&key| {
            !matches!(
                key,
                "atk"
                    | "def"
                    | "max_hp"
                    | "attack_speed"
                    | "base_attack_time"
                    | "magic_resistance"
                    | "cost"
                    | "respawn_time"
                    | "sp"
                    | "sp_recovery_per_sec"
                    | "hp_recovery_per_sec_by_max_hp_ratio"
            )
        }) {
            return false;
        }
        let read = |key: &str| values.get(key).copied().unwrap_or_default();
        self.bonuses.attack += read("atk");
        self.bonuses.defense += read("def");
        self.bonuses.hp += read("max_hp");
        self.bonuses.speed += read("attack_speed");
        self.bonuses.interval += read("base_attack_time");
        self.bonuses.res += read("magic_resistance") as i32;
        self.bonuses.cost += read("cost") as i32;
        self.bonuses.respawn += read("respawn_time") as i32;
        self.bonuses.initial_sp += read("sp") as u32;
        self.bonuses.sp_rate += read("sp_recovery_per_sec");
        self.regen_ratio += read("hp_recovery_per_sec_by_max_hp_ratio");
        self.range = row.nonempty_str("RangeId").or(self.range);
        full
    }
}

impl Bonuses {
    // 面板已含常驻加成，技能和部署增益在同一乘区相加。
    pub(crate) fn attack_ratio(self, bonus: f32) -> f32 {
        bonus / (1. + self.attack)
    }

    pub(crate) fn hp_ratio(self, bonus: f32) -> f32 {
        bonus / (1. + self.hp)
    }

    pub(crate) fn defense_ratio(self, bonus: f32) -> f32 {
        if bonus == -1. {
            -1.
        } else {
            bonus / (1. + self.defense)
        }
    }

    pub(crate) fn apply(self, op: &mut Operator) -> Result<()> {
        ensure!(
            self.attack > -1. && self.defense > -1. && self.hp > -1.,
            "invalid_passive_multiplier"
        );
        op.attack = (op.attack as f32 * (1. + self.attack)).round() as i32;
        op.defense = (op.defense as f32 * (1. + self.defense)).round() as i32;
        op.hp = (op.hp as f32 * (1. + self.hp)).round() as i32;
        op.res += self.res;
        op.cost = (op.cost + self.cost).max(0);
        op.respawn_frames = op
            .respawn_frames
            .map(|t| t.saturating_add_signed(self.respawn * FPS as i32));
        op.attack_speed += self.speed;
        op.base_attack_time += self.interval;
        if op.traits.bard.is_none() {
            op.interval = period(op.base_attack_time, op.attack_speed.max(20.))?;
        }
        let timed = |first: &mut u32, charge: &mut u32| {
            let duration = |frames: u32| (frames as f32 / (1. + self.sp_rate)).ceil() as u32;
            *first = duration(first.saturating_sub(self.initial_sp * FPS));
            *charge = duration(*charge).max(1);
        };
        if let Some(skill) = &mut op.skill {
            match skill {
                Skill::Window {
                    on_deploy: true, ..
                } => {}
                Skill::Window {
                    charge_kind: Some(kind),
                    ..
                } => {
                    let (initial, required) = kind.amounts();
                    *initial = initial.saturating_add(self.initial_sp).min(*required);
                }
                Skill::SelfHeal { first, charge, .. }
                | Skill::Window { first, charge, .. }
                | Skill::Toggle { first, charge, .. } => timed(first, charge),
                Skill::Strike {
                    initial,
                    required,
                    time_charge,
                    max_charges,
                    charge_frames,
                    ..
                } => {
                    *initial = initial
                        .saturating_add(self.initial_sp)
                        .min(required.saturating_mul(u32::from(*max_charges)));
                    if *time_charge {
                        *charge_frames =
                            ((*charge_frames as f32 / (1. + self.sp_rate)).ceil() as u32).max(1);
                    }
                }
            }
        }
        if let Some(income) = &mut op.income {
            timed(&mut income.first, &mut income.every);
        }
        Ok(())
    }
}
