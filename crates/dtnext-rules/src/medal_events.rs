//! 战报、活动散章和勋章组共用同步结算接口。玩法在写入当次回执前取得新达成的勋章。

use dtnext_data::Package;
use serde_json::Value;

use crate::RuleError;

/// 一场战斗的统计载荷（解密战报 battleData.stats 的两路计数）。
pub struct BattleMedalStats<'a> {
    /// 本场关卡 id（战报结算的关卡）。
    pub stage_id: &'a str,
    /// 战报 completeState（3 = 三星通关）。
    pub complete_state: i64,
    /// stats.enemyStats：行形如 {"Key":{"enemyId":..,"counterType":..},"Value":N}。
    pub enemy_stats: &'a Value,
    /// stats.charStats：尚未激活的动力装甲由单位死亡计数记录。
    pub char_stats: &'a Value,
    /// stats.extraBattleInfo：统计名到计数的对象 map。
    pub extra_info: &'a Value,
    /// stats.totalHeal：本场总治疗量（ActivityBattleHeal 累计用）。
    pub total_heal: i64,
    pub deepsea_tech: Option<&'a [String]>,
}

pub(crate) trait MedalEvents {
    fn record_activity_battle_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        started_at: i64,
        stats: &BattleMedalStats<'_>,
    ) -> Result<Vec<String>, RuleError>;

    fn settle_ungrouped_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> Result<Vec<String>, RuleError>;

    fn settle_medal_group(
        &mut self,
        pkg: &Package,
        now: i64,
        group: Option<&str>,
    ) -> Result<Vec<String>, RuleError>;
}
