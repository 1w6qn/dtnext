use dtnext_rules_core::prelude::*;

use super::{
    join, returning_limited, EntryDate, HistoricalRules, Kind, Members, Projection, Scope,
    FEATURED, FIRST_LIMITED_POOL,
};
use crate::{PoolInfo, SIX_STAR};

const DEBUT_WINDOW: i64 = 43200;

enum RateUp {
    Exclusive,
    Shared(f64),
}

impl HistoricalRules {
    pub(super) fn featured(&self, pool: &PoolInfo, ts: i64) -> Option<Projection> {
        use RateUp::{Exclusive, Shared};

        let &(_, featured, limited) = FEATURED.iter().find(|((id, ..), ..)| *id == pool.pool_id)?;
        let [six, five, four] = featured;
        let mut projection =
            Projection::new(Scope::Standard, self.standard(ts, EntryDate::Admission));
        let mut rates = match (pool.rule_type.as_str(), six.len(), five.len(), four.len()) {
            ("NORMAL", 4, 6, _) => {
                projection.rule.kind = Kind::Joint;
                [Exclusive, Exclusive, Shared(0.2)]
            }
            ("NORMAL", 3, 3, 3) => {
                projection.rule.kind = Kind::Front;
                [Exclusive, Shared(0.6), Shared(0.45)]
            }
            _ => [Shared(0.5), Shared(0.5), Shared(0.2)],
        };

        match pool.rule_type.as_str() {
            "SINGLE" if six.len() == 1 => projection.rule.kind = Kind::Single,
            "DOUBLE" if six.len() == 2 => projection.rule.kind = Kind::Double,
            "LINKAGE" => projection.linkage(pool, six, five)?,
            "NORMAL" | "LIMITED" => {}
            _ => return None,
        }
        if pool.rule_type == "LIMITED" || pool.pool_id == FIRST_LIMITED_POOL {
            if six.len() != 2 || five.is_empty() {
                return None;
            }
            rates[0] = Shared(0.7);
            projection.rule.scope = Scope::Pool;
            // 首期限定沿用 NORMAL 类型，没有后续限定池的契约及往期名单。
            if pool.pool_id == FIRST_LIMITED_POOL {
                projection.limited.push("char_2014_nian".to_owned());
            } else {
                self.add_limited(&mut projection, pool, six, limited)?;
            }
        }

        self.add_debuts(&mut projection.members, pool.open_time, ts, &featured);
        for (i, (ids, rate)) in featured.into_iter().zip(rates).enumerate() {
            let rank = SIX_STAR - i as i64;
            match rate {
                Exclusive => {
                    projection
                        .members
                        .insert(rank, ids.iter().map(|id| (*id).to_owned()).collect());
                }
                Shared(share) => {
                    for id in ids {
                        join(&mut projection.members, rank, id);
                    }
                    projection.rate_up(rank, ids, share);
                }
            }
        }
        Some(projection)
    }

    fn add_debuts(&self, members: &mut Members, open_time: i64, ts: i64, featured: &[&[&str]; 3]) {
        // 空爆随「银灰色的荣耀」单独首发，同批没有 UP 新人。非整点对齐的首发仍以 UP 核实。
        let debut_issue = self.introductions.iter().any(|(debut, _, _, id)| {
            *debut == open_time
                || ((*debut - open_time).abs() <= DEBUT_WINDOW
                    && featured.iter().any(|tier| tier.contains(&id.as_str())))
        });
        if debut_issue {
            for (debut, _, rank, id) in &self.introductions {
                if (*debut - open_time).abs() <= DEBUT_WINDOW && *debut <= ts + DEBUT_WINDOW {
                    join(members, *rank, id);
                }
            }
        }
    }

    fn add_limited(
        &self,
        projection: &mut Projection,
        pool: &PoolInfo,
        six: &[&str],
        limited: &str,
    ) -> Option<()> {
        let free = if pool.open_time >= 1714492800 {
            (true, 300)
        } else {
            (false, 0)
        };
        if limited != pool.limited_char_id
            || !six.contains(&pool.limited_char_id.as_str())
            || (pool.has_free_char, pool.free_count) != free
            || pool.lmtgsid.is_empty()
        {
            return None;
        }
        projection.limited.push(pool.limited_char_id.clone());
        let mut returning: Vec<_> = self
            .limited
            .iter()
            .filter(|(start, id)| returning_limited(pool.open_time, six, *start, id))
            .collect();
        returning.sort_by(|a, b| b.0.cmp(&a.0));
        for (index, (_, id)) in returning.into_iter().enumerate() {
            join(&mut projection.members, SIX_STAR, id);
            if index < 3 {
                projection.weights.push(json!({
                    "rarityRank": SIX_STAR,
                    "charId": id,
                    "weight": 500,
                }));
            }
        }
        projection.notes.push("当期双六星合占70%；已解限的同系列旧限定可出，最近三名非UP旧限定权重为普通候选五倍。每抽一份数据契约。");
        if pool.has_free_char {
            projection
                .notes
                .push("累计300次可额外领取当期限定一次，不增加契约，不改变六星保底。");
        }
        Some(())
    }
}

impl Projection {
    fn linkage(&mut self, pool: &PoolInfo, six: &[&str], five: &[&str]) -> Option<()> {
        let [target] = six else {
            return None;
        };
        let looping = pool.open_time >= 1777564800;
        let counts = if looping { (120, 0) } else { (0, 120) };
        if !(1..=2).contains(&five.len())
            || pool.linkage_rule_id.is_empty()
            || (pool.loop_target_6_count, pool.guarantee_target_6_count) != counts
            || (looping && pool.guarantee_target_6_char.is_empty())
            || (!pool.guarantee_target_6_char.is_empty() && *target != pool.guarantee_target_6_char)
        {
            return None;
        }
        self.rule.scope = Scope::Pool;
        if five.len() == 2 {
            self.notes.push("首次获得任意一名当期概率上升的5星干员后，下一次获得5星干员时必定是另一名，仅一次。");
        }
        if looping {
            self.notes.push("每120次内获得联动六星，获得后重新累计。前50次寻访没有获得本期出率上升的5星干员，则下一次五星为本期UP，仅一次。");
        } else {
            self.notes.push("前120次内必得本期联动六星，仅一次。");
        }
        Some(())
    }
}
