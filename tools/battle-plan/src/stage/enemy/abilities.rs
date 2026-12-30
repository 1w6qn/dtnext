use super::*;

#[derive(Default)]
pub(super) struct Parsed {
    pub(super) special: Abilities,
    pub(super) required_block: u8,
    pub(super) targets: u8,
    pub(super) cross_splash: bool,
    pub(super) square_splash: bool,
    pub(super) lowest_defense_first: bool,
    pub(super) unblockable: bool,
    pub(super) airborne: bool,
    pub(super) stun_immune: bool,
    pub(super) element_immune: bool,
    pub(super) status_resist: bool,
    pub(super) gaps: BTreeSet<String>,
}

impl Parsed {
    pub(super) fn bind_fragments(
        &mut self,
        dead_spawn: Option<DeadSpawn>,
        fragment: Option<Fragment>,
        book: Option<Record<'_>>,
    ) {
        self.special.dead_spawn = dead_spawn;
        self.special.fragment = fragment;
        if let Some(rule) = dead_spawn {
            for key in ["cnt", "enemy_key", "cnt_add"] {
                self.gaps
                    .remove(&format!("talent_not_simulated:DeadSpawn.{key}"));
            }
            self.gaps
                .insert("dead_spawn_offset_delay_and_gate_timing_unverified".into());
            if rule.decrement != 0 {
                self.gaps
                    .insert("dead_spawn_attack_count_timing_unverified".into());
            }
        }
        if fragment.is_some() {
            self.unblockable = true;
            if let Some(book) = book {
                for (index, entry) in book.record_positions("AbilityList") {
                    let text = entry.str("Text").unwrap_or_default();
                    if text == "无法被阻挡"
                        || text.starts_with("需要") && text.ends_with("伤害击倒")
                    {
                        self.gaps
                            .remove(&format!("handbook_ability_not_simulated:{index}"));
                    }
                }
            }
        }
    }

    pub(super) fn bind_drama(&mut self, rule: Drama) {
        self.special.drama = Some(rule);
        self.gaps.remove("ambiguous_enemy_damage");
        match rule {
            Drama::Arctic { .. } => unreachable!(),
            Drama::Frost { .. } => {
                self.gaps.remove("talent_not_simulated:blood.damage");
                self.gaps.remove("skill_not_simulated:IceBurst");
                self.gaps.remove("skill_not_simulated:IceShield");
                self.gaps.remove("boss_phases_not_simulated");
                self.gaps
                    .insert("drama_ice_burst_timing_and_hitbox_unverified".into());
                self.gaps.insert("seal_selection_unverified".into());
            }
            Drama::Talulah { .. } => {
                for key in [
                    "DragonFire",
                    "DanceFire",
                    "DragonFire[Half]",
                    "DanceFire[Half]",
                ] {
                    self.gaps.remove(&format!("skill_not_simulated:{key}"));
                }
                for key in ["dead.value", "halfhp.def", "halfhp.magic_resistance"] {
                    self.gaps.remove(&format!("talent_not_simulated:{key}"));
                }
                self.gaps
                    .insert("dragon_fire_targets_and_tick_order_unverified".into());
                self.gaps
                    .insert("dance_fire_reselection_and_damage_unverified".into());
            }
            Drama::Priestess { .. } => {
                self.gaps
                    .remove("talent_not_simulated:Effect.first_trigger_interval");
                self.gaps.remove("talent_not_simulated:Effect.interval");
                self.gaps
                    .insert("mpascl_mark_finish_and_manual_branch_not_simulated".into());
            }
        }
        self.gaps.insert("scripted_finish_unverified".into());
    }
}

impl Definition<'_> {
    pub(super) fn handbook<'a>(&self, pkg: &'a Package, id: &str) -> Option<Record<'a>> {
        pkg.enemy_data(id)
            .or_else(|| pkg.enemy_data(self.outer("PrefabKey")?.nonempty_str("MValue")?))
    }

    pub(super) fn radius(&self) -> f32 {
        if self.outer_integer("ApplyWay", 1) < 2
            && self.outer("PrefabKey").and_then(|v| v.str("MValue")) != Some("enemy_3010_mcreep")
        {
            return 0.;
        }
        self.outer("RangeRadius")
            .and_then(|r| r.f32("MValue"))
            .unwrap_or_default()
            .max(0.)
    }

    pub(super) fn abilities(
        &self,
        pkg: &Package,
        book: Option<Record<'_>>,
        damage: Option<&str>,
        neutral: Option<NeutralRule>,
        spawning: Option<Spawning>,
    ) -> Parsed {
        let motion = self.outer_integer("Motion", 0);
        let mut result = Parsed {
            airborne: motion == 1,
            stun_immune: self
                .attribute("StunImmune")
                .is_some_and(|v| v.bool("MValue") == Some(true)),
            targets: 1,
            required_block: 1,
            ..Parsed::default()
        };
        let gaps = &mut result.gaps;
        if !matches!(motion, 0 | 1) {
            gaps.insert(format!("unsupported_motion:{motion}"));
        }
        if self.level_type(book) == Some(2) {
            gaps.insert("boss_phases_not_simulated".into());
        }
        for layer in &self.layers {
            for (field, key, kind) in [
                ("Skills", "PrefabKey", "skill"),
                ("TalentBlackboard", "Key", "talent"),
            ] {
                for entry in layer.records(field) {
                    let name = entry.nonempty_str(key).unwrap_or("unknown");
                    gaps.insert(format!("{kind}_not_simulated:{name}"));
                }
            }
        }
        if let Some((winter, revive)) = Winter::read(pkg, self) {
            result.special.winter = Some(winter);
            result.special.revive = Some(revive);
            for key in [
                "reborn.duration",
                "reborn.atk",
                "reborn.reborn_invincible.duration",
                "attackfreeze.freeze",
            ] {
                gaps.remove(&format!("talent_not_simulated:{key}"));
            }
            for key in [
                "IceBurst",
                "IceBurst[Reborn]",
                "IceShield",
                "IceShield[Reborn]",
            ] {
                gaps.remove(&format!("skill_not_simulated:{key}"));
            }
            gaps.remove("boss_phases_not_simulated");
            gaps.insert("winter_invincibility_and_cast_timing_unverified".into());
            gaps.insert("seal_selection_unverified".into());
        }
        if matches!(spawning, Some(Spawning::DropShell { .. })) {
            gaps.remove("skill_not_simulated:DropShell");
        }
        if let Some(NeutralRule::MinerEngagement(rule)) = neutral {
            result.special.miner_engagement = Some(rule);
            for key in ["range_radius", "range_radius_add", "block_mcreep_cnt"] {
                gaps.remove(&format!("talent_not_simulated:BlockMcreep.{key}"));
            }
            gaps.insert("miner_engagement_timing_unverified".into());
        }
        if matches!(neutral, Some(NeutralRule::Civilian { .. })) {
            let prefab = self.outer("PrefabKey").and_then(|v| v.str("MValue"));
            match prefab {
                Some("enemy_3002_ftrtal") => {
                    gaps.remove("talent_not_simulated:dead.value");
                    gaps.insert("ftrtal_attack_timing_and_targeting_unverified".into());
                    gaps.insert("ftrtal_half_health_switch_not_simulated".into());
                    gaps.insert("ftrtal_hp_ratio_and_stage_events_not_simulated".into());
                }
                Some("enemy_3010_mcreep") => {
                    gaps.insert("mcreep_attack_timing_and_targeting_unverified".into());
                    gaps.insert("mcreep_exit_and_casualty_effects_unverified".into());
                }
                Some("enemy_3003_alymot") => {
                    gaps.remove("talent_not_simulated:Dead.value");
                    gaps.insert("neutral_swim_and_tide_not_simulated".into());
                }
                Some("enemy_7034_xbmsn") => {
                    gaps.remove("talent_not_simulated:1.value");
                    gaps.insert("xbmsn_fog_speed_and_sandbox_exit_not_simulated".into());
                }
                Some("enemy_3004_speople") => {
                    gaps.insert("blood_debt_controller_not_simulated".into());
                }
                _ => {
                    gaps.remove("talent_not_simulated:dead.value");
                }
            }
            result.unblockable = true;
            result.element_immune = prefab != Some("enemy_3010_mcreep");
        }
        // 同名黑板还用于限时乘算减防。仅这些预制体附加无限叠加的固定值。
        let prefab = self
            .outer("PrefabKey")
            .and_then(|v| v.nonempty_str("MValue"));
        if let Some(delta) = self
            .talent("defdown.def")
            .filter(|v| *v < 0. && v.fract() == 0.)
        {
            result.special.shred = match prefab {
                Some("enemy_1004_mslime" | "enemy_1004_mslime_2" | "enemy_5028_dqlime_2") => {
                    Some(Shred::Acid(delta as i32))
                }
                Some("enemy_1095_ccripr" | "enemy_1095_ccripr_2" | "enemy_5047_dqripr") => {
                    Some(Shred::Rend(delta as i32))
                }
                _ => None,
            };
            if result.special.shred.is_some() {
                gaps.remove("talent_not_simulated:defdown.def");
            }
        }
        if matches!(prefab, Some("enemy_1040_bombd" | "enemy_1040_bombd_2"))
            && result.airborne
            && damage == Some("PHYSIC")
            && let Some(bomb) = self.bomb_run()
        {
            result.special.bomb = Some(bomb);
            result.square_splash = true;
            gaps.remove("skill_not_simulated:boomb");
        }
        result.special.evade = Evade::read(pkg, self);
        let Some(book) = book else {
            if let Some(rule) = result.special.evade {
                rule.bind(gaps, None);
            }
            gaps.insert("enemy_handbook_unavailable".into());
            return result;
        };
        let attacks = self.outer_integer("ApplyWay", 1) != 0
            && self.int("Atk", 0) > 0
            && damage != Some("NO_DAMAGE");
        if attacks && (damage.is_none() || book.list("DamageType").is_some_and(|d| d.len() > 1)) {
            gaps.insert("ambiguous_enemy_damage".into());
        }
        let ranged = attacks && self.radius() > 0.;
        let single = book.list("AbilityList").is_some_and(|list| list.len() == 1);
        // 只接受整条无条件描述。属性注释还要与叠加等级及关卡覆盖后的生效值相符。
        for (index, entry) in book.record_positions("AbilityList") {
            let text = entry
                .nonempty_str("Text")
                .unwrap_or_default()
                .trim_end_matches(['。', '.']);
            // EnemyHandBookData_TextFormat 的 SILENCE 是可被沉默的能力，TITLE 仅为分段标题。
            match entry.i64("TextFormat") {
                Some(0 | 2)
                    if text == "每次攻击会降低击中目标的防御" && result.special.shred.is_some() =>
                {
                    continue;
                }
                Some(0) => {}
                Some(2) if self.silenceable(text, &mut result.special, gaps).is_some() => continue,
                _ => {
                    gaps.insert(format!("handbook_ability_not_simulated:{index}"));
                    continue;
                }
            }
            match text {
                "被敌人优先攻击，死亡时扣除目标生命"
                    if matches!(neutral,Some(NeutralRule::Civilian{penalty}) if penalty > 0)
                        && self.int("TauntLevel", 0) > 0 => {}
                "撤回保护目标时不扣除目标生命，死亡时扣除目标生命"
                | "进入敌方侵入点时不扣除目标生命，死亡时扣除目标生命"
                | "不计入歼灭数"
                    if matches!(neutral, Some(NeutralRule::Civilian { .. })) => {}
                "能和1名<矿工游击队>交战"
                    if result
                        .special
                        .miner_engagement
                        .is_some_and(|v| v.capacity == 1) => {}
                "容易受到我方单位的攻击，能和3名<矿工游击队>交战"
                    if result
                        .special
                        .miner_engagement
                        .is_some_and(|v| v.capacity == 3)
                        && self.int("TauntLevel", 0) > 0 => {}
                "只能被阻挡数大于等于3的单位阻挡，能和3名<矿工游击队>交战"
                    if result
                        .special
                        .miner_engagement
                        .is_some_and(|v| v.capacity == 3) =>
                {
                    result.required_block = result.required_block.max(3);
                }
                "可使用远程武器攻击<乌萨斯平民>与<斗士塔露拉>"
                    if matches!(
                        neutral,
                        Some(NeutralRule::Guard {
                            only_neutral: true,
                            ..
                        })
                    ) => {}
                "飞行单位" if result.airborne => {}
                "可以投掷炸弹造成群体物理伤害" | "投掷之后移动速度大幅度提升"
                    if result.special.bomb.is_some() => {}
                "免疫元素伤害" if self.talent("TotalAttack.ELEMENT") == Some(2.) => {
                    result.element_immune = true;
                    gaps.remove("talent_not_simulated:TotalAttack.ELEMENT");
                }
                "拥有<$ba.buffres>抵抗</>" => result.status_resist = true,
                "首次受伤时扔下更容易被攻击的“沉重的知识”，自身防御力降低，移速提升"
                    if matches!(spawning, Some(Spawning::DropShell { .. })) => {}
                "更容易受到攻击" if self.int("TauntLevel", 0) > 0 => {}
                "能够自然回复生命" if self.float("HpRecoveryPerSec", 0.) > 0. => {}
                "攻击造成法术伤害" if damage == Some("MAGIC") => {}
                "超远距离攻击" if ranged => {}
                "无法被阻挡" | "不可阻挡" => {
                    result.unblockable = true;
                    result.required_block = u8::MAX;
                }
                "同时攻击3个目标"
                    if ranged && self.talent("AttackTargetNum.attack@max_target") == Some(3.) =>
                {
                    result.targets = 3;
                    gaps.remove("talent_not_simulated:AttackTargetNum.attack@max_target");
                }
                "同时攻击两个目标" | "同时攻击2个目标" if ranged => {
                    result.targets = 2
                }
                "优先攻击我方防御力最低的目标" if ranged => {
                    result.lowest_defense_first = true
                }
                "攻击时对目标及其周围四格内的所有我方单位造成伤害" if ranged =>
                {
                    result.cross_splash = true;
                }
                "炮弹能对目标及其周围八格内的所有我方单位造成伤害" if ranged =>
                {
                    result.square_splash = true;
                }
                _ if self
                    .special(text, single, &mut result.special, gaps)
                    .is_some() => {}
                _ => {
                    let minimum = text
                        .strip_prefix("只能被阻挡数大于等于")
                        .and_then(|t| t.strip_suffix("的单位阻挡"))
                        .and_then(|t| t.parse::<u8>().ok())
                        .filter(|n| (2..u8::MAX).contains(n));
                    if let Some(n) = minimum {
                        result.required_block = result.required_block.max(n);
                    } else {
                        gaps.insert(format!("handbook_ability_not_simulated:{index}"));
                    }
                }
            }
        }
        if let Some(rule) = result.special.evade {
            rule.bind(gaps, Some(book));
        }
        result
    }
}

impl Enemy {
    /// 清单覆盖每个等级的生效定义，局内只读取本关指定的等级和覆盖值。
    pub(crate) fn ability_inventory(
        pkg: &Package,
        id: &str,
        levels: &BTreeMap<i64, Record<'_>>,
    ) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut fields = Definition { layers: Vec::new() };
        let mut mechanisms = BTreeSet::new();
        let mut gaps = BTreeSet::new();
        for &data in levels.values() {
            fields.layers.push(data);
            let book = fields.handbook(pkg, id);
            let damage = book
                .and_then(|r| r.list("DamageType"))
                .and_then(|d| d.i64(0))
                .and_then(|i| pkg.enum_name("enum__Torappu_EnemyHandBookDamageType", i));
            let neutral = match neutral::load(pkg, id, &fields) {
                Ok(n) => n,
                Err(e) => {
                    gaps.insert(e.to_string());
                    None
                }
            };
            let rule = match spawning::parse(pkg, id, &fields, 1., &mut gaps) {
                Ok(rule) => rule,
                Err(e) => {
                    gaps.insert(e.to_string());
                    None
                }
            };
            let mut a = fields.abilities(pkg, book, damage, neutral, rule);
            match (
                dead_spawn::parse(pkg, id, &fields),
                dead_spawn::fragment(pkg, id, &fields),
            ) {
                (Ok(parent), Ok(fragment)) => a.bind_fragments(parent, fragment, book),
                (Err(e), _) | (_, Err(e)) => {
                    gaps.insert(e.to_string());
                }
            }
            match Medic::parse(pkg, id, &fields, damage) {
                Ok(Some(medic)) => medic.bind(book, &mut a),
                Ok(None) => {}
                Err(e) => {
                    gaps.insert(e.to_string());
                }
            }
            originium::bind(pkg, id, &fields, book, &mut a);
            gaps.extend(a.gaps);
            for (enabled, name) in [
                (
                    matches!(a.special.originium, Some(Originium::Storm(_))),
                    "storm_aura",
                ),
                (
                    matches!(a.special.originium, Some(Originium::Storm(_))),
                    "storm_growth",
                ),
                (
                    matches!(a.special.originium, Some(Originium::Storm(_))),
                    "storm_trace",
                ),
                (
                    matches!(
                        a.special.originium,
                        Some(Originium::Soldier | Originium::Chimera { .. } | Originium::Shroud)
                    ),
                    "enemy_originium_mode",
                ),
                (
                    matches!(a.special.originium, Some(Originium::Chimera { .. })),
                    "enemy_originium_aura",
                ),
                (a.special.medic.is_some(), "enemy_heal"),
                (
                    matches!(a.special.medic, Some(Medic::Mephi { .. })),
                    "enemy_regen_aura",
                ),
                (
                    matches!(a.special.medic, Some(Medic::Singer(_))),
                    "enemy_medic_phase",
                ),
                (
                    matches!(neutral, Some(NeutralRule::Civilian { .. })),
                    "neutral:civilian",
                ),
                (
                    matches!(neutral, Some(NeutralRule::Civilian { .. })),
                    "neutral:death",
                ),
                (
                    matches!(neutral,Some(NeutralRule::Guard{range,..}) if range>0.),
                    "neutral:targeting",
                ),
                (
                    a.special.miner_engagement.is_some(),
                    "neutral:miner_engagement",
                ),
                (
                    matches!(
                        rule,
                        Some(Spawning::DropShell { .. } | Spawning::DiscardedShell)
                    ),
                    "enemy_summon:drop_shell",
                ),
                (matches!(rule, Some(Spawning::Tree)), "device:snow_tree"),
                (a.airborne, "enemy_airborne"),
                (a.stun_immune, "stun_immune"),
                (a.element_immune, "enemy_element_immune"),
                (a.status_resist, "status_resist"),
                (a.unblockable, "enemy_unblockable"),
                (a.required_block > 1 && !a.unblockable, "enemy_min_block"),
                (a.targets > 1, "enemy_multi_target"),
                (a.cross_splash, "enemy_cross_splash"),
                (a.square_splash, "enemy_square_splash"),
                (a.lowest_defense_first, "enemy_lowest_defense_first"),
                (
                    matches!(a.special.shred, Some(Shred::Acid(_))),
                    "enemy_acid",
                ),
                (
                    matches!(a.special.shred, Some(Shred::Rend(_))),
                    "enemy_rend",
                ),
                (a.special.frost.is_some(), "enemy_frost_aura"),
                (a.special.evade.is_some(), "enemy_evade"),
                (a.special.dead_spawn.is_some(), "enemy_summon:dead_spawn"),
                (a.special.fragment.is_some(), "enemy_fragment"),
                (
                    a.special.fragment.is_some_and(|r| r.arts_or_true_only),
                    "enemy_fragment_arts_or_true",
                ),
                (a.special.bomb.is_some(), "enemy_bomb_run"),
                (a.special.revive.is_some(), "enemy_revive"),
                (a.special.blast.is_some(), "enemy_blast"),
                (
                    a.special.seal.is_some() || a.special.winter.is_some(),
                    "enemy_seal",
                ),
                (a.special.winter.is_some(), "enemy_ice_burst"),
                (a.special.winter.is_some(), "enemy_rebirth_invulnerability"),
                (a.special.boom.is_some(), "enemy_boom"),
                (a.special.boom.is_some_and(|b| b.cold > 0), "enemy_cold"),
                (a.special.invisible, "enemy_invisible"),
                (a.special.refraction != 0, "enemy_refraction"),
            ] {
                if enabled {
                    mechanisms.insert(name.to_owned());
                }
            }
        }
        (mechanisms, gaps)
    }
}
