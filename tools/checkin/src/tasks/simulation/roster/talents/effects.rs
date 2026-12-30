use super::{array, n, parse, profession, s, OnceLock, Regex, Talents, Value};

#[derive(Clone, Copy)]
pub(crate) enum Effect {
    DeployShield {
        initial: f64,
        per_kill: f64,
        cap: f64,
    },
    DeployHeal(f64),
    DeployBurst(f64, f64),
    DeployStun(f64),
    DeployRandomSp(f64, f64),
    DeployRegen(f64, f64),
    SpUntilCast(i64, f64),
    Conceal(f64),
    FirstAttack(f64),
    TimedBomb {
        delay: f64,
        scale: f64,
        duration: f64,
        fragile: f64,
    },
    CastBurst(f64, bool),
    HealOnHit(f64, f64),
    HitSp {
        chance: f64,
        sp: f64,
        share: bool,
    },
    DealSp(f64, f64),
    Hold(f64, f64),
    ResDown {
        chance: f64,
        ratio: f64,
        seconds: f64,
    },
    Poison {
        seconds: f64,
        flat: f64,
        ratio: f64,
        stacks: f64,
    },
    ExtraArts(f64),
    IsolatedArts(f64),
    DefArts(f64),
    HeavyPierce(f64, f64),
    ChancePierce(f64, f64, bool),
    PrimaryBlast {
        main: f64,
        chance: f64,
        blast: f64,
        stun: f64,
    },
    VersusFull(f64, f64),
    VersusHp {
        threshold: f64,
        bonus: f64,
        high: bool,
    },
    VersusBlocked(bool, f64),
    VersusOtherBlock(f64),
    KillHeal(f64),
    KillBlockedHeal(f64),
    KillHp(f64, i64),
    KillAs(f64, i64),
    KillAtk(f64, i64),
    IdleShield(f64, f64),
    IdleAttack(f64, f64),
    Regen(bool, f64),
    SelfBlock(f64, f64),
    MultiBlock(f64),
    HpAtk(f64, f64),
    MissingHp {
        max: f64,
        ratio: f64,
        speed: bool,
    },
    TimedSpeed(f64, f64, f64),
    Solo(f64),
    IntactSpeed(f64),
    Aura {
        role: &'static str,
        atk: f64,
        speed: f64,
        regen: f64,
    },
    AreaMelee(f64),
    AreaSpeed(f64),
    AreaGuard(f64, f64),
    HealAura(f64),
    Shelter(f64, f64),
    LowHpFragile(f64, f64),
    AreaRes(f64),
    EnemySlow(f64, f64),
}

impl Talents {
    pub(super) fn effects_from(&mut self, desc: &str, active: &Value) {
        use Effect::*;
        let board = |name: &str| {
            array(&active["blackboard"])
                .iter()
                .find(|entry| s(&entry["key"]) == name)
                .map_or(0.0, |entry| n(&entry["value"]))
        };
        let mut values = [0.0; 6];
        let mut index = 0;
        // 文本判定生效条件，数值取当前已解锁档位。保留百分号以区分固定值和相对加成。
        let form =
            pattern!(r"(\d+(?:\.\d+)?)(%?)").replace_all(desc, |cap: &regex::Captures<'_>| {
                let percent = &cap[2] == "%";
                if let Some(v) = values.get_mut(index) {
                    *v = parse(&cap[1]) / if percent { 100.0 } else { 1.0 };
                }
                index += 1;
                if percent {
                    "#%"
                } else {
                    "#"
                }
            });
        let [a, b, c, d, ..] = values;
        let form = form.as_ref();
        if let Some(cap) = pattern!(r"攻击敌人时额外回复(\d+)点技力").captures(desc) {
            self.attack_sp = parse(&cap[1]);
        }
        if let Some(cap) = pattern!(r"消灭敌人后额外获得(\d+)点技力").captures(desc) {
            self.kill_sp = parse(&cap[1]);
        }
        if let Some(cap) = pattern!(r"治疗目标时使其获得\+?(\d+)点?技力").captures(desc)
        {
            self.heal_sp = parse(&cap[1]);
        }
        let role = desc
            .split_once('【')
            .and_then(|(_, r)| r.split_once('】'))
            .map_or("", |(r, _)| profession(r));
        let effect = match form {
            "攻击时有#%的几率连续攻击两次" => { self.double_chance = a; return; }
            "攻击无视敌人#%的防御力" => { self.def_pierce = a; return; }
            "攻击无视目标#法术抗性" | "无视攻击目标#法术抗性" | "自身与浮游单元无视敌人#点法术抗性" => { self.res_pierce = a; return; }
            "攻击无视目标#防御力" | "攻击时无视目标#的防御力" => { self.pierce = a; return; }
            "获得#%的物理与法术闪避" => { self.dodge = self.dodge.max(a); return; }
            "攻击飞行目标时，攻击力+#%" => { self.vs_flying = a; return; }
            "自身受到的治疗量+#%" => { self.heal_taken = a; return; }
            "防御力+#%，自身治疗量提升#%" => { self.heal_output = b; *self.percent.entry("def").or_default() += a; return; }
            "有#%的几率额外治疗一名友方单位" => { self.extra_heal_chance = a; return; }
            "超出自身生命上限的生命值可转化为屏障；最多不超过自身最大生命值的#%" => { self.shield_cap = a; return; }
            "首次部署时，攻击力+#%，费用-#" => { self.discount = b; FirstAttack(a) }
            "部署后立即随机获得#~#点技力" => DeployRandomSp(a,b),
            "部署后#秒内技力自然回复速度+#/秒" => DeployRegen(a,b),
            "部署后第#次开启技能之前，技力自然回复速度+#/秒" => SpUntilCast(a as i64,b),
            "部署后隐匿#秒" => Conceal(a),
            "部署后立即对攻击范围内一个敌人投掷闪光弹，使其和周围敌人晕眩#秒" => DeployStun(a),
            "部署后立刻恢复全体友方单位的生命值，恢复量为末药攻击力的#%" => DeployHeal(a),
            "部署经过#秒后，对周围#格内的所有敌人造成相当于攻击力#%的物理伤害，并令其获得#秒#%的脆弱效果，之后自身强制退出战场" =>
                TimedBomb { delay:a, scale:c, duration:d, fragile:values[4] },
            "每次受到伤害时，治疗自身#点生命值；生命值低于#%时，治疗效果提升至#点生命值" => HealOnHit(a,c),
            "受到攻击时，有#%几率回复#点技力" => HitSp {chance:a, sp:b, share:false},
            "受到攻击时，回复自己和周围一格内随机一名友方角色#点技力" => HitSp {chance:1.0, sp:a, share:true},
            "造成伤害时有#%的几率额外回复#点技力" => DealSp(a,b),
            "攻击时对攻击目标造成#秒的停顿" => Hold(1.0,a),
            "攻击时有#%的几率对攻击目标造成#秒的停顿" | "攻击时有#%的几率使目标束缚#秒" => Hold(a,b),
            "攻击使目标法术抗性-#%，持续#秒" => ResDown {chance:1.0, ratio:a, seconds:b},
            "攻击时有#%的几率使目标法术抗性-#%，持续#秒" => ResDown {chance:a, ratio:b, seconds:c},
            "攻击使目标中毒，在#秒内每秒受到#点法术伤害" => Poison {seconds:a, flat:b, ratio:0.0, stacks:1.0},
            "攻击使未被阻挡的敌人流血，每秒受到相当于奥斯塔攻击力#%的法术伤害（不受特性影响），持续#秒" => Poison {seconds:b, flat:0.0, ratio:a, stacks:1.0},
            "若攻击目标周围没有其他敌人，攻击对其额外造成相当于攻击力#%的法术伤害" => IsolatedArts(a),
            "攻击额外造成攻击力#%的法术伤害" => ExtraArts(a),
            "攻击时对目标额外造成相当于其防御力#%的法术伤害" => DefArts(a),
            "攻击重量较重（重量等级大于等于#）的敌人时，无视其防御力的#%" => HeavyPierce(a,b),
            "对敌人造成物理伤害时有#%概率无视其#%防御力，对空中单位概率提升至#%" => ChancePierce(a,b,true),
            "攻击时有#%的几率无视目标的防御" => ChancePierce(a,1.0,false),
            "攻击命中生命值为满的敌人时攻击力提升至#%，并额外回复#点技力" => VersusFull(a,b),
            "攻击生命值低于#%的敌人伤害提高#%" => VersusHp {threshold:a, bonus:b, high:false},
            "攻击生命值高于#%的敌人时造成的伤害提高#%" => VersusHp {threshold:a, bonus:b, high:true},
            "攻击未被阻挡的敌人时攻击力提升至#%" => VersusBlocked(false,a - 1.0),
            "攻击被阻挡的敌人造成伤害提升#%" => VersusBlocked(true,a),
            "对未被自身阻挡的敌人造成的伤害提升#%" => VersusOtherBlock(a),
            "周围#格内有敌人倒下时，恢复自身最大生命值#%的生命" => KillHeal(b),
            "自身阻挡的敌方单位被击杀时，回复自身#%的生命" => KillBlockedHeal(a),
            "每击杀一名敌人后自身的生命上限提高#，最多可以叠加#次" => KillHp(a,b as i64),
            "若#秒内未主动攻击，获得相当于生命上限#%的屏障，失去屏障后重新计时" => IdleShield(a,b),
            "如果#秒内没有主动攻击过，下次攻击造成相当于攻击力#%的物理伤害" => IdleAttack(a,b),
            "未阻挡敌人时攻击速度+#，阻挡敌人时攻击力+#%" => SelfBlock(a,b),
            "阻挡两个以上的敌人时，攻击力和防御力+#%" => MultiBlock(a),
            "在场时，自身获得最高+#攻击速度的坚忍（损失#%生命值时达到最大加成）" => MissingHp {max:a, ratio:b, speed:true},
            "在场时，自身获得最高+#%攻击力的坚忍（损失#%生命值时达到最大加成）" => MissingHp {max:a, ratio:b, speed:false},
            "每在场上停留#秒，攻击速度+#，最多可以叠加#次" => TimedSpeed(a,b,c),
            "当周围四格内没有其他友方单位时，攻击力和防御力各+#%" => Solo(a),
            "攻击速度+#，自身受到伤害后失去该效果" => IntactSpeed(a),
            "在场时周围#格内的近战友方单位攻击力+#%" => AreaMelee(b),
            "自身与周围#格友方干员攻速+#" => AreaSpeed(b),
            "自身与周围#格友方单位受到的物理伤害减少#%，且此范围内每个友方单位使维娜攻击力+#%" => AreaGuard(b,c),
            "在场时，全地图的友方单位医疗效果提高#%" => HealAura(a),
            "攻击范围内的友军生命少于#%时，使其获得#%的庇护" => Shelter(a,b),
            "攻击范围内的敌人生命少于#%时，令其获得#%的脆弱效果" => LowHpFragile(a,b),
            "攻击范围内的敌军法术抗性-#%" => AreaRes(a),
            "场上所有敌人攻击速度-#，移动速度-#%" => EnemySlow(a,b),
            _ if form.starts_with("部署后立即获得相当于生命上限#%的屏障") => DeployShield {initial:a, per_kill:b, cap:c},
            _ if form.starts_with("部署时对周围四格敌人造成#%攻击力的真实伤害") => DeployBurst(a,b),
            _ if form.starts_with("开启技能时，派出裂云兽进行攻击") => CastBurst(a,false),
            _ if form.starts_with("开启技能时，使攻击范围内所有地面地块落雷") => CastBurst(a,true),
            _ if form.starts_with("攻击时对主目标的攻击力提升至") && board("attack@bomb_atk_scale") > 0.0 =>
                PrimaryBlast {main:board("attack@main_atk_scale"), chance:board("attack@prob"), blast:board("attack@bomb_atk_scale"), stun:board("attack@stun")},
            _ if form.starts_with("攻击和储存的能量使目标在#秒内每秒受到#点法术伤害") => Poison {seconds:a, flat:b, ratio:0.0, stacks:c.max(1.0)},
            _ if form.starts_with("每次攻击至少造成#%攻击力的伤害") => {self.min_damage = a; return;}
            _ if form.starts_with("每击杀") && form.contains("叠加#次") && (form.contains("攻速") || form.contains("攻击速度")) => KillAs(a,b as i64),
            _ if form.contains("击杀一名敌人时") && form.contains("最多可叠加#层") && form.contains("攻击力") => KillAtk(a,b as i64),
            _ if form.starts_with("技能未开启时，每秒") && form.contains("#%") => Regen(false,a),
            _ if form.starts_with("技能开启时，每秒") && form.contains("#%") => Regen(true,a),
            _ if form.starts_with("生命值高于#%时获得") && form.contains("攻击力的精力充沛") => HpAtk(a,b),
            _ if !role.is_empty() && form.starts_with("在场时，所有") && form.ends_with("干员攻击力+#%") => Aura {role, atk:a, speed:0.0, regen:0.0},
            _ if !role.is_empty() && form.starts_with("在场时，所有") && form.ends_with("职业干员攻速+#") => Aura {role, atk:0.0, speed:a, regen:0.0},
            _ if !role.is_empty() && form.starts_with("在场时，所有") && form.ends_with("干员每秒回复#点生命") => Aura {role, atk:0.0, speed:0.0, regen:a},
            _ => return,
        };
        self.effects.push(effect);
    }
}
