use dtnext_data::Package;
use dtnext_rules_core::stage::StandardBattleStage;

/// 检查当前期次的通用前置条件。赛季、限时和编队资格由各玩法判断。
pub(crate) trait MultiplayerStages {
    fn unlocked_stage(
        &mut self,
        package: &Package,
        stage_id: &str,
        now: i64,
    ) -> Option<StandardBattleStage>;
}
