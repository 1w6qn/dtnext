use dtnext_rules_core::prelude::*;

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
    pub fn read(report: &Value) -> RuleResult<Self> {
        let stats = &report["battleData"]["stats"];
        let score = stats
            .pointer("/extraBattleInfo/gamecity_score")
            .and_then(json_integer).filter(|value| *value >= 0).or_bad_request("视相博物馆战报缺少有效得分")?;
        // 演化的每关扭蛋池都有无限库存，自动触发一次技能即获得一张道具卡。
        let gacha = count(stats, "skillTrigStats", |key| {
            key["charId"].str_or_empty() == GACHA && key["skillId"].str_or_empty() == GACHA_SKILL
        });
        let enemies_defeated = count(stats, "enemyStats", |key| {
            matches!(key["enemyId"].str_or_empty(), BANK | THIEF)
                && matches!(key["counterType"].str_or_empty(), "HP_ZERO" | "FALLDOWN")
                && key["isInvalidKilled"].as_bool() != Some(true)
                && json_integer(&key["isInvalidKilled"]).unwrap_or_default() == 0
        });
        let phones_deployed = count(stats, "charStats", |key| {
            matches!(key["charId"].str_or_empty(), PHONE_BOOTH | MENU_PHONE)
                && key["counterType"].str_or_empty() == "SPAWN"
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

fn count(stats: &Value, name: &str, matches: impl Fn(&Value) -> bool) -> i64 {
    stats[name].array_items()
        .filter(|row| matches(&row["Key"]))
        .filter_map(|row| json_integer(&row["Value"]))
        .filter(|value| *value > 0)
        .fold(0, i64::saturating_add)
}
