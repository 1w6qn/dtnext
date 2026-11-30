use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Draft {
    core: [Vec<String>; 2],
    addon: Vec<String>,
    pub(super) selected: usize,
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
        Some(Self { core: [core, other], addon, selected: 0 })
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

    pub(super) fn options(&self, shared: &Value, season: &Value, mode: &Value, squad: &Value) -> Value {
        let options: Vec<_> = (0..2).map(|option| {
            let bans = self.bans_for(mode, option);
            let mut rows: BTreeMap<&str, Vec<i16>> = self.core[1-option].iter().chain(&self.addon)
                .map(|id| (id.as_str(), Vec::new())).collect();
            for (id, slot) in squad.as_object().into_iter().flatten() {
                if season["charShopChessDatas"][id]["isHidden"] == true { continue; }
                let row = &season["charChessDataDict"][id];
                let members: Vec<_> = strings(&row["bondIds"]).collect();
                if !unit_excluded(shared, members.iter().copied(), &bans) { continue; }
                let Some(identifier) = row["identifier"].as_i64().and_then(|v| i16::try_from(v).ok()) else { continue };
                if slot["charId"].as_str().is_none_or(str::is_empty) { continue; }
                for bond in members {
                    if let Some(ids) = rows.get_mut(bond) { ids.push(identifier); }
                }
            }
            let units: Vec<_> = rows.into_iter().map(|(bond, mut ids)| {
                ids.sort_unstable();
                ids.dedup();
                json!({"bondId":bond,"chessIdentifiers":ids})
            }).collect();
            json!({"optionId":option,"bannedUnits":units})
        }).collect();
        json!(options)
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

pub(super) fn slot_excluded(
    package: &Package,
    shared: &Value,
    season: &Value,
    chess_id: &str,
    slot: &Value,
    banned: &BTreeSet<String>,
) -> bool {
    let direct = &season["charChessDataDict"][chess_id]["bondIds"];
    if strings(direct).next().is_some() {
        return unit_excluded(shared, strings(direct), banned);
    }
    if season["diyChessDict"][chess_id].is_null() { return false; }
    if let Some(origin) = slot["diyBackupChessId"].as_str().filter(|id| !id.is_empty()) {
        return unit_excluded(shared, strings(&season["charChessDataDict"][origin]["bondIds"]), banned);
    }
    let Some(char_id) = slot["charId"].as_str().filter(|id| !id.is_empty()) else { return false };
    let template = slot["tmplId"].as_str().unwrap_or("");
    let Some(char_row) = crate::autochess::chess_pool::definition(package, char_id, template) else { return false };
    let groups = ["NationId", "GroupId", "TeamId"].map(|field| char_row.str(field));
    let members: Vec<_> = shared["bondInfoDict"].as_object().into_iter().flatten()
        .filter(|(_, row)| row["isPower"] == true && strings(&row["powerIdList"]).any(|id| groups.contains(&Some(id))))
        .map(|(id, _)| id.as_str()).collect();
    unit_excluded(shared, members.into_iter(), banned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_splits_core_once_and_bans_two_shared_addons() {
        let shared = json!({"bondInfoDict":{"a":{"isPower":true},"b":{"isPower":true},"c":{"isPower":true},"d":{"isPower":true},"x":{"isPower":false},"y":{"isPower":false},"z":{"isPower":false},"w":{"isPower":false}}});
        let season = json!({"bondInfoDict":{"x":{},"y":{},"z":{},"w":{}}});
        let mode = json!({"activeBondIdList":["a","b","c","d","x","y","w"],"inactiveBondIdList":["z"]});
        let mut draft = Draft::draw(&shared, &season, &mode, 12).unwrap();
        assert_eq!(draft.core.each_ref().map(Vec::len), [2,2]);
        assert!(draft.core[0].iter().all(|id| !draft.core[1].contains(id)));
        assert_eq!(draft.addon.len(), 2);
        assert_ne!(draft.addon[0], draft.addon[1]);
        let options = draft.options(&shared, &season, &mode, &json!({}));
        for option in options.as_array().unwrap() {
            let rows = option["bannedUnits"].as_array().unwrap();
            assert_eq!(rows.len(), 4);
            assert!(draft.addon.iter().all(|id| rows.iter().any(|row| row["bondId"].as_str() == Some(id.as_str()))));
        }
        let left = draft.selected_bans(&mode);
        let saved = serde_json::to_value(&draft).unwrap();
        draft = serde_json::from_value(saved).unwrap();
        draft.selected = 1;
        let right = draft.selected_bans(&mode);
        assert_eq!(left.intersection(&right).count(), 3);
        assert!(unit_excluded(&shared, ["z"].into_iter(), &right));
        assert!(!unit_excluded(&shared, ["z","live"].into_iter(), &right));
        let banned_core = draft.core[0][0].as_str();
        assert!(unit_excluded(&shared, [banned_core,"live"].into_iter(), &right));
    }
}
