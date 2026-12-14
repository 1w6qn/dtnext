use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

type UnitIds = BTreeMap<String, Vec<i16>>;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Draft {
    core: [Vec<String>; 2],
    addon: Vec<String>,
    pub(super) selected: usize,
    // 策略选定后会从棋池移除被禁棋子。先保存两组选项的标识，供自选、进战和重连使用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    locked_ids: Option<[UnitIds; 2]>,
}

fn strings(v: &Value) -> impl Iterator<Item = &str> + Clone {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}

impl Draft {
    pub(super) fn draw(shared: &Value, season: &Value, mode: &Value, seed: u64) -> Option<Self> {
        let mut core = Vec::new();
        let mut addon = Vec::new();
        let fixed: BTreeSet<_> = strings(&mode["inactiveBondIdList"]).collect();
        let mut seen = BTreeSet::new();
        for id in strings(&mode["activeBondIdList"]) {
            if fixed.contains(id) || !seen.insert(id) { continue; }
            match shared["bondInfoDict"][id]["isPower"].as_bool() {
                Some(true) => core.push(id.to_owned()),
                Some(false) if !season["bondInfoDict"][id].is_null()
                    && season["constData"]["fallbackBondId"] != id
                    && season["bondInfoDict"][id]["noSelect"] != true
                    && season["bondInfoDict"][id]["noStack"] != true => addon.push(id.to_owned()),
                _ => {}
            }
        }
        if core.len() < 2 || core.len() % 2 != 0 { return None; }
        let mut rng = StdRng::seed_from_u64(seed ^ 0x424f4e445f445241);
        core.shuffle(&mut rng);
        addon.shuffle(&mut rng);
        let other = core.split_off(core.len() / 2);
        // Stronghold-Protocol V3_1 records two greyed add-ons for FAST (BV1MyWn6TEBq).
        addon.truncate(2);
        Some(Self { core: [core, other], addon, selected: 0, locked_ids: None })
    }

    pub(super) fn global_bans(&self, mode: &Value) -> BTreeSet<String> {
        strings(&mode["inactiveBondIdList"]).map(str::to_owned)
            .chain(self.addon.iter().cloned()).collect()
    }

    fn bans_for(&self, mode: &Value, selected: usize) -> BTreeSet<String> {
        self.global_bans(mode).into_iter()
            .chain(self.core[1 - selected].iter().cloned()).collect()
    }

    pub(super) fn selected_bans(&self, mode: &Value) -> BTreeSet<String> {
        self.bans_for(mode, self.selected)
    }

    fn collect_ids(
        &self,
        package: &Package,
        shared: &Value,
        season: &Value,
        mode: &Value,
        squad: &Value,
    ) -> [UnitIds; 2] {
        let slots: Vec<_> = squad.as_object().into_iter().flatten().filter_map(|(id, slot)| {
            if season["charShopChessDatas"][id]["isHidden"] == true
                || slot["charId"].as_str().is_none_or(str::is_empty)
            {
                return None;
            }
            let identifier = season["charChessDataDict"][id]["identifier"].as_i64()?;
            let members = slot_members(package, shared, season, id, slot);
            Some((i16::try_from(identifier).ok()?, members))
        }).collect();
        std::array::from_fn(|option| {
            let bans = self.bans_for(mode, option);
            let mut rows = self.unit_rows(option);
            for (identifier, members) in &slots {
                if !unit_excluded(shared, members.iter().copied(), &bans) { continue; }
                for &bond in members {
                    if let Some(ids) = rows.get_mut(bond) { ids.push(*identifier); }
                }
            }
            for ids in rows.values_mut() {
                ids.sort_unstable();
                ids.dedup();
            }
            rows
        })
    }

    fn unit_rows(&self, option: usize) -> UnitIds {
        self.core[1 - option].iter().chain(&self.addon)
            .map(|id| (id.clone(), Vec::new())).collect()
    }

    fn units(rows: &UnitIds) -> Vec<Value> {
        rows.iter().map(|(bond, ids)| json!({"bondId":bond,"chessIdentifiers":ids})).collect()
    }

    pub(super) fn lock_options(
        &mut self, package: &Package, shared: &Value, season: &Value, mode: &Value, squad: &Value,
    ) {
        self.locked_ids = Some(self.collect_ids(package, shared, season, mode, squad));
    }

    pub(super) fn options(
        &self, package: &Package, shared: &Value, season: &Value, mode: &Value, squad: &Value,
    ) -> Value {
        let current;
        let ids = match &self.locked_ids {
            Some(ids) => ids,
            None => {
                current = self.collect_ids(package, shared, season, mode, squad);
                &current
            }
        };
        Value::Array(ids.iter().enumerate().map(|(option, rows)| {
            json!({"optionId":option,"bannedUnits":Self::units(rows)})
        }).collect())
    }

    pub(super) fn selected_units(&self) -> Value {
        // 在途旧局已丢失过滤前的棋池；只还原当局确知的盟约，不猜棋子编号。
        Value::Array(match &self.locked_ids {
            Some(ids) => Self::units(&ids[self.selected]),
            None => Self::units(&self.unit_rows(self.selected)),
        })
    }
}

fn unit_excluded<'a>(
    shared: &Value,
    members: impl Iterator<Item = &'a str> + Clone,
    banned: &BTreeSet<String>,
) -> bool {
    let mut core = members.clone().filter(|id| shared["bondInfoDict"][id]["isPower"] == true).peekable();
    if core.peek().is_some() { return core.all(|id| banned.contains(id)); }
    let mut add = members.peekable();
    add.peek().is_some() && add.all(|id| banned.contains(id))
}

/// Resolve an owned DIY slot only where the pinned season has no native override table.
/// Do not infer how multiple native faction matches or reserve origins are combined.
pub(super) fn owned_diy_bond<'a>(
    package: &Package,
    shared: &Value,
    season: &'a Value,
    chess_id: &str,
    slot: &Value,
) -> Option<&'a str> {
    if !season["diyChessInfoDict"].as_object().is_some_and(|rows| rows.is_empty())
        || season["diyChessDict"].get(chess_id).is_none()
        || strings(&season["charChessDataDict"][chess_id]["bondIds"]).next().is_some()
        || slot["diyBackupChessId"].as_str().is_some_and(|id| !id.is_empty())
    {
        return None;
    }
    let char_id = slot["charId"].as_str().filter(|id| !id.is_empty())?;
    let template = slot["tmplId"].as_str().unwrap_or("");
    let character = crate::autochess::chess_pool::definition(package, char_id, template)?;
    let factions = ["NationId", "GroupId", "TeamId"].map(|field| character.str(field));
    let active = season["bondInfoDict"].as_object()?;
    let mut powers = shared["bondInfoDict"].as_object()?.iter().filter_map(|(id, row)| {
        if row["isPower"] != true
            || !strings(&row["powerIdList"]).any(|group| factions.contains(&Some(group)))
        {
            return None;
        }
        active.get_key_value(id).map(|(season_id, _)| season_id.as_str())
    });
    match (powers.next(), powers.next()) {
        (Some(id), None) => Some(id),
        (None, None) => season["constData"]["fallbackBondId"]
            .as_str()
            .filter(|id| active.contains_key(*id)),
        _ => None,
    }
}

pub(super) fn slot_excluded(
    package: &Package,
    shared: &Value,
    season: &Value,
    chess_id: &str,
    slot: &Value,
    banned: &BTreeSet<String>,
) -> bool {
    let members = slot_members(package, shared, season, chess_id, slot);
    unit_excluded(shared, members.into_iter(), banned)
}

fn slot_members<'a>(
    package: &Package,
    shared: &'a Value,
    season: &'a Value,
    chess_id: &str,
    slot: &Value,
) -> Vec<&'a str> {
    let direct = &season["charChessDataDict"][chess_id]["bondIds"];
    if strings(direct).next().is_some() || season["diyChessDict"][chess_id].is_null() {
        return strings(direct).collect();
    }
    if let Some(origin) = slot["diyBackupChessId"].as_str().filter(|id| !id.is_empty()) {
        return strings(&season["charChessDataDict"][origin]["bondIds"]).collect();
    }
    let Some(char_id) = slot["charId"].as_str().filter(|id| !id.is_empty()) else { return Vec::new() };
    let template = slot["tmplId"].as_str().unwrap_or("");
    let Some(char_row) = crate::autochess::chess_pool::definition(package, char_id, template) else { return Vec::new() };
    let groups = ["NationId", "GroupId", "TeamId"].map(|field| char_row.str(field));
    shared["bondInfoDict"].as_object().into_iter().flatten()
        .filter(|(_, row)| row["isPower"] == true && strings(&row["powerIdList"]).any(|id| groups.contains(&Some(id))))
        .map(|(id, _)| id.as_str()).collect()
}
