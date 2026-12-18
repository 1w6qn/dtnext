//! 账号写入在同一候选态上触发的进度结算。

use dtnext_data::Package;

use crate::RuleError;

pub(crate) enum CharGrowth {
    Training { exp: i64, gold: i64, previous_level: Option<i64> },
    Evolve { previous: i64, phase: i64, gold: Option<i64> },
    MaxLevelVoucher { previous: i64 },
}

pub(crate) trait AccountProgress {
    fn char_created(&mut self, pkg: &Package, now: i64, char_id: &str) -> Result<(), RuleError>;
    fn char_collected(&mut self, pkg: &Package, char_id: &str) -> Result<(), RuleError>;
    fn record_char_growth(
        &mut self,
        pkg: &Package,
        now: i64,
        inst: i64,
        growth: CharGrowth,
    ) -> Result<(), RuleError>;
    fn assist_list_changed(&mut self, pkg: &Package) -> Result<(), RuleError>;
    fn checkin_claimed(&mut self, pkg: &Package, now: i64) -> Result<(), RuleError>;
}
