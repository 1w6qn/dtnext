use super::{number_after, ordinal, Effects, Package, Record, RelicBuff};

impl Effects {
    fn read_values(&mut self, text: &str, values: &[(&'static str, &str, &str)]) {
        for &(key, before, after) in values {
            self.read(text, key, before, after);
        }
    }

    fn read_flags(&mut self, text: &str, flags: &[(&str, &str)]) {
        for &(key, phrase) in flags {
            if text.contains(phrase) {
                self.add(key, 1);
            }
        }
    }
}

pub(super) fn rogue_1(text: &str, effects: &mut Effects) {
    effects.read_flags(
        text,
        &[
            ("start.manuscript", "初始随机获得一份剧作家手稿"),
            ("start.negative", "初始改为随机获得一个负面效果收藏品"),
            ("start.reforged", "初始改为随机获得一个重铸的负面效果收藏品"),
            (
                "ending.enhanced",
                "使探索走向不同结局的事件出现概率大幅提升",
            ),
            ("drama.scarlet", "古堡中会上演猩红剧目"),
        ],
    );
    effects.read_values(
        text,
        &[
            ("elite.hp", "所有精英和领袖敌人的生命值", "%"),
            (
                "emergency.atkHp",
                "紧急作战和险路恶敌中，敌人的攻击力和生命",
                "%",
            ),
        ],
    );
}

pub(super) fn rogue_2(detail: &Record<'_>, text: &str, effects: &mut Effects) {
    effects.read_values(
        text,
        &[
            ("ep", "受到的元素损伤提高", "%"),
            ("enemy.res", "所有敌人法术抗性", ""),
            ("boss.atkDef", "所有领袖单位攻击力和防御力额外", "%"),
            ("sanity", "初始灯火", ""),
            ("enemy.move", "所有敌人的移动速度", "%"),
            ("enemy.asp", "所有敌人的攻击速度", ""),
            ("elite.hp", "所有精英和领袖单位生命值", "%"),
            (
                "elite.atkDefHp",
                "所有精英和领袖单位攻击力、防御力和生命值额外",
                "%",
            ),
        ],
    );
    floor_curse(detail, text, effects);
    if text.contains("组合排异反应将取代基础排异反应") {
        effects.add("mutation.combined", 1);
    }
}

fn floor_curse(detail: &Record<'_>, text: &str, effects: &mut Effects) {
    let Some((floor, reward)) = text
        .strip_prefix('第')
        .and_then(|s| s.split_once("层初始随机获得"))
    else {
        return;
    };
    let (Some(floor), Some(count)) = (ordinal(floor), number_after(reward, "", "个遭诅古物"))
    else {
        return;
    };
    let zone = format!("zone_{floor}");
    if detail.dict_record("Zones", &zone).is_none() || count <= 0 {
        return;
    }
    let mut buff = RelicBuff::scalar("zone_into_random_relic", "count", count as f64);
    buff.entries.push(("zone".into(), None, Some(zone)));
    buff.entries
        .push(("sub_type".into(), None, Some("CURSE".into())));
    effects.rows.push("enterFloor", buff);
}

pub(super) fn rogue_3(detail: &Record<'_>, text: &str, effects: &mut Effects) {
    floor_vision(detail, text, effects);
    effects.read_values(
        text,
        &[
            ("chaos.imperfect", "非完美作战额外增加", "点坍缩值"),
            ("chaos.increment", "进入新层增长的坍缩值递增", "点"),
            ("elite.atk", "精英敌人的攻击力", "%"),
            ("enemy.atk", "所有敌人的攻击力", "%"),
            ("enemy.def", "所有敌人的防御力", "%"),
            ("enemy.hp", "，生命值", "%"),
            ("enemy.resist", "所有敌人受到的物理和法术伤害", "%"),
            ("boss.resist", "领袖敌人受到的物理和法术伤害", "%"),
            ("elite.resist", "精英和领袖敌人受到的物理和法术伤害", "%"),
            ("chaos.deepen", "坍缩值", "以上时坍缩范式更容易加深"),
        ],
    );
    // The elite phrase also matches the boss phrase, so cancel that extra entry.
    if text.contains("精英和领袖敌人受到") {
        if let Some(n) = number_after(text, "领袖敌人受到的物理和法术伤害", "%") {
            effects.add("boss.resist", -n);
        }
    }
    if let Some(n) = number_after(text, "所有敌人的攻击力、防御力、生命值", "%") {
        for key in ["enemy.atk", "enemy.def", "enemy.hp"] {
            effects.add(key, n);
        }
    }
}

fn floor_vision(detail: &Record<'_>, text: &str, effects: &mut Effects) {
    let Some((floors, suffix)) = text
        .strip_prefix("进入第")
        .and_then(|s| s.split_once("层时抗干扰指数"))
    else {
        return;
    };
    let (Some(levels), Some(value)) = (
        floors.split('、').map(ordinal).collect::<Option<Vec<_>>>(),
        number_after(suffix, "", ""),
    ) else {
        return;
    };
    for floor in levels {
        let zone = format!("zone_{floor}");
        if detail.dict_record("Zones", &zone).is_none() {
            continue;
        }
        let mut buff = RelicBuff::scalar("zone_into_reward", "count", value as f64);
        buff.entries
            .push(("id".into(), None, Some("rogue_3_vision".into())));
        buff.entries.push(("zone".into(), None, Some(zone)));
        effects.rows.push("enterFloor", buff);
    }
}

pub(super) fn rogue_4(text: &str, effects: &mut Effects) {
    effects.read_values(
        text,
        &[
            ("spike.hp", "<年代之刺>与<饮泣之刺>的最大生命值", "%"),
            ("route.verticalCost", "开通纵向通路消耗的构想", ""),
            ("necrosis.received", "我方单位受到的凋亡损伤提升", "%"),
            (
                "era.enemy.resist",
                "处于年代印痕中的敌人受到的物理与法术伤害降低",
                "%",
            ),
            ("elite.hp", "精英及领袖敌人的生命值", "%"),
            ("elite.atk", "精英及领袖敌人的攻击力", "%"),
            (
                "elite.resist",
                "精英及领袖敌人受到的物理与法术伤害降低",
                "%",
            ),
        ],
    );
    if text.contains("更容易进入年代") {
        effects.add("era.rateUp", 1);
    }
}

pub(super) fn rogue_5(text: &str, effects: &mut Effects) {
    effects.read_values(
        text,
        &[
            ("enemy.hp", "所有敌人的生命值", "%"),
            ("talisman.hp", "便符的生命值", "%"),
            ("enemy.resist", "所有敌人受到物理和法术伤害降低", "%"),
            ("elite.defHp", "精英和领袖敌人防御力、生命值", "%"),
            ("enemy.atk", "所有敌人的攻击力", "%"),
            ("statue.hp", "<雕伥>的最大生命值", "%"),
            ("boss.resist", "领袖敌人受到伤害降低", "%"),
            ("chess.atkHp", "“瑕”的攻击力和生命值", "%"),
            ("enemy.asp", "所有敌人攻击速度", ""),
            ("boss.atk", "领袖敌人攻击力", "%"),
        ],
    );
    effects.read_flags(
        text,
        &[
            ("copper.extra", "初始钱盒加入更多大炎通宝"),
            ("copper.replace", "初始钱盒中的大炎通宝替换为特殊厉钱"),
            ("shop.ticketSurcharge", "刷新商店和重新投钱会消耗更多的票券"),
            ("copper.redrawSurcharge", "重新投钱会消耗更多的票券"),
            ("wrath.strong", "岁时的影响更加强大"),
            ("sky.weak", "岁兽残识中的敌人极为虚弱"),
            ("sky.more", "岁兽残识中的作战数量增加"),
            ("boss.barrier", "切换晦明状态后获得更多的屏障"),
            ("boss.cannon", "遭到“岁”拍击"),
            ("boss.beast", "“后兽”生命值提升"),
            ("boss.sword", "“敛傲”“愠怒”攻击力提升"),
            ("boss.cards", "“醉生”“谋炎”效果增强"),
            ("boss.dodge", "闪避所有非自身阻挡单位"),
            ("copper.harm", "受符的干员对自身及周围单位造成伤害"),
            ("copper.atk", "受符的干员攻击力降低"),
            ("hidden.enemies", "部分战斗中出现额外的敌人"),
        ],
    );
}

pub(super) fn rogue_6(pkg: &Package, detail: &Record<'_>, text: &str, effects: &mut Effects) {
    effects.read_flags(
        text,
        &[
            ("failure.support", "失败时下次探索获得“特勤任务影像”"),
            ("failure.supportStop", "失败后不再获得“特勤任务影像”"),
        ],
    );
    shop_refresh_cost(pkg, detail, text, effects);
    effects.read_values(
        text,
        &[
            ("scrap.capacity", "零件箱的初始容量", ""),
            ("elite.atk", "精英及领袖敌人攻击力", "%"),
            ("floor.goldLoss", "进入下一区域时损失", "%的源石锭"),
            ("boss.resist", "领袖敌人受到的伤害降低", "%"),
            ("enemy.hp", "所有敌人最大生命", "%"),
            ("dog.exit", "进入目标点后行动力", ""),
        ],
    );
    effects.read_flags(
        text,
        &[
            ("exit.blur", "【险路尽头】节点不再提前揭示"),
            ("camp.resident", "居民”据点"),
            ("exit.noScrap", "险路尽头不再获得加工品"),
        ],
    );
    if text.contains("症结之核") && text.contains("灼燃损伤") {
        effects.add("chimera", 1);
    }
    if text.contains("源阶方") && text.contains("流失生命") {
        effects.add("orb", 1);
    }
    if text.contains("猎犬proto") && text.contains("回复生命") {
        effects.add("dogHeal", 1);
    }
}

fn shop_refresh_cost(pkg: &Package, detail: &Record<'_>, text: &str, effects: &mut Effects) {
    let Some(delta) = number_after(text, "行商刷新价格", "") else {
        return;
    };
    for row in detail.records("NodeTypeData") {
        let Some(name) = row.table("Value").and_then(|v| v.nonempty_str("Name")) else {
            continue;
        };
        if !text.contains(name) {
            continue;
        }
        if let Some(node) = row
            .i64("Key")
            .and_then(|id| pkg.enum_name("enum__Torappu_RoguelikeEventType", id))
        {
            let mut buff = RelicBuff::scalar("shop_refresh_cost_node", "delta", delta as f64);
            buff.entries.push(("node".into(), None, Some(node.into())));
            effects.rows.push("shop", buff);
        }
    }
}
