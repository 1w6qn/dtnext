use super::events::{choice_open, choice_status};
use super::*;

fn mission_ready(state: &mut PlayerState, package: &Package, group: &Group<'_>, id: &str) -> bool {
    group.mission(id).is_some()
        && crate::activities::missions::deepsea_mission_ready(state, package, group.id, id)
}

pub(super) fn missions_ready(
    state: &mut PlayerState,
    package: &Package,
    group: &Group<'_>,
    row: Record<'_>,
) -> bool {
    list_strings(row.list("MissionIdList")).all(|id| mission_ready(state, package, group, id))
}

pub(super) fn complete_node(state: &mut PlayerState, node: &str) -> RuleResult {
    advance(state, "nodes", node, DONE)
}

fn refresh_logs(state: &mut PlayerState, group: &Group<'_>) -> RuleResult {
    let mut chapters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (&id, row) in &group.archives {
        let chapter = some_or!(row.nonempty_str("ChapterId"), continue);
        let unlocked = match row.require_enum("UnlockCondition", "enum__Torappu_Act17sideData_ArchiveItemUnlockCondition")? {
            "NONE" => true,
            "STAGE" => stage_state(state, row.require_str("NodeId")?) >= row.require_enum_value("StageParam")?,
            "NODE" => cleared_node(state, group, row.require_str("NodeId")?),
            _ => false,
        };
        if unlocked {
            chapters.entry(chapter).or_default().push(id);
        }
    }
    for (chapter, mut items) in chapters {
        items.sort_by_key(|id| {
            id.rsplit_once('_')
                .and_then(|(_, index)| index.parse::<u32>().ok())
        });
        let mut saved = state
            .get(&[SAVE, "logs", chapter])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        for id in items {
            if !saved.iter().any(|entry| entry.as_str() == Some(id)) {
                saved.push(json!(id));
            }
        }
        state.set_value(&[SAVE, "logs", chapter], Value::Array(saved))?;
    }
    Ok(())
}

pub(super) fn refresh_group(
    state: &mut PlayerState,
    package: &Package,
    group: &Group<'_>,
    now: i64,
) -> RuleResult {
    if matches!(group.source, Source::Activity { .. }) {
        let path = ["activity", TYPE, group.id];
        if !flag(state, &["activity", TYPE, group.id, "isOpen"]) {
            let mut saved = state
                .get(&path)
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            saved.insert("isOpen".to_owned(), Value::Bool(true));
            saved.entry("coin").or_insert_with(|| {
                json!(state
                    .get_i64(&["tshop", shop_id(group.id), "coin"])
                    .unwrap_or_default())
            });
            saved.entry("favorList").or_insert(json!(FAVOR_BONUS_CHARS));
            state.set_value(&path, Value::Object(saved))?;
        }
    }
    for part in [
        "places",
        "nodes",
        "choices",
        "events",
        "treasures",
        "stories",
        "techTrees",
        "logs",
    ] {
        state.set_if_missing(&[SAVE, part], || json!({}))?;
    }
    if let Source::Activity { start, .. } = group.source {
        let marker = &["act17side", "treasureRound"];
        if group.id == REISSUE && crate::ext::ext_get_i64(state, marker) != Some(start) {
            for &row in group.treasures.values() {
                if let Some(treasure) = Treasure::from_row(group.id, row) {
                    if step(state, "nodes", treasure.node) == DONE && !treasure.opened(state) {
                        state.set_i64(&[SAVE, "nodes", treasure.node], AVAILABLE)?;
                    }
                }
            }
            crate::ext::ext_set_i64(state, marker, start)?;
        }
    }
    let zones: BTreeSet<_> = group
        .zones
        .keys()
        .copied()
        .filter(|zone| zone_ready(state, group, package, now, zone))
        .collect();
    let mut visible = BTreeSet::new();
    for (&node, &row) in &group.nodes {
        let place = some_or!(row.str("PlaceId"), continue);
        if cleared_node(state, group, node) {
            complete_node(state, node)?;
            visible.insert(place);
        } else if group.places[place]
            .str("ZoneId")
            .is_some_and(|zone| zones.contains(zone))
            && node_unlockable(state, group, node, row)
        {
            visible.insert(place);
            if step(state, "places", place) == DONE {
                advance(state, "nodes", node, AVAILABLE)?;
            }
        }
    }
    for (&id, row) in &group.places {
        let zone_open = row.str("ZoneId").is_some_and(|zone| zones.contains(zone));
        if zone_open
            && (visible.contains(id) || row.str("LockEventId").is_some_and(|id| !id.is_empty()))
            || matches!(id, "p1_1" | "p2_1" | "p3_1" | "p4_1" | "p5_1")
        {
            advance(state, "places", id, AVAILABLE)?;
        }
    }
    for (&node, &row) in &group.choices {
        let mut selection = choice_status(state, node);
        for (index, option) in options(row).enumerate() {
            let status = if selection.get(index).and_then(Value::as_i64) == Some(DONE) {
                DONE
            } else if choice_open(state, option) {
                AVAILABLE
            } else {
                0
            };
            if let Some(value) = selection.get_mut(index) {
                *value = json!(status);
            } else {
                selection.push(json!(status));
            }
        }
        state.set_value(&[SAVE, "choices", node], Value::Array(selection))?;
    }
    refresh_logs(state, group)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let group = some_or!(current_group(state, package, now)?, return Ok(()));
    crate::activities::missions::refresh_deepsea_missions(state, package, now, group.id)?;
    refresh_group(state, package, &group, now)
}

pub(crate) struct CheckedPermanentLayout {
    pub(super) package: std::sync::Weak<Package>,
    partitions: [dtnext_state::PartitionStamp; 3],
    checked_at: i64,
}

impl CheckedPermanentLayout {
    const PARTITIONS: [&str; 3] = ["dungeon", "retro", SAVE];

    fn matches_layout(&self, state: &PlayerState) -> bool {
        Self::PARTITIONS
            .iter()
            .zip(&self.partitions)
            .all(|(key, old)| {
                state
                    .partition_stamp(key)
                    .is_some_and(|current| old.matches(&current))
            })
    }

    fn capture(
        state: &PlayerState,
        package: &std::sync::Arc<Package>,
        checked_at: i64,
    ) -> Option<Self> {
        let [dungeon, retro, sea] = Self::PARTITIONS.map(|key| state.partition_stamp(key));
        Some(Self {
            package: std::sync::Arc::downgrade(package),
            partitions: [dungeon?, retro?, sea?],
            checked_at,
        })
    }
}

pub(crate) fn refresh_checked(
    state: &mut PlayerState,
    package: &std::sync::Arc<Package>,
    now: i64,
    checked: &mut Option<std::sync::Arc<CheckedPermanentLayout>>,
) -> RuleResult {
    // Permanent zones have no closing clock. Their entry gates, stage/node progress,
    // choices and log projection read these three public partitions only. Live editions
    // and rollback take the full path; missions (including private counters) always run.
    let same = checked.as_ref().filter(|old| {
        now >= old.checked_at
            && old.package.as_ptr() == std::sync::Arc::as_ptr(package)
            && old.matches_layout(state)
            && medal_group(package, now).is_none()
    });
    let missions_done = same.is_some();
    if let Some(old) = same {
        crate::activities::missions::refresh_deepsea_missions(state, package, now, RETRO)?;
        if old.matches_layout(state) {
            return Ok(());
        }
    }
    *checked = None;
    let Some(group) = current_group(state, package, now)? else {
        return Ok(());
    };
    if !missions_done || group.id != RETRO {
        crate::activities::missions::refresh_deepsea_missions(state, package, now, group.id)?;
    }
    let before = state.version();
    refresh_group(state, package, &group, now)?;
    if group.id == RETRO && state.version() == before {
        *checked = CheckedPermanentLayout::capture(state, package, now).map(std::sync::Arc::new);
    }
    Ok(())
}
