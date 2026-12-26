use dtnext_rules_core::prelude::*;
use std::collections::BTreeSet;

use super::{join, standard_removed, EntryDate, HistoricalRules, Kind, Members, Projection, Scope};
use crate::{char_rarity, string_list, PoolInfo, FIVE_STAR, SIX_STAR};

fn declared_ids(package: &Package, value: Option<&Value>, rank: i64) -> Option<Vec<String>> {
    let rows = value?.as_array()?;
    let ids = string_list(value);
    let unique: BTreeSet<_> = ids.iter().collect();
    if rows.len() != ids.len()
        || unique.len() != ids.len()
        || ids.iter().any(|id| char_rarity(package, id) != Some(rank))
    {
        return None;
    }
    Some(ids)
}

fn contains_all(members: &Members, rank: i64, ids: &[String]) -> bool {
    members
        .get(&rank)
        .is_some_and(|tier| ids.iter().all(|id| tier.contains(id)))
}

fn pick_ids(
    package: &Package,
    meta: &Value,
    members: &Members,
    rank: i64,
    minimum: usize,
) -> Option<Vec<String>> {
    let list = meta["rarityPickCharDict"].get(format!("TIER_{}", rank + 1));
    let ids = declared_ids(package, list, rank)?;
    (ids.len() >= minimum && contains_all(members, rank, &ids)).then_some(ids)
}

impl HistoricalRules {
    pub(super) fn classic(
        &self,
        package: &Package,
        pool: &PoolInfo,
        meta: &Value,
    ) -> Option<Projection> {
        let cohort = self.cohort(pool.open_time)?;
        let mut projection = Projection::new(Scope::Classic, cohort.clone());
        if pool.rule_type == "FESCLASSIC" {
            pick_ids(package, meta, cohort, FIVE_STAR, 3)?;
            pick_ids(package, meta, cohort, SIX_STAR, 2)?;
            projection
                .notes
                .push("先选定两名六星和三名五星；选定后本期不变。");
            return Some(projection);
        }

        let five = declared_ids(package, meta.get("rare5CharList"), FIVE_STAR)?;
        let six = [
            pool.main_6_rarity_char_id.as_str(),
            pool.sub_6_rarity_char_id.as_str(),
        ];
        if five.len() != 3 || six.iter().any(|id| id.is_empty()) {
            return None;
        }
        // 中坚 UP 名单来自原生配置，两档各占本星级出率的一半，五星条目排在六星之前。
        projection.rate_up(FIVE_STAR, &five, 0.5);
        projection.rate_up(SIX_STAR, &six, 0.5);
        if pool.rule_type == "CLASSIC_DOUBLE" {
            projection.rule.kind = Kind::Double;
        }
        Some(projection)
    }

    pub(super) fn selection(
        &self,
        package: &Package,
        pool: &PoolInfo,
        ts: i64,
        meta: &Value,
    ) -> Option<Projection> {
        let dated = self.standard(pool.open_time, EntryDate::Debut);
        let six = pick_ids(package, meta, &dated, SIX_STAR, 3)?;
        let five = pick_ids(package, meta, &dated, FIVE_STAR, 3)?;
        let mut members = self.standard(ts, EntryDate::Admission);
        members.insert(SIX_STAR, six);
        for id in five {
            join(&mut members, FIVE_STAR, &id);
        }
        let scope = if pool.rule_type == "BACKFLOW" {
            Scope::Pool
        } else {
            Scope::Standard
        };
        let mut projection = Projection::new(scope, members);
        projection
            .notes
            .push("先锁定三名六星和三名五星；六星仅出锁定目标，锁定五星合计占五星出率60%。");
        Some(projection)
    }

    pub(super) fn attain(
        &self,
        package: &Package,
        pool: &PoolInfo,
        meta: &Value,
    ) -> Option<Projection> {
        let six = declared_ids(package, meta.get("attainRare6CharList"), SIX_STAR)?;
        if pool.attain_rare_6_num != 1 || six.is_empty() {
            return None;
        }
        let mut members = if pool.rule_type == "CLASSIC_ATTAIN" {
            self.cohort(pool.open_time)?.clone()
        } else {
            self.attain_members(pool.open_time, &six)?
        };
        if !contains_all(&members, SIX_STAR, &six) {
            return None;
        }
        members.insert(SIX_STAR, six);
        let mut projection = Projection::new(Scope::Pool, members);
        projection
            .notes
            .push("首次六星优先本池尚未获得的六星；全已拥有时从本池六星中随机获得。");
        Some(projection)
    }

    fn attain_members(&self, open_time: i64, six: &[String]) -> Option<Members> {
        let cutoff = self
            .introductions
            .iter()
            .filter(|(_, _, _, id)| six.contains(id))
            .map(|(debut, ..)| *debut)
            .max()?;
        let mut members = self.standard(cutoff, EntryDate::Debut);
        // 入池截止于名单的最后登场日，转入中坚则按本期实际开放日计算。
        if let Some(index) = standard_removed(open_time) {
            for rank in [FIVE_STAR, SIX_STAR] {
                let removed = self.core[index].get(&rank);
                members
                    .get_mut(&rank)?
                    .retain(|id| !removed.is_some_and(|ids| ids.contains(id)));
            }
        }
        Some(members)
    }

    pub(super) fn specified_six(
        &self,
        package: &Package,
        pool: &PoolInfo,
        ts: i64,
        meta: &Value,
    ) -> Option<Projection> {
        let six = declared_ids(package, meta.get("charIdList"), SIX_STAR)?;
        let dated = self.standard(pool.open_time, EntryDate::Debut);
        if six.len() != 10 || !contains_all(&dated, SIX_STAR, &six) {
            return None;
        }
        let mut members = self.standard(ts, EntryDate::Admission);
        members.insert(SIX_STAR, six);
        Some(Projection::new(Scope::Standard, members))
    }
}
