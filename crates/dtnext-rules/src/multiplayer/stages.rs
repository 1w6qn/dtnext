use dtnext_data::Package;
use dtnext_rules_core::stage::StandardBattleStage;

pub(crate) trait MultiplayerStages {
    fn unlocked_stage(
        &mut self,
        package: &Package,
        stage_id: &str,
        now: i64,
    ) -> Option<StandardBattleStage>;
}
