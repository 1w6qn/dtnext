use super::outer;
use dtnext_rules_core::{ext::*, prelude::*, tables::RLV2_TABLE};

pub const JOURNEY: &[&str] = &["rlv2", "journey"];
pub fn bank_limit(p: &Package, t: &str) -> RuleResult<i64> {
    outer::detail(p, t)?
        .table("GameConst")
        .and_then(|r| r.i64("BankMaxGold"))
        .or_internal("缺少投资上限")
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Start,
    Band,
    RecruitSet,
    Leave,
    Event,
    Move,
    EnterBattle,
    Victory,
    Defeat,
    Recruit,
    Assist,
    Shop,
    Branch,
    Dice,
    Reward,
    Zone,
    Finish,
}

pub struct Observation {
    game: Value,
    cursor: Value,
    property: Value,
    pending: Value,
    stage: Option<String>,
    brief: Value,
}
impl Observation {
    pub fn capture(s: &mut PlayerState) -> Self {
        let game = s.get(&["rlv2", "current", "game"]).unwrap_or_default();
        let cursor = s
            .get(&["rlv2", "current", "player", "cursor"])
            .unwrap_or_default();
        let property = s
            .get(&["rlv2", "current", "player", "property"])
            .unwrap_or_default();
        let pending = s
            .get(&["rlv2", "current", "player", "pending"])
            .and_then(|v| {
                v.get(0)
                    .map(|e| json!({"index":e["index"],"type":e["type"]}))
            })
            .unwrap_or_default();
        let stage = ext_get_str(s, &["rlv2", "battle", "stage"]);
        let brief = s
            .get(&["rlv2", "current", "record", "brief"])
            .unwrap_or_default();
        Self {
            game,
            cursor,
            property,
            pending,
            stage,
            brief,
        }
    }
    pub fn record(
        self,
        s: &mut PlayerState,
        hash: &str,
        now: i64,
        action: Action,
        selected: Option<&str>,
    ) -> RuleResult {
        let after = Self::capture(s);
        let game = if after.game.is_object() {
            &after.game
        } else {
            &self.game
        };
        let Some(t) = game.field_str("theme") else {
            return Ok(());
        };
        let mut journey = ext_get(s, JOURNEY).unwrap_or_default();
        if matches!(action, Action::Start)
            || journey["theme"] != t
            || journey["start"] != game["start"]
        {
            journey = json!({"theme":t,"mode":game["mode"],"modeGrade":game["modeGrade"],"start":game["start"],"contentHash":hash,"events":[]});
        }
        let mut row = json!({"at":now,"action":action});
        if let Some(choice) = selected {
            row["selected"] = json!(choice);
        }
        if matches!(action, Action::Band) {
            row["selected"] = json!(ext_get_str(s, &["rlv2", "run", "band"]));
        }
        if let Some(stage) = after.stage.or(self.stage) {
            row["stage"] = json!(stage)
        }
        if self.pending != after.pending {
            row["before"] = self.pending;
            row["after"] = after.pending;
        }
        if after.cursor != self.cursor && !after.cursor.is_null() {
            row["cursor"] = after.cursor;
        }
        if after.property.is_object() {
            for (key, value) in after.property.object_entries() {
                if self.property[key] != *value {
                    row["property"][key] = value.clone();
                }
            }
        }
        if after.brief.is_object() {
            journey["brief"] = after.brief;
        } else if self.brief.is_object() {
            journey["brief"] = self.brief;
        }
        if !after.game.is_object() {
            journey["end"] = json!(now);
        }
        if journey["contentHash"] != hash {
            row["contentHash"] = json!(hash);
        }
        if !journey["events"].is_array() {
            journey["events"] = json!([]);
        }
        let events = journey["events"]
            .as_array_mut()
            .or_internal("探索日志格式无效")?;
        events.push(row);
        let excess = events.len().saturating_sub(256);
        events.drain(..excess);
        ext_set(s, JOURNEY, journey)?;
        Ok(())
    }
}

pub fn project(current: &Value) -> Value {
    project_with_journey(current, None, None)
}
pub fn project_with_journey(current: &Value, journey: Option<Value>, hash: Option<&str>) -> Value {
    let game = &current["game"];
    let player = &current["player"];
    let active = game.field_str("theme").is_some_and(|v| !v.is_empty());
    let pending: Vec<_> = player["pending"]
        .array_items()
        .map(|v| json!({"index":v["index"],"type":v["type"]}))
        .collect();
    let team:Vec<_>=current["troop"]["chars"].object_entries().map(|(id,v)|json!({"instId":id,"charId":v["charId"],"type":v["type"],"level":v["level"],"evolvePhase":v["evolvePhase"],"upgradePhase":v["upgradePhase"]})).collect();
    let relics: Vec<_> = current["inventory"]["relic"]
        .object_values()
        .filter_map(|r| r.field_str("id"))
        .collect();
    let zone = &current["map"]["zones"][player["cursor"]["zone"].to_string()];
    let valid =
        journey.filter(|j| !active || j["theme"] == game["theme"] && j["start"] == game["start"]);
    let matches = valid
        .as_ref()
        .and_then(|j| j.field_str("contentHash"))
        .zip(hash)
        .map(|(a, b)| a == b);
    json!({"active":active,"theme":game["theme"],"mode":game["mode"],"modeGrade":game["modeGrade"],"predefined":game["predefined"],
        "start":game["start"],"state":player["state"],"property":player["property"],"cursor":player["cursor"],"zone":zone["id"],
        "trace":player["trace"],"pending":pending,"troop":team,"relics":relics,"brief":current["record"]["brief"],
        "journey":valid,"contentMatches":matches})
}
pub fn newly_unlocked_challenge(t: &str, before: &Value, after: &Value) -> Option<Value> {
    let mut ids: Vec<_> = after["challenge"]["grade"]
        .object_entries()
        .filter(|(id, state)| **state == 1 && before["challenge"]["grade"][*id].i64_or_zero() == 0)
        .map(|(id, _)| id)
        .collect();
    ids.sort_unstable();
    (!ids.is_empty()).then(
        || json!({"path":"rlv2UnlockChallenge","payload":{"topicId":t,"unlockChallengesList":ids}}),
    )
}

pub struct PushSnapshot {
    theme: String,
    module: Value,
    buffs: Value,
    chars: Value,
}
impl PushSnapshot {
    pub fn capture(s: &mut PlayerState) -> Option<Self> {
        let theme = s.get_str(&["rlv2", "current", "game", "theme"])?;
        let mut module = json!({});
        for field in match theme.as_str() {
            "rogue_2" => &["san"][..],
            "rogue_3" => &["chaos"],
            "rogue_4" => &["disaster", "fragment"],
            "rogue_5" => &["wrath"],
            _ => &[],
        } {
            module[*field] = s
                .get(&["rlv2", "current", "module", field])
                .unwrap_or_default();
        }
        let buffs = s
            .get(&["rlv2", "current", "buff", "squadBuff"])
            .unwrap_or_default();
        let mut chars = json!({});
        for (id, u) in s
            .object_rows(&["rlv2", "current", "troop", "chars"])
            .into_iter()
            .flatten()
        {
            if let Some(v) = u.get_value("charBuff") {
                chars[id.to_string()] = v;
            }
        }
        Some(Self {
            theme,
            module,
            buffs,
            chars,
        })
    }
    pub fn after(
        self,
        s: &mut PlayerState,
        p: &Package,
        existing: impl FnOnce() -> serde_json::Result<Vec<Value>>,
    ) -> RuleResult<Vec<Value>> {
        let Some(next) = Self::capture(s).filter(|n| n.theme == self.theme) else {
            return Ok(vec![]);
        };
        let mut add = Vec::new();
        let mut push =
            |path: &str, payload: Value| add.push(json!({"path":path,"payload":payload}));
        let gained: Vec<_> = next
            .buffs
            .array_items()
            .filter(|v| !self.buffs.array_items().any(|b| b == *v))
            .collect();
        if !gained.is_empty() {
            push("rlv2GotSquadBuff", json!({"idList":gained}));
        }
        let mut lost = vec![];
        for (id, v) in next.chars.object_entries() {
            for b in v
                .array_items()
                .filter(|b| !self.chars[id].array_items().any(|a| a == *b))
            {
                push("rlv2GotCharBuff", json!({"charList":[id],"buffId":b}));
            }
            if self.chars[id]
                .array_items()
                .any(|b| !v.array_items().any(|a| a == b))
            {
                lost.push(id);
            }
        }
        if !lost.is_empty() {
            push("rlv2LoseCharBuff", json!({"charList":lost}));
        }
        let old = &self.module;
        let new = &next.module;
        match self.theme.as_str() {
            "rogue_2" => {
                let before = old["san"]["sanity"].i64_or_zero();
                let after = new["san"]["sanity"].i64_or_zero();
                if before > after
                    && p.record(RLV2_TABLE, "Modules", &self.theme)
                        .and_then(|m| m.table("SanCheck"))
                        .is_some_and(|r| {
                            r.records("SanRanges")
                                .any(|v| (after..before).contains(&v.i64_or_zero("SanMax")))
                        })
                {
                    push(
                        "rlv2SanRangeChg",
                        json!({"sanBefore":before,"sanAfter":after}),
                    );
                }
            }
            "rogue_3" => {
                let old = &old["chaos"];
                let new = &new["chaos"];
                if old["chaosList"] != new["chaosList"] {
                    let upgrade = old["level"].i64_or_zero() < new["level"].i64_or_zero();
                    let (from, to) = if upgrade { (old, new) } else { (new, old) };
                    let changes: Vec<_> = to["chaosList"]
                        .array_items()
                        .filter(|v| !from["chaosList"].array_items().any(|a| a == *v))
                        .collect();
                    if !changes.is_empty() {
                        push(
                            "rlv2ChaosChange",
                            json!({"upgrade":upgrade,"changeList":changes}),
                        );
                    }
                }
            }
            "rogue_4" => {
                let id = &new["disaster"]["curDisasterId"];
                let prior = &old["disaster"]["curDisasterId"];
                if prior != id {
                    if prior.is_string() {
                        push(
                            "rlv2DisasterChange",
                            json!({"gain":false,"disasterId":prior}),
                        );
                    }
                    if id.is_string() {
                        push("rlv2DisasterChange", json!({"gain":true,"disasterId":id}));
                    }
                }
                let weight = |m: &Value| m["fragment"]["limitWeight"].i64_or_zero();
                if weight(new) > weight(old) {
                    push(
                        "rlv2LevelUpMaxWeight",
                        json!({"count":weight(new)-weight(old)}),
                    );
                }
                let status = |m: &Value| {
                    let n = m["fragment"]["totalWeight"].i64_or_zero();
                    i64::from(n > weight(m))
                        + i64::from(n > m["fragment"]["overWeight"].i64_or_zero())
                };
                if status(new) > status(old) {
                    push("rlv2WeightWorse", json!({}));
                }
            }
            "rogue_5" => {
                let (was, now) = (&old["wrath"]["wrathId"], &new["wrath"]["wrathId"]);
                if was != now {
                    if now.is_string() {
                        push("rlv2GotWrath", json!({"id":now}));
                    } else if was.is_string() {
                        push("rlv2PacifyWrath", json!({}));
                    }
                }
            }
            _ => {}
        }
        if !add.is_empty() {
            let existing = existing()?;
            add.retain(|msg| {
                !existing.iter().any(|e| {
                    e == msg
                        || e["path"] == msg["path"]
                            && matches!(
                                msg["path"].as_str(),
                                Some("rlv2GotCharBuff" | "rlv2GotSquadBuff" | "rlv2LoseCharBuff")
                            )
                })
            });
        }
        Ok(add)
    }
}
