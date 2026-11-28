use serde_json::Value;

use crate::RuleError;

const GACHA: &str = "trap_187_arcgacha";
const GACHA_SKILL: &str = "sktok_arcgacha";
const BANK: &str = "enemy_5501_arcbank";
const THIEF: &str = "enemy_5502_arcthf";
const PHONE_BOOTH: &str = "trap_190_arcsum3";
const MENU_PHONE: &str = "trap_191_arcexpd";

pub(super) struct BattleStats {
    pub score: i64,
    gacha: i64,
    enemies_defeated: i64,
    phones_deployed: i64,
}

impl BattleStats {
    pub fn read(report: &Value) -> Result<Self, RuleError> {
        let stats = &report["battleData"]["stats"];
        let score = stats
            .pointer("/extraBattleInfo/gamecity_score")
            .and_then(number)
            .filter(|value| *value >= 0)
            .ok_or_else(|| RuleError::bad_request("视相博物馆战报缺少有效得分"))?;
        // 演化的每关扭蛋池都有无限库存，自动触发一次技能即获得一张道具卡。
        let gacha = count(stats, "skillTrigStats", |key| {
            field(key, "charId") == GACHA && field(key, "skillId") == GACHA_SKILL
        });
        let enemies_defeated = count(stats, "enemyStats", |key| {
            matches!(field(key, "enemyId"), BANK | THIEF)
                && matches!(field(key, "counterType"), "HP_ZERO" | "FALLDOWN")
                && key["isInvalidKilled"].as_bool() != Some(true)
                && number(&key["isInvalidKilled"]).unwrap_or_default() == 0
        });
        let phones_deployed = count(stats, "charStats", |key| {
            matches!(field(key, "charId"), PHONE_BOOTH | MENU_PHONE)
                && field(key, "counterType") == "SPAWN"
        });
        Ok(Self {
            score,
            gacha,
            enemies_defeated,
            phones_deployed,
        })
    }

    pub fn badge_events(&self, badge_id: &str) -> i64 {
        match badge_id {
            "badge_comn_1" => self.gacha,
            "badge_comn_2" => self.enemies_defeated,
            "badge_comn_3" => self.phones_deployed,
            _ => 0,
        }
    }
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn count(stats: &Value, name: &str, matches: impl Fn(&Value) -> bool) -> i64 {
    stats[name]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| matches(&row["Key"]))
        .filter_map(|row| number(&row["Value"]))
        .filter(|value| *value > 0)
        .fold(0, i64::saturating_add)
}
