use super::*;
use crate::roster::skills::unsupported;
use crate::stage::frames;

type Parameters<'a> = BTreeMap<&'a str, f32>;

impl Window<'_> {
    pub(super) fn combination(
        self,
        text: &str,
        mut vars: Parameters<'_>,
        gaps: &mut Vec<String>,
    ) -> Option<Skill> {
        let mut state = Changes::default();
        let mut text = text.trim_end_matches(['，', '。', '；']);
        let mut can_stop = false;
        let mut ammo = None;
        let mut ammo_cost = 1;
        let duration = if self.ammo {
            if !matches!(self.duration, -1. | 0.)
                || text.contains("时会消耗子弹")
                || text.contains("每{attack@aim_interval}秒消耗")
                || text.contains("停止主动攻击敌人")
            {
                return None;
            }
            let (effects, ammunition) = text.rsplit_once("，攻击装有")?;
            let (amount, suffix) = ammunition.split_once('，')?;
            let rounds = match amount {
                "{attack@trigger_time}发弹药" => {
                    bounded_integer(vars.remove("attack@trigger_time")?, 10000)?
                }
                value => {
                    let count = value.strip_suffix("发子弹")?.parse::<u32>().ok()?;
                    if !(1..=10000).contains(&count)
                        || vars
                            .remove("attack@trigger_time")
                            .is_some_and(|v| v != count as f32)
                    {
                        return None;
                    }
                    count
                }
            };
            match suffix {
                "打完后结束（可随时停止技能）" | "打完后技能结束（期间可随时停止技能）" =>
                    {}
                "每次攻击消耗2发，打完后结束（可随时停止技能）" => {
                    ammo_cost = 2
                }
                "每次攻击消耗5发，打完后结束（可随时停止技能）" => {
                    ammo_cost = 5
                }
                "打完后技能结束（期间可随时停止技能）；每次部署只能释放3次" =>
                {
                    state.missing.insert("activation_limit");
                }
                "打完后技能结束（期间可随时停止技能），技能结束时获得两个陷阱" =>
                {
                    state.missing.insert("trap_recovery");
                }
                "全场有敌人进入灼燃损伤爆发时获得{ammo_recover}颗额外弹药，弹药打完后结束（可随时停止技能）" =>
                {
                    state.missing.insert("ammo_recovery");
                }
                _ => return None,
            }
            if rounds < u32::from(ammo_cost) {
                return None;
            }
            ammo = Some(rounds);
            can_stop = true;
            text = effects;
            u32::MAX
        } else if (0.1..=600.).contains(&self.duration) {
            if !self.automatic {
                for end in [
                    "该技能可随时主动关闭",
                    "可随时主动关闭技能",
                    "可主动关闭技能",
                    "可主动关闭（期间可随时停止技能）",
                    "可主动关闭技能（期间可随时停止技能）",
                ] {
                    if let Some(body) = text.strip_suffix(end) {
                        text = body.trim_end_matches(['，', '；']);
                        can_stop = true;
                        break;
                    }
                }
            }
            frames(self.duration).ok()?
        } else if self.on_deploy && matches!(self.duration, -1. | 0.) {
            u32::MAX
        } else if !self.automatic
            && matches!(self.duration, -1. | 0.)
            && text.starts_with("立即获得{cost}点")
        {
            state.immediate_dp(text, &mut vars)?;
            text = "";
            0
        } else if matches!(self.duration, -1. | 0.) {
            if let Some(body) = text
                .strip_suffix("，可主动关闭技能")
                .or_else(|| text.strip_suffix("，可主动关闭技能（期间可随时停止技能）"))
            {
                text = body;
                can_stop = true;
            }
            text = text
                .strip_suffix("技能持续时间无限")
                .or_else(|| text.strip_suffix("持续时间无限"))?
                .trim_end_matches(['，', '；', '。']);
            u32::MAX
        } else {
            return None;
        };
        if let Some(passive) = text.strip_prefix("被动效果：") {
            let separator = if self.automatic {
                "自动开启："
            } else {
                "主动效果："
            };
            text = passive.split_once(separator)?.1;
            state.missing.insert("passive");
        }
        let text = text.to_ascii_lowercase();
        let mut tail = text.as_str();
        while !tail.is_empty() {
            let (part, rest) = tail.split_once(['，', '；', '。']).unwrap_or((tail, ""));
            let part = part.trim();
            if !part.is_empty() && !state.apply(part, &mut vars, self.range.is_some())? {
                break;
            }
            tail = rest;
        }
        if state.periodic_dp.is_some_and(|(count, seconds)| {
            count as f32 * seconds > self.duration + 1. / FPS as f32
        }) {
            state.periodic_dp = None;
            state.missing.insert("periodic_dp_schedule");
        }
        if !state.active()
            || !(0.0..=10.).contains(&state.attack)
            || !(-1.0..=10.).contains(&state.defense)
            || state.hp <= -1.
            || state.hp > 10.
            || !(-100.0..=500.).contains(&state.speed)
            || !(0.1..=10.).contains(&state.attack_scale.unwrap_or(1.))
            || ![state.physical_dodge, state.arts_dodge, state.regen_ratio]
                .iter()
                .all(|v| (0.0..=1.).contains(v))
            || self.base_attack_time + state.attack_time <= 0.
            || (state.stop_attack && ammo.is_some())
        {
            return None;
        }
        let range = if state.range {
            Some(self.range?.offsets(false).ok()?)
        } else {
            if self.range.is_some() && duration > 0 {
                state.missing.insert("secondary_range");
            }
            None
        };
        let key = self.key;
        if !tail.is_empty() {
            unsupported(key, tail, "additional_window_effect", gaps);
        } else if state.missing.is_empty() {
            for (field, value) in vars {
                if value != 0. {
                    gaps.push(format!("skill:{key}:unmodeled_parameter:{field}"));
                }
            }
        }
        gaps.extend(
            state
                .missing
                .into_iter()
                .map(|why| format!("skill:{key}:{why}")),
        );
        Some(Skill::Window {
            id: key.into(),
            first: self.first,
            charge: self.charge,
            duration,
            automatic: self.automatic,
            on_deploy: self.on_deploy,
            charge_kind: self.charge_kind,
            range,
            ammo,
            ammo_cost,
            shadow: None,
            execute_scale: None,
            execute_damage: 0,
            can_stop,
            attack: state.attack,
            attack_scale: state.attack_scale.unwrap_or(1.),
            defense: state.defense,
            hp: state.hp,
            speed: state.speed,
            attack_time: state.attack_time,
            dp: state.dp,
            dp_per_attack: state.dp_per_attack,
            periodic_dp: state.periodic_dp,
            all_targets: state.all_targets,
            can_hit_air: state.can_hit_air,
            stop_attack: state.stop_attack,
            zero_block: state.zero_block,
            block: state.block,
            regen_ratio: state.regen_ratio,
            attacks_by_block: state.attacks_by_block,
            ignore_ranged_penalty: state.ignore_ranged_penalty,
            camouflage: state.camouflage,
            physical_dodge: state.physical_dodge,
            arts_dodge: state.arts_dodge,
            forward_extend: state.forward_extend,
            sluggish: state.sluggish,
            targets: state.targets,
            times: state.times,
            effect: state.effect,
            near_all: state.near_all,
        })
    }
}

#[derive(Default)]
struct Changes {
    range: bool,
    forward_extend: u8,
    attack: f32,
    defense: f32,
    hp: f32,
    speed: f32,
    attack_time: f32,
    attack_scale: Option<f32>,
    effect: Option<Effect>,
    targets: Option<u8>,
    times: Option<u8>,
    can_hit_air: bool,
    all_targets: bool,
    near_all: bool,
    ignore_ranged_penalty: bool,
    stop_attack: bool,
    zero_block: bool,
    attacks_by_block: bool,
    block: i8,
    regen_ratio: f32,
    physical_dodge: f32,
    arts_dodge: f32,
    camouflage: bool,
    sluggish: u32,
    dp: i32,
    dp_per_attack: i32,
    periodic_dp: Option<(u32, f32)>,
    missing: BTreeSet<&'static str>,
}

impl Changes {
    fn immediate_dp(&mut self, text: &str, vars: &mut Parameters<'_>) -> Option<()> {
        let missing: &[&str] = match text {
            "立即获得{cost}点费用；对周围所有敌人造成两次相当于攻击力{atk_scale:0%}的法术伤害，并令击中目标晕眩{stun}秒" => {
                &["instant_arts", "stun"]
            }
            "立即获得{cost}点费用；对周围所有敌人造成相当于攻击力{atk_scale:0%}的法术伤害，并使命中目标在{duration}秒内法术抗性-{-magic_resistance:0%}" => {
                &["instant_arts", "enemy_resistance_reduction"]
            }
            "立即获得{cost}点部署费用，并使樱桃三号自毁且对周围四格敌人造成相当于渡桥攻击力{aoe_damage_scale:0%}的物理伤害" => {
                &["summon_detonation"]
            }
            "立即获得{cost}点部署费用；对周围最多6名敌人造成两次相当于攻击力{atk_scale:0%}的物理伤害，并令击中目标晕眩{stun}秒；范围内友方单位获得{flamtl_s_2.prob:0%}的物理闪避，持续{flamtl_s_2.duration}秒" => {
                &["instant_physical", "stun", "ally_dodge"]
            }
            "立即获得{cost}点部署费用，并立刻刷新援军（如已存在则恢复其所有生命值）" => {
                &["summon_refresh"]
            }
            _ => return None,
        };
        self.dp = bounded_integer(vars.remove("cost")?, 99)? as i32;
        self.missing.extend(missing.iter().copied());
        self.missing.insert("instant_dp_timing");
        Some(())
    }

    fn active(&self) -> bool {
        self.range
            || self.forward_extend != 0
            || self.attack != 0.
            || self.defense != 0.
            || self.hp != 0.
            || self.speed != 0.
            || self.attack_time != 0.
            || self.attack_scale.is_some_and(|scale| scale != 1.)
            || self.effect.is_some()
            || self.targets.is_some()
            || self.times.is_some_and(|times| times > 1)
            || self.can_hit_air
            || self.all_targets
            || self.near_all
            || self.ignore_ranged_penalty
            || self.attacks_by_block
            || self.block != 0
            || self.regen_ratio != 0.
            || self.physical_dodge != 0.
            || self.arts_dodge != 0.
            || self.camouflage
            || self.sluggish != 0
            || self.dp != 0
            || self.dp_per_attack != 0
            || self.periodic_dp.is_some()
            || self.zero_block
    }

    fn interval(&mut self, vars: &mut Parameters<'_>, shorter: bool) -> Option<()> {
        let delta = vars.remove("base_attack_time")?;
        if delta != 0. && (delta < 0.) == shorter {
            self.attack_time = delta;
        } else {
            self.missing.insert("attack_interval_formula");
        }
        Some(())
    }

    fn targets(&mut self, vars: &mut Parameters<'_>, expected: Option<u8>) -> Option<()> {
        let count = match vars.remove("attack@max_target") {
            Some(value) => bounded_integer(value, 32)? as u8,
            None => expected?,
        };
        if expected.is_some_and(|e| count != e) {
            return None;
        }
        self.targets = Some(count);
        Some(())
    }

    fn range(&mut self, available: bool) {
        if available {
            self.range = true;
        } else {
            self.missing.insert("skill_range");
        }
    }

    fn periodic(&mut self, vars: &mut Parameters<'_>, total: &str) {
        let mut pairs = vars.keys().copied().filter_map(|key| {
            let prefix = key.strip_suffix("interval")?;
            if let Some((scope, _)) = total.rsplit_once('.') {
                if prefix.strip_suffix('.') != Some(scope) {
                    return None;
                }
            } else if !prefix.is_empty()
                && !prefix.ends_with("[cost].")
                && !prefix.ends_with("[add_cost_period].")
            {
                return None;
            }
            let cost = format!("{prefix}cost");
            (vars.get(cost.as_str()) == Some(&1.)).then_some((key, cost))
        });
        let pair = pairs.next().filter(|_| pairs.next().is_none());
        if let Some((interval, cost)) = pair
            && let Some(&seconds) = vars.get(interval)
            && seconds >= 1. / FPS as f32
            && let Some(points) = vars.remove(total).and_then(|v| bounded_integer(v, 1000))
        {
            vars.remove(interval);
            vars.remove(cost.as_str());
            self.periodic_dp = Some((points, seconds));
            self.missing.insert("periodic_dp_phase");
        } else {
            self.missing.insert("periodic_dp_schedule");
        }
    }

    fn support(&mut self, part: &str, vars: &mut Parameters<'_>) -> Option<bool> {
        match part {
            "阻挡数变为0" => self.zero_block = true,
            "持续时间内回复总共{value}点部署费用"
            | "技能持续时间内回复总共{value}点部署费用"
            | "逐渐回复总共{value}点部署费用"
            | "技能持续时间内逐渐获得{value}点部署费用" => {
                self.periodic(vars, "value")
            }
            "技能持续期间内逐渐获得{blackd_s_2[period].trig_cnt}点部署费用" => {
                self.periodic(vars, "blackd_s_2[period].trig_cnt")
            }
            "技能持续时间内逐渐获得{mitm_s_2[cost].display}点部署费用" => {
                self.periodic(vars, "mitm_s_2[cost].display")
            }
            "持续时间内逐渐获得{cost_period}点部署费用"
            | "技能持续时间内逐渐获得{cost_period}点部署费用" => {
                self.periodic(vars, "cost_period")
            }
            "期间逐渐回复{fake_cost}点费用" => self.periodic(vars, "fake_cost"),
            "立即获得{blackd_s_2[once].cost}点部署费用" => {
                self.dp = bounded_integer(vars.remove("blackd_s_2[once].cost")?, 99)? as i32;
            }
            "防御力+{blackd_s_2[period].def:0%}" => {
                self.defense = vars.remove("blackd_s_2[period].def")?
            }
            "阻挡数+{block_cnt}"
            | "阻挡数+1"
            | "阻挡数-1"
            | "技能持续时间内阻挡数+1"
            | "阻挡数+2且同时攻击所有阻挡的敌人" => {
                let value = vars.remove("block_cnt")?;
                if value.fract() != 0. || !(-16.0..=16.).contains(&value) {
                    return None;
                }
                self.block = value as i8;
                self.attacks_by_block |= part.contains("同时攻击");
            }
            "同时攻击所有阻挡的敌人" | "同时攻击阻挡的所有敌人" => {
                self.attacks_by_block = true
            }
            "每秒恢复最大生命的{hp_recovery_per_sec_by_max_hp_ratio:0%}"
            | "每秒额外恢复最大生命的{hp_recovery_per_sec_by_max_hp_ratio:0%}"
            | "每秒恢复{hp_recovery_per_sec_by_max_hp_ratio:0%}生命"
            | "每秒恢复{hp_recovery_per_sec_by_max_hp_ratio:0%}的最大生命值" => {
                self.regen_ratio = vars.remove("hp_recovery_per_sec_by_max_hp_ratio")?;
            }
            "获得{prob:0%}的物理闪避" => self.physical_dodge = vars.remove("prob")?,
            "额外获得物理闪避{jaksel_skill_2[evade].prob:0%}" => {
                self.physical_dodge = vars.remove("jaksel_skill_2[evade].prob")?;
            }
            "获得{prob:0%}的法术闪避" => self.arts_dodge = vars.remove("prob")?,
            "获得{prob:0%}的物理和法术闪避"
            | "获得75%的物理和法术闪避"
            | "并获得{prob:0%}物理和法术闪避" => {
                self.physical_dodge = vars.remove("prob")?;
                self.arts_dodge = self.physical_dodge;
            }
            "立即获得{prob:0%}的物理闪避和可吸收相当于自己最大生命{hp_ratio:0%}物理伤害的屏障" =>
            {
                self.physical_dodge = vars.remove("prob")?;
                self.missing.insert("physical_shield");
            }
            "获得迷彩" | "并获得迷彩" | "自身获得迷彩" | "进入迷彩状态" => {
                self.camouflage = true
            }
            "并使目标停顿{attack@sluggish}秒" | "且攻击会使目标停顿{attack@sluggish}秒" =>
            {
                self.sluggish = frames(vars.remove("attack@sluggish")?).ok()?;
            }
            "立即获得{cost}点部署费用"
            | "获得{cost}点部署费用"
            | "立刻获得{cost}点部署费用"
            | "技能开启时立即获得{cost}点部署费用"
            | "立即回复{cost}点部署费用"
            | "立即获得{cost}点费用" => {
                self.dp = bounded_integer(vars.remove("cost")?, 99)? as i32;
            }
            "每次攻击获得{cost}点部署费用" | "每次攻击时获得{cost}点部署费用" =>
            {
                self.dp_per_attack = bounded_integer(vars.remove("cost")?, 99)? as i32;
            }
            value if value.starts_with("每次攻击获得{cost}点部署费用并偷取目标") => {
                self.dp_per_attack = bounded_integer(vars.remove("cost")?, 99)? as i32;
                self.missing.insert("stat_steal");
            }
            "进入隐匿状态" | "自身获得隐匿" => {
                self.missing.insert("invisibility");
            }
            "自身与机动盾牌防御力+{def:0%}" | "自身和mon3tr的防御力+{def:0%}" => {
                self.defense = vars.remove("def")?;
                self.missing.insert("summon_defense");
            }
            "自身与流形攻击力+{atk:0%}" => {
                self.attack = vars.remove("atk")?;
                self.missing.insert("summon_attack");
            }
            "自身和拥有装置屏障的其他干员攻击力+{s1_atk:0%}" => {
                self.attack = vars.remove("s1_atk")?;
                self.missing.insert("device_aura");
            }
            "防御力+{s1_def:0%}" => self.defense = vars.remove("s1_def")?,
            "每次受到攻击时对目标造成相当于星熊攻击力{atk_scale:0%}的物理伤害" =>
            {
                self.missing.insert("counter_damage");
            }
            "且技能期间对同一目标的第三次攻击变为六连击" => {
                self.missing.insert("consecutive_target_hits");
            }
            "衡沙和所有发条羽兽攻击速度+{attack_speed}" => {
                self.speed = vars.remove("attack_speed")?;
                self.missing.insert("summon_speed");
            }
            "立即在战术点周围四格的所有近战位临时召唤磐蟹（不包括战术点本身）" =>
            {
                self.missing.insert("temporary_summon");
            }
            "浮游单元+{attack@cnt}" | "浮游单元+1" | "释放浮游单元锁定敌人攻击" =>
            {
                self.missing.insert("drone_control");
            }
            "治疗范围扩大" => {
                self.missing.insert("healing_range");
            }
            "攻击同时可治疗我方干员" => {
                self.missing.insert("concurrent_healing");
            }
            "自身免疫异常状态" => {
                self.missing.insert("status_immunity");
            }
            "立刻使技能就绪的【乌萨斯学生自治团】干员同时开启技能" => {
                self.missing.insert("ally_skill_trigger");
            }
            "可以攻击到范围外被阻挡的敌方单位" => {
                self.missing.insert("blocked_extra_range");
            }
            "技能开启时使自身周围的地面敌人战栗{not_combat}秒" => {
                self.missing.insert("tremble");
            }
            "对所有阻挡单位造成一次相当于攻击力{atk_scale:0%}的物理伤害并晕眩{stun}秒" =>
            {
                self.missing.extend(["instant_physical", "stun"]);
            }
            "立即流失{hp_ratio:0%}当前生命并获得相当于最大生命{scale:0%}的屏障" =>
            {
                self.missing.extend(["hp_loss", "shield"]);
            }
            "立即流失{hp_ratio:0%}当前生命" => {
                self.missing.insert("hp_loss");
            }
            "获得一层护盾（技能结束后消失）" => {
                self.missing.insert("shield");
            }
            "防御力+{jesca2_s_3[def].def:0%}" => {
                self.defense = vars.remove("jesca2_s_3[def].def")?
            }
            "攻击速度+{amgoat_s_1[a].attack_speed}" => {
                self.speed = vars.remove("amgoat_s_1[a].attack_speed")?
            }
            "防御力+{bison_s_2[self].def:0%}" => {
                self.defense = vars.remove("bison_s_2[self].def")?
            }
            "展开大盾并开启强磁场模式" => {
                self.missing.insert("magnetic_field");
            }
            "立即恢复所有生命" | "立即对自身进行一次相当于攻击力{heal_scale:0%}的治疗" =>
            {
                self.missing.insert("instant_self_heal");
            }
            "立即触发第一天赋" => {
                self.missing.insert("talent_trigger");
            }
            "立即对周围所有敌人造成相当于攻击力{atk_scale:0%}的法术伤害并将其中的地面可达目标传送至自身位置" =>
            {
                self.missing.extend(["instant_arts", "displacement"]);
            }
            "立即标记一个敌方单位（优先重量较重的萨卡兹种族敌人）使其更容易受到我方的攻击且防御力{def:0%}" =>
            {
                self.missing.extend(["target_mark", "enemy_defense_change"]);
            }
            "每秒流失{attack@value}点生命" => {
                self.missing.insert("hp_loss");
            }
            "并使自身攻击过和攻击过自身的敌人每秒受到{attack@damage}点真实伤害" =>
            {
                self.missing.insert("true_damage_over_time");
            }
            "自身受到的伤害提升{fake_damage:0%}" => {
                self.missing.insert("damage_taken_increase");
            }
            "对攻击范围内所有单位造成一次相当于攻击力{atk_scale:0%}的法术伤害使其停顿并失去特殊能力" =>
            {
                self.missing.extend(["instant_arts", "silence", "sluggish"]);
            }
            "持续{sluggish}秒" if self.missing.contains("sluggish") => {}
            "攻击范围改为前方无限长的直线" => {
                self.missing.insert("unlimited_forward_range");
            }
            "生命上限+{max_hp}" => {
                self.missing.insert("flat_hp");
            }
            "第一天赋效果提升至{talent_scale}倍"
            | "第一天赋的效果提升至{talent_scale}倍"
            | "第一天赋的伤害提升至{talent_scale}倍"
            | "天赋效果提升至{talent_scale}倍" => {
                self.missing.insert("talent_change");
            }
            "技能持续期间内干员的生命值始终不会低于1" => {
                self.missing.insert("hp_floor");
            }
            "全场所有敌人失重" => {
                self.missing.insert("levitate_weight");
            }
            "技能自动开启" | "技能会自动开启" | "技能开启时" => {}
            _ => return Some(false),
        }
        Some(true)
    }

    // 只消费从开头连续匹配的独立条款，遇到条件、对象切换或复合从句就停。
    fn apply(&mut self, part: &str, vars: &mut Parameters<'_>, has_range: bool) -> Option<bool> {
        match part {
            "攻击力+{atk:0%}" | "自身攻击力+{atk:0%}" | "技能持续时间内攻击力+{atk:0%}" => {
                self.attack = vars.remove("atk")?
            }
            "攻击力+{nian_s_3[self].atk:0%}" => {
                self.attack = vars.remove("nian_s_3[self].atk")?
            }
            "攻击力+{waaifu_s_1[self].atk:0%}" => {
                self.attack = vars.remove("waaifu_s_1[self].atk")?
            }
            "攻击力+{pinecn_s_2[a].atk:0%}" => self.attack = vars.remove("pinecn_s_2[a].atk")?,
            "防御力+{def:0%}" | "自身防御力+{def:0%}" => {
                self.defense = vars.remove("def")?
            }
            "防御力降至0" => self.defense = -1.,
            "防御力-{-def:0%}" => self.defense = vars.remove("def")?,
            "攻击力和防御力+{atk:0%}" | "攻击力和防御力各+{atk:0%}" | "攻击力和防御力+{def:0%}" =>
            {
                self.attack = vars.remove("atk")?;
                self.defense = vars.remove("def")?;
            }
            "攻击力、防御力和生命上限各+{atk:0%}" => {
                self.attack = vars.remove("atk")?;
                self.defense = vars.remove("def")?;
                self.hp = vars.remove("max_hp")?;
            }
            "生命上限+{max_hp:0%}"
            | "生命值+{max_hp:0%}"
            | "最大生命值+{max_hp:0%}"
            | "最大生命值-{-max_hp:0%}" => self.hp = vars.remove("max_hp")?,
            "攻击速度+{attack_speed}"
            | "攻击速度+{attack_speed:0}"
            | "攻击速度-{-attack_speed}"
            | "自身攻击速度+{attack_speed}"
            | "自身的攻击速度+{attack_speed}" => self.speed = vars.remove("attack_speed")?,
            "攻击速度+{attack_speed:0}且同时攻击{attack@max_target:0}个敌人" => {
                self.speed = vars.remove("attack_speed")?;
                self.targets(vars, None)?;
            }
            "攻击前摇和攻击间隔增大" => {
                self.interval(vars, false)?;
                self.missing.insert("windup");
            }
            "攻击间隔缩短"
            | "攻击间隔略微缩短"
            | "攻击间隔稍微缩短"
            | "攻击间隔一定程度缩短"
            | "攻击间隔较大幅度缩短"
            | "攻击间隔小幅缩短"
            | "攻击间隔较小幅度缩短"
            | "攻击间隔少量缩短"
            | "攻击间隔大幅缩短"
            | "之后攻击间隔大幅度缩短"
            | "之后自身攻击间隔极大幅度缩短"
            | "攻击间隔大幅度缩短"
            | "攻击间隔极大幅度缩短"
            | "攻击间隔超大幅度缩短"
            | "攻击间隔大幅缩小"
            | "攻击间隔减小" => self.interval(vars, true)?,
            "攻击间隔增大"
            | "攻击间隔略微增大"
            | "攻击间隔稍微增大"
            | "攻击间隔大幅增大"
            | "攻击间隔延长"
            | "攻击间隔略微延长"
            | "攻击间隔稍微延长" => self.interval(vars, false)?,
            "攻击距离缩短"
            | "攻击距离延长"
            | "攻击距离加长"
            | "攻击范围改变"
            | "攻击范围扩大"
            | "攻击范围增大"
            | "攻击范围缩小"
            | "攻击范围缩短"
            | "攻击范围改为前方3格"
            | "攻击范围改为前方4格" => self.range(has_range),
            "攻击距离+{ability_range_forward_extend}"
            | "攻击范围+{ability_range_forward_extend}格"
            | "攻击距离+{ability_range_forward_extend}格"
            | "攻击范围向前延伸一格" => {
                self.forward_extend =
                    bounded_integer(vars.remove("ability_range_forward_extend")?, 128)? as u8;
            }
            "攻击距离+1" => {
                if has_range {
                    self.range = true;
                } else if vars.remove("ability_range_forward_extend") == Some(1.) {
                    self.forward_extend = 1;
                } else {
                    self.missing.insert("forward_range");
                }
            }
            "攻击变为二连击" | "攻击变为2连击" | "攻击变为2连射" | "攻击造成两次伤害" => {
                self.times = Some(2)
            }
            "攻击变为二连击并造成法术伤害" => {
                self.times = Some(2);
                self.effect = Some(Effect::Arts);
            }
            "攻击变为三连击" | "攻击变为3连射" => self.times = Some(3),
            "攻击变为{attack@times}连射" | "攻击变为{attack@times}连击" => {
                self.times = Some(bounded_integer(vars.remove("attack@times")?, 16)? as u8);
            }
            "每次攻击变为攻击力{attack@atk_scale:0%}的{attack@times}连发" => {
                self.times = Some(bounded_integer(vars.remove("attack@times")?, 16)? as u8);
                self.attack_scale = Some(vars.remove("attack@atk_scale")?);
            }
            "攻击变为攻击力{attack@atk_scale:0%}的9连发" => {
                self.times = Some(9);
                self.attack_scale = Some(vars.remove("attack@atk_scale")?);
            }
            "每次射击造成相当于攻击力{attack@atk_scale:0%}的伤害"
            | "攻击时攻击力提升至{attack@atk_scale:0%}" => {
                self.attack_scale = Some(vars.remove("attack@atk_scale")?);
            }
            "每次攻击造成相当于攻击力{attack@atk_scale:0%}的物理伤害"
            | "每次攻击造成攻击力{attack@atk_scale:0%}的物理伤害" => {
                self.attack_scale = Some(vars.remove("attack@atk_scale")?);
                self.effect = Some(Effect::Physical);
            }
            "每次攻击造成相当于攻击力{attack@s2_atk_scale:0%}的物理伤害"
            | "每次攻击造成相当于攻击力{attack@s2_atk_scale:0%}的物理伤害且有{attack@s2_buff_prob:0%}概率晕眩目标{attack@s2_stun}秒" =>
            {
                self.attack_scale = Some(vars.remove("attack@s2_atk_scale")?);
                self.effect = Some(Effect::Physical);
                if part.contains("概率晕眩") {
                    self.missing.insert("stun_proc");
                }
            }
            "攻击造成相当于攻击力{attack@atk_scale:0%}的法术伤害"
            | "每次攻击造成相当于攻击力{attack@atk_scale:0%}的法术伤害"
            | "攻击造成{attack@atk_scale:0%}的法术伤害" => {
                self.attack_scale = Some(vars.remove("attack@atk_scale")?);
                self.effect = Some(Effect::Arts);
            }
            "伤害类型变为法术" | "普通攻击造成法术伤害" | "普通攻击的伤害类型变为法术" => {
                self.effect = Some(Effect::Arts)
            }
            "伤害类型变为物理" => self.effect = Some(Effect::Physical),
            "每次攻击对最多{attack@max_target}个敌人造成法术伤害" => {
                self.targets(vars, None)?;
                self.effect = Some(Effect::Arts);
            }
            "同时攻击{attack@max_target:0}个目标造成攻击力{attack@atk_scale:0%}的法术伤害" =>
            {
                self.targets(vars, None)?;
                self.attack_scale = Some(vars.remove("attack@atk_scale")?);
                self.effect = Some(Effect::Arts);
            }
            "攻击变为随机对攻击范围内至多{attack@max_target}个敌人发射熔岩" => {
                self.targets(vars, None)?;
                self.missing.insert("random_target");
            }
            "同时攻击{attack@max_target}个目标"
            | "同时攻击{attack@max_target:0}个目标"
            | "同时攻击{attack@max_target}名敌人"
            | "最多可以同时攻击{attack@max_target}个目标"
            | "可以攻击{attack@max_target}个敌人"
            | "可以同时攻击{attack@max_target}个敌方单位" => self.targets(vars, None)?,
            "额外攻击一个目标"
            | "额外攻击一名目标"
            | "额外攻击1个目标"
            | "额外攻击1名敌人"
            | "攻击目标数+1"
            | "同时攻击2个目标"
            | "同时攻击2名敌人"
            | "同时攻击两名敌人"
            | "治疗目标数+1"
            | "每次可额外治疗一名单位" => self.targets(vars, Some(2))?,
            "额外攻击两个目标"
            | "额外攻击2个目标"
            | "并额外攻击2个目标"
            | "攻击目标数+2"
            | "可同时攻击3名敌人" => self.targets(vars, Some(3))?,
            "攻击目标数+3" => self.targets(vars, Some(4))?,
            "每次攻击额外攻击2个目标" => {
                if vars.remove("attack@times").is_some_and(|n| n != 1.) {
                    return None;
                }
                self.targets(vars, Some(3))?;
            }
            "每次攻击对主目标额外射击一次" => {
                self.missing.insert("primary_extra_hit");
            }
            "同时攻击攻击范围内所有敌人" | "同时攻击攻击范围内的所有敌人" => {
                self.all_targets = true
            }
            "对攻击范围内的所有敌人应用特性加成" | "攻击时对攻击范围内的所有敌人应用特性加成" => {
                self.near_all = true
            }
            "可攻击空中单位" | "可以攻击空中单位" | "可以攻击空中目标" => {
                self.can_hit_air = true
            }
            "远程攻击不再降低攻击力" | "远程攻击不再降低伤害" => {
                self.ignore_ranged_penalty = true
            }
            "停止攻击" | "停止攻击敌人" => self.stop_attack = true,
            "停止攻击并专心对周围友方角色进行治疗"
            | "停止攻击并专心对周围的友方角色进行治疗"
            | "停止攻击并专心对周围友方单位进行治疗" => {
                self.effect = Some(Effect::Heal);
                self.range(has_range);
                self.interval(vars, false)?;
            }
            "停止攻击专注治疗范围内至多两名我方单位" => {
                self.effect = Some(Effect::Heal);
                self.targets(vars, Some(2))?;
                self.range(has_range);
            }
            _ => return self.support(part, vars),
        }
        Some(true)
    }
}
