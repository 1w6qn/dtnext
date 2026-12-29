use crate::character::{GAME_DATA_TABLE, PLAYER_AP_MAP, PLAYER_EXP_MAP};
use dtnext_data::{Package, Record};
use std::sync::Arc;

pub fn root(package: &Package) -> Option<Record<'_>> {
    package.root(GAME_DATA_TABLE)
}

pub fn feature_flag(package: &Package, field: &str) -> Option<bool> {
    root(package)?.bool(field)
}

// 揭幕者们和相变临界只提高自然恢复上限，PlayerApMap 仍是逐级发放量。
const THANKSGIVING_AP_BONUS: i64 = 45;
const AP_CAP_BONUS: i64 = THANKSGIVING_AP_BONUS + 30;

pub struct PlayerLevels {
    max: i64,
    level_up_ap: Vec<i64>,
    next_exp: Option<Vec<i64>>,
    terminal_exp: Option<i64>,
}

impl PlayerLevels {
    pub fn max(&self) -> i64 {
        self.max
    }

    pub fn level_up_ap(&self, level: i64) -> Option<i64> {
        if !(1..=self.max).contains(&level) {
            return None;
        }
        self.level_up_ap.get(usize::try_from(level - 1).ok()?).copied()
    }

    pub fn max_ap(&self, level: i64) -> Option<i64> {
        self.level_up_ap(level)?.checked_add(AP_CAP_BONUS)
    }

    pub(crate) fn previous_max_ap(&self, level: i64) -> Option<i64> {
        self.level_up_ap(level)?.checked_add(THANKSGIVING_AP_BONUS)
    }

    pub fn exp_to_next(&self, level: i64) -> Option<i64> {
        if !(1..self.max).contains(&level) {
            return None;
        }
        self.next_exp
            .as_ref()?
            .get(usize::try_from(level - 1).ok()?)
            .copied()
    }

    pub fn terminal_exp(&self) -> Option<i64> {
        self.terminal_exp
    }
}

pub fn player_levels(package: &Package) -> Arc<Option<PlayerLevels>> {
    package.cached_projection(|| {
        let data = root(package)?;
        let max = data.i64("MaxPlayerLevel").filter(|&level| level > 0)?;
        let count = usize::try_from(max).ok()?;
        let ap = data.list(PLAYER_AP_MAP)?;
        if ap.len() < count {
            return None;
        }
        let ap = (0..count)
            .map(|i| ap.i64(i).filter(|&value| value > 0))
            .collect::<Option<Vec<_>>>()?;
        let exp = data.list(PLAYER_EXP_MAP);
        let next_exp = exp.as_ref().and_then(|values| {
            ((count - 1) <= values.len()).then_some(())?;
            (0..count - 1)
                .map(|i| values.i64(i).filter(|&value| value > 0))
                .collect()
        });
        let terminal_exp = exp
            .and_then(|values| values.i64(count - 1))
            .filter(|&value| value > 0);
        Some(PlayerLevels {
            max,
            level_up_ap: ap,
            next_exp,
            terminal_exp,
        })
    })
}
