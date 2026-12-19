use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use super::*;

const CYCLE_RECORDS: &str = "cycleRecords";

pub(super) fn ensure_period(
    state: &mut PlayerState,
    package: Option<&Package>,
    root: &mut Value,
    now: i64,
) -> Result<(), RuleError> {
    let season = current_season(package, now);
    let mut start = period_start(now);
    let mut end = period_end(start);
    let mut cur = 0;
    if let Some(info) = &season {
        let first = period_start(info.start);
        let anchor = if first == info.start {
            first
        } else {
            period_end(first) + 1
        };
        cur = cycles_since(anchor, now).clamp(0, PERIOD_CYCLE_LEN - 1);
        start = start.max(info.start);
        end = end.min(info.end);
    }
    let period = &mut root["season"]["period"];
    if at_i64(period, "termTs") != end {
        period["termTs"] = json!(end);
        period["items"] = json!({});
    }
    if !period["items"].is_object() {
        period["items"] = json!({});
    }
    period["cur"] = json!(cur);
    period["len"] = json!(PERIOD_CYCLE_LEN);
    let run_start = at_i64(&root["current"]["status"], "start");
    if current_state(root) != STATE_NONE && run_start < start {
        clear_run(state, root)?;
    }
    if let Some(info) = &season {
        let saved_season = at_str(&root["season"], "id");
        let changing_season = !saved_season.is_empty() && saved_season != info.id;
        let initialize_cycle = ext_get(state, &["tower", CYCLE_RECORDS]).is_none();
        if changing_season || initialize_cycle {
            reset_cycle_records(state, root, info, changing_season)?;
        }
        let detail = detail_const(package);
        for id in &info.towers {
            if let Some(record) = root["outer"]["towers"].get_mut(id) {
                refresh_sweep_flags(state, package, info, id, record, now, &detail);
            }
        }
        let mut saved = root["season"].take();
        ensure_season_missions(package, info, &mut saved, &root["outer"]["towers"], now);
        root["season"] = saved;
    }
    Ok(())
}

pub fn refresh_period(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<bool, RuleError> {
    let version = state.version();
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    super::roster::repair_halftime(state, package, &mut root["current"]);
    store_tower(state, root)?;
    Ok(state.version() != version)
}

fn clear_run(state: &mut PlayerState, root: &mut Value) -> Result<(), RuleError> {
    for key in [PENDING_BATTLE, CURRENT_REWARD, ASSIST_USED, RUN_FAILURES] {
        ext_remove(state, &["tower", key])?;
    }
    root["current"] = empty_current();
    Ok(())
}

fn mode_fields(hard: bool) -> (&'static str, &'static str, &'static str) {
    if hard {
        ("hardBest", "noAssistHardBest", "canSweepHard")
    } else {
        ("best", "noAssistBest", "canSweep")
    }
}

fn sweep_open(detail: &DetailConst, hard: bool) -> i64 {
    if hard {
        detail.sweep_open_hard
    } else {
        detail.sweep_open_normal
    }
}

// 旧存档仅在官服解锁标记为真时有无助战的证据，且没有单独的最佳层数。
fn reset_cycle_records(
    state: &mut PlayerState,
    root: &mut Value,
    season: &SeasonInfo,
    changing_season: bool,
) -> Result<(), RuleError> {
    let mut records = Map::new();
    if let Some(towers) = root["outer"]["towers"].as_object_mut() {
        for (id, record) in towers {
            if !record.is_object() {
                continue;
            }
            let mut cycle = Map::new();
            for hard in [false, true] {
                let (best_field, no_assist_field, flag) = mode_fields(hard);
                let best = at_i64(record, best_field).max(0);
                let path = ["tower", NO_ASSIST_RECORDS, id.as_str(), best_field];
                let no_assist = ext_get(state, &path)
                    .and_then(|value| value.as_i64())
                    .unwrap_or_else(|| if at_bool(record, flag) { best } else { 0 });
                if no_assist > 0 {
                    ext_set(state, &path, json!(no_assist))?;
                }
                if !changing_season && season.towers.contains(id) {
                    cycle.insert(best_field.into(), json!(best));
                    cycle.insert(no_assist_field.into(), json!(no_assist));
                }
            }
            if changing_season {
                record["reward"] = json!([]);
                record["canSweep"] = json!(false);
                record["canSweepHard"] = json!(false);
            }
            if !cycle.is_empty() {
                records.insert(id.clone(), Value::Object(cycle));
            }
        }
    }
    ext_set(state, &["tower", CYCLE_RECORDS], Value::Object(records))?;
    Ok(())
}

fn uses_historical_records(
    package: Option<&Package>,
    season: &SeasonInfo,
    tower: &str,
    now: i64,
) -> bool {
    season.replicated_towers.iter().any(|id| id == tower)
        && now >= detail_const(package).record_no_reset_start
}

fn cycle_best(state: &mut PlayerState, tower: &str, field: &str) -> i64 {
    ext_get(state, &["tower", CYCLE_RECORDS, tower, field])
        .and_then(|value| value.as_i64())
        .unwrap_or(0)
}

fn sweep_best(state: &mut PlayerState, tower: &str, hard: bool, historical: bool) -> i64 {
    let (best_field, no_assist_field, _) = mode_fields(hard);
    if historical {
        ext_get(state, &["tower", NO_ASSIST_RECORDS, tower, best_field])
            .and_then(|value| value.as_i64())
            .unwrap_or(0)
    } else {
        cycle_best(state, tower, no_assist_field)
    }
}

// 领奖和结算都可能首次创建区域记录，首写即与周期刷新投影相同。
fn refresh_sweep_flags(
    state: &mut PlayerState,
    package: Option<&Package>,
    season: &SeasonInfo,
    tower: &str,
    record: &mut Value,
    now: i64,
    detail: &DetailConst,
) {
    let historical = uses_historical_records(package, season, tower, now);
    for hard in [false, true] {
        let (_, _, flag) = mode_fields(hard);
        let best = sweep_best(state, tower, hard, historical)
            .min(tower_levels(package, tower, hard).len() as i64);
        record[flag] = json!(now >= detail.sweep_start && best >= sweep_open(detail, hard));
    }
}

pub fn settle_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<TowerSettleOutcome, RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    let mut outcome = TowerSettleOutcome {
        cleared_layers: cleared_layers(&root),
        granted: Vec::new(),
    };
    let tower = at_str(&root["current"]["status"], "tower").to_string();
    let is_hard = at_bool(&root["current"]["status"], "isHard");
    let god_card = at_str(&root["current"]["godCard"], "id").to_string();
    let total = tower_levels(package, &tower, is_hard).len() as i64;
    let cleared = outcome.cleared_layers;
    let full_clear = total > 0 && cleared >= total;
    if is_training_tower(package, &tower) {
        if full_clear {
            root["outer"]["training"][&tower] = json!(1);
        }
    } else if let Some(season) =
        current_season(package, now).filter(|season| cleared > 0 && season.towers.contains(&tower))
    {
        update_records(
            state, package, &mut root, &season, &tower, is_hard, cleared, now,
        )?;
        if !is_hard {
            outcome.granted = claim_layer_rewards(package, &mut root, &tower, 1..=cleared);
            grant_rewards(state, package, now, &outcome.granted)?;
        }
        if full_clear {
            root["outer"]["hasTowerPass"] = json!(1);
            if !is_hard {
                root["outer"]["towers"][&tower]["unlockHard"] = json!(true);
            }
            complete_run_missions(package, &mut root, &tower, &god_card);
            remember_squad(package, &mut root, &tower, &god_card, now);
        }
        outcome
            .granted
            .extend(settle_tally(state, package, &mut root, now)?);
    }
    clear_run(state, &mut root)?;
    store_tower(state, root)?;
    Ok(outcome)
}

fn update_records(
    state: &mut PlayerState,
    package: Option<&Package>,
    root: &mut Value,
    season: &SeasonInfo,
    tower: &str,
    hard: bool,
    cleared: i64,
    now: i64,
) -> Result<(), RuleError> {
    let (best_field, no_assist_field, _) = mode_fields(hard);
    let record = &mut root["outer"]["towers"][tower];
    record[best_field] = json!(at_i64(record, best_field).max(cleared));
    let best = cycle_best(state, tower, best_field).max(cleared);
    ext_set(
        state,
        &["tower", CYCLE_RECORDS, tower, best_field],
        json!(best),
    )?;
    if ext_get(state, &["tower", ASSIST_USED]).and_then(|value| value.as_bool()) == Some(false) {
        let path = ["tower", NO_ASSIST_RECORDS, tower, best_field];
        let previous = ext_get(state, &path)
            .and_then(|value| value.as_i64())
            .unwrap_or(0);
        ext_set(state, &path, json!(previous.max(cleared)))?;
        let best = cycle_best(state, tower, no_assist_field).max(cleared);
        ext_set(
            state,
            &["tower", CYCLE_RECORDS, tower, no_assist_field],
            json!(best),
        )?;
    }
    refresh_sweep_flags(state, package, season, tower, record, now, &detail_const(package));
    Ok(())
}

fn remember_squad(
    package: Option<&Package>,
    root: &mut Value,
    tower: &str,
    god_card: &str,
    now: i64,
) {
    if god_card.is_empty() {
        return;
    }
    push_unique(&mut root["season"]["passWithGodCard"][god_card], tower);
    let squad = root["outer"]["squad"].clone();
    if now < detail_const(package).squad_mem_start
        || !squad.as_array().is_some_and(|slots| !slots.is_empty())
    {
        return;
    }
    let entry = &mut root["season"]["slots"][tower];
    let mut list = entry.as_array().cloned().unwrap_or_default();
    list.retain(|slot| at_str(slot, "godCardId") != god_card);
    list.push(json!({ "godCardId": god_card, "squad": squad }));
    *entry = Value::Array(list);
}

fn cleared_layers(root: &Value) -> i64 {
    root["current"]["layer"].as_array().map_or(0, |layers| {
        layers
            .iter()
            .take_while(|layer| layer_passed(layer))
            .count() as i64
    })
}

/// Personal bests and their authored first-clear rewards for a fresh template.
/// No run, battle report, squad conditions, or no-assist record is created.
pub(crate) fn seed_template_milestones(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let pkg = Some(package);
    let Some(season) = current_season(pkg, now) else { return Ok(()) };
    if !tower_unlocked(state, package, &detail_const(pkg)) {
        return Ok(());
    }
    let mut root = read_tower(state);
    if current_state(&root) != STATE_NONE {
        return Ok(());
    }
    ensure_period(state, pkg, &mut root, now)?;
    let mut claimable = Vec::new();
    for tower in &season.towers {
        let normal = tower_levels(pkg, tower, false).len() as i64;
        if normal == 0 {
            continue;
        }
        update_records(state, pkg, &mut root, &season, tower, false, normal, now)?;
        if at_bool(&root["outer"]["towers"][tower], "unlockHard") {
            let hard = tower_levels(pkg, tower, true).len() as i64;
            if hard > 0 {
                update_records(state, pkg, &mut root, &season, tower, true, hard, now)?;
            }
        }
        // A full authored normal floor count establishes only the matching
        // unconditional clear objective, not a card/team/recruit condition.
        advance_full_clear_missions(pkg, &mut root["season"], tower, "", &[]);
        claimable.push(tower);
    }
    store_tower(state, root)?;
    for tower in claimable {
        layer_reward(state, pkg, Some(tower), None, now)?;
    }
    season_mission_award(state, pkg, None, now)?;
    Ok(())
}

pub fn layer_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    tower: Option<&str>,
    layers: Option<&Value>,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    let status = &root["current"]["status"];
    let run_tower = at_str(status, "tower");
    let tower = tower
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or(run_tower)
        .to_string();
    let Some(season) = current_season(package, now).filter(|season| season.towers.contains(&tower))
    else {
        store_tower(state, root)?;
        return Ok(Vec::new());
    };
    let mut best = if uses_historical_records(package, &season, &tower, now) {
        at_i64(&root["outer"]["towers"][&tower], "best")
    } else {
        cycle_best(state, &tower, "best")
    };
    if run_tower == tower && !at_bool(status, "isHard") {
        best = best.max(cleared_layers(&root));
    }
    let levels = tower_levels(package, &tower, false);
    best = best.min(levels.len() as i64);
    let requested = layers
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty());
    let mut wanted = Vec::new();
    if let Some(requested) = requested {
        for value in requested {
            let layer = value.as_i64().or_else(|| {
                let id = value.as_str()?;
                id.parse().ok().or_else(|| {
                    levels
                        .iter()
                        .position(|level| level == id)
                        .map(|i| i as i64 + 1)
                })
            });
            if let Some(layer) = layer.filter(|layer| (1..=best).contains(layer)) {
                wanted.push(layer);
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
    } else {
        wanted.extend(1..=best);
    }
    let new_record = root["outer"]["towers"].get(&tower).is_none();
    let granted = claim_layer_rewards(package, &mut root, &tower, wanted);
    if new_record {
        if let Some(record) = root["outer"]["towers"].get_mut(&tower) {
            let detail = detail_const(package);
            refresh_sweep_flags(state, package, &season, &tower, record, now, &detail);
        }
    }
    grant_rewards(state, package, now, &granted)?;
    store_tower(state, root)?;
    Ok(granted)
}

fn claim_layer_rewards(
    package: Option<&Package>,
    root: &mut Value,
    tower: &str,
    layers: impl IntoIterator<Item = i64>,
) -> Vec<GrantedItem> {
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(rows) = tower_record(Some(package), tower).and_then(|record| record.list("TaskInfo"))
    else {
        return Vec::new();
    };
    let existing = &root["outer"]["towers"][tower]["reward"];
    let mut claimed: Vec<i64> = existing
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    let mut granted: Vec<GrantedItem> = Vec::new();
    for layer in layers {
        if claimed.contains(&layer) {
            continue;
        }
        let rewards = rows.records()
            .find(|row| row.i64("LevelNum") == Some(layer))
            .and_then(|row| row.list("Rewards"));
        let Some(rewards) = rewards else { continue };
        for bundle in rewards.records() {
            let Some(id) = bundle.str("Id") else { continue };
            let count = bundle.i64("Count").unwrap_or(0);
            if count <= 0 {
                continue;
            }
            let ty = package
                .enum_name(ITEM_TYPE_ENUM, bundle.i64("Type").unwrap_or(0))
                .unwrap_or("MATERIAL");
            if let Some(item) = granted
                .iter_mut()
                .find(|item| item.id == id && item.ty == ty)
            {
                item.count += count;
            } else {
                granted.push(GrantedItem {
                    id: id.to_string(),
                    count,
                    ty: ty.to_string(),
                });
            }
        }
        claimed.push(layer);
    }
    if !claimed.is_empty() {
        claimed.sort_unstable();
        root["outer"]["towers"][tower]["reward"] = json!(claimed);
    }
    granted
}

pub(super) fn grant_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    items: &[GrantedItem],
) -> Result<(), RuleError> {
    for item in items {
        grant(state, package, now, &item.id, &item.ty, item.count)?;
    }
    Ok(())
}

pub fn sweep_game(
    state: &mut PlayerState,
    package: Option<&Package>,
    tower: Option<&str>,
    is_hard: Option<bool>,
    item_id: Option<&str>,
    inst_ids: &[i64],
    now: i64,
) -> Result<TowerSweepOutcome, RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    let tower = tower
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| at_str(&root["current"]["status"], "tower"));
    let hard = is_hard.unwrap_or(false);
    let mut outcome = TowerSweepOutcome::default();
    if let Some(season) =
        current_season(package, now).filter(|season| season.towers.iter().any(|id| id == tower))
    {
        let tower = tower.to_string();
        let detail = detail_const(package);
        let historical = uses_historical_records(package, &season, &tower, now);
        let best = sweep_best(state, &tower, hard, historical)
            .min(tower_levels(package, &tower, hard).len() as i64);
        let enabled = now >= detail.sweep_start && best >= sweep_open(&detail, hard);
        let costs = enabled
            .then(|| sweep_costs(state, &detail, item_id, inst_ids, now))
            .flatten();
        if let Some(costs) = costs {
            let before = &root["season"]["period"]["items"];
            let low_from = at_i64(before, &detail.lower_item);
            let high_from = at_i64(before, &detail.higher_item);
            let payout = sweep_tally(package, &detail, &mut root, &tower, hard, best);
            if !payout.is_empty() {
                let name = package
                    .and_then(|pkg| pkg.record(ITEM_TABLE, ITEMS_CONTAINER, SWEEP_ITEM))
                    .and_then(|record| record.str("Name"))
                    .unwrap_or("常态事务代理卡");
                for (inst, count) in costs {
                    Resource::of("EXTERMINATION_AGENT", SWEEP_ITEM, Some(&inst.to_string()))
                        .debit(state, package.map(|pkg| (pkg, now)), name, count)?;
                }
                grant_rewards(state, package, now, &payout)?;
                if historical && !hard {
                    let cleared = at_i64(&root["outer"]["towers"][&tower], "best");
                    let granted = claim_layer_rewards(package, &mut root, &tower, 1..=cleared);
                    grant_rewards(state, package, now, &granted)?;
                }
                if now >= detail.record_no_reset_start {
                    let full = best == tower_levels(package, &tower, hard).len() as i64;
                    advance_floor_missions(package, &mut root["season"], "", hard, 0, best);
                    if full {
                        advance_full_clear_missions(package, &mut root["season"], &tower, "", &[]);
                    }
                }
                let after = &root["season"]["period"]["items"];
                outcome = TowerSweepOutcome {
                    ok: true,
                    reward: SweepReward {
                        low_from,
                        low_to: at_i64(after, &detail.lower_item),
                        high_from,
                        high_to: at_i64(after, &detail.higher_item),
                    },
                    tower,
                    is_hard: hard,
                    best,
                };
            }
        }
    }
    store_tower(state, root)?;
    Ok(outcome)
}

fn sweep_costs(
    state: &mut PlayerState,
    detail: &DetailConst,
    item_id: Option<&str>,
    inst_ids: &[i64],
    now: i64,
) -> Option<BTreeMap<i64, i64>> {
    if item_id.map(str::trim) != Some(SWEEP_ITEM) || inst_ids.len() as i64 != detail.sweep_cost {
        return None;
    }
    let mut costs = BTreeMap::new();
    for &inst in inst_ids {
        if inst <= 0 {
            return None;
        }
        *costs.entry(inst).or_insert(0) += 1;
    }
    for (&inst, &count) in &costs {
        let inst = inst.to_string();
        let held = state
            .get_i64(&["consumable", SWEEP_ITEM, &inst, "count"])
            .unwrap_or(0);
        let expires = state
            .get_i64(&["consumable", SWEEP_ITEM, &inst, "ts"])
            .unwrap_or(-1);
        if held < count || (expires > 0 && expires <= now) {
            return None;
        }
    }
    Some(costs)
}

pub fn season_mission_award(
    state: &mut PlayerState,
    package: Option<&Package>,
    mission_ids: Option<&[String]>,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    if current_season(package, now).is_none() {
        store_tower(state, root)?;
        return Ok(Vec::new());
    }
    let mut granted = Vec::new();
    if let Some(info) = current_season(package, now) {
        let group = mission_ids_of_group(package, &info.id);
        let wanted = mission_ids.filter(|ids| !ids.is_empty()).unwrap_or(&group);
        for id in wanted {
            if !group.contains(id) {
                continue;
            }
            let entry = &mut root["season"]["missions"][id];
            if !entry.is_object()
                || at_bool(entry, "hasRecv")
                || at_i64(entry, "value") < at_i64(entry, "target").max(1)
            {
                continue;
            }
            if let Some(def) = mission_def(package, id) {
                entry["hasRecv"] = json!(true);
                granted.extend(def.rewards);
            }
        }
    }
    grant_rewards(state, package, now, &granted)?;
    store_tower(state, root)?;
    Ok(granted)
}

fn ensure_season_missions(
    package: Option<&Package>,
    info: &SeasonInfo,
    season: &mut Value,
    tower_history: &Value,
    now: i64,
) {
    if at_str(season, "id") != info.id {
        season["id"] = json!(info.id);
        season["missions"] = json!({});
        season["passWithGodCard"] = json!({});
        season["slots"] = json!({});
    }
    season["finishTs"] = json!(info.end);
    if !season["missions"].is_object() {
        season["missions"] = json!({});
    }
    for (mission_id, def) in &info.missions {
        let target = mission_target(def);
        let entry = &mut season["missions"][mission_id];
        if !entry.is_object() {
            *entry = json!({ "value": 0, "target": target, "hasRecv": false });
        } else {
            entry["target"] = json!(target);
            entry["value"] = json!(at_i64(entry, "value").clamp(0, target));
            entry["hasRecv"] = json!(at_bool(entry, "hasRecv"));
        }
        if def.template == "TowerSettlePass" {
            let tower = param(def, 1);
            if uses_historical_records(package, info, tower, now) {
                let total = tower_levels(package, tower, false).len() as i64;
                if total > 0 && at_i64(&tower_history[tower], "best") >= total {
                    entry["value"] = json!(target);
                }
            }
        }
    }
}

fn param(def: &MissionDef, index: usize) -> &str {
    def.param.get(index).map(String::as_str).unwrap_or("")
}

fn visit_missions(
    package: Option<&Package>,
    season: &mut Value,
    mut progress: impl FnMut(&MissionDef, i64) -> Option<i64>,
) {
    let season_id = at_str(season, "id").to_string();
    for id in mission_ids_of_group(package, &season_id) {
        let Some(def) = mission_def(package, &id) else {
            continue;
        };
        let entry = &mut season["missions"][&id];
        let value = at_i64(entry, "value");
        let target = mission_target(&def);
        if value < target {
            if let Some(next) = progress(&def, value) {
                entry["value"] = json!(next.min(target));
            }
        }
    }
}

pub(super) fn advance_battle_missions(
    package: Option<&Package>,
    root: &mut Value,
    now: i64,
    prev_cleared: i64,
) {
    let status = &root["current"]["status"];
    let tower = at_str(status, "tower");
    if !current_season(package, now).is_some_and(|info| info.towers.iter().any(|id| id == tower)) {
        return;
    }
    let hard = at_bool(status, "isHard");
    let god_card = at_str(&root["current"]["godCard"], "id").to_string();
    let cleared = cleared_layers(root);
    advance_floor_missions(
        package,
        &mut root["season"],
        &god_card,
        hard,
        prev_cleared,
        cleared,
    );
}

fn advance_floor_missions(
    package: Option<&Package>,
    season: &mut Value,
    god_card: &str,
    hard: bool,
    previous: i64,
    cleared: i64,
) {
    visit_missions(package, season, |def, current| {
        let threshold = param(def, 2).parse::<i64>().ok()?;
        if !(previous < threshold && threshold <= cleared) {
            return None;
        }
        match def.template.as_str() {
            "TowerCardPassLayer" if !god_card.is_empty() && param(def, 1) == god_card => Some(1),
            "TowerSettleLayer" => {
                let mode = if hard { "HARD" } else { "NORMAL" };
                param(def, 1)
                    .split(',')
                    .any(|allowed| allowed == mode)
                    .then_some(current + 1)
            }
            _ => None,
        }
    });
}

fn complete_run_missions(package: Option<&Package>, root: &mut Value, tower: &str, god_card: &str) {
    let profiles: Vec<_> = root["current"]["cards"]
        .as_object()
        .into_iter()
        .flat_map(Map::values)
        .map(|card| {
            (
                super::roster::card_profession(package, card).unwrap_or_default(),
                char_power_ids(package, at_str(card, "charId")),
            )
        })
        .collect();
    advance_full_clear_missions(package, &mut root["season"], tower, god_card, &profiles);
}

fn advance_full_clear_missions(
    package: Option<&Package>,
    season: &mut Value,
    tower: &str,
    god_card: &str,
    profiles: &[(String, Vec<String>)],
) {
    visit_missions(package, season, |def, _| {
        if def.template == "TowerSettlePass" {
            return (param(def, 1) == tower).then_some(1);
        }
        if god_card.is_empty() || param(def, 1) != god_card {
            return None;
        }
        if def.template == "TowerCardChallenge" {
            return (param(def, 2) == tower).then_some(1);
        }
        let min = param(def, 2).parse::<usize>().ok()?;
        let required = param(def, 3);
        let hits = match def.template.as_str() {
            "TowerCardSquad" => profiles
                .iter()
                .filter(|(_, powers)| powers.iter().any(|power| power == required))
                .count(),
            "TowerCardSquadWithProfession" => profiles
                .iter()
                .filter(|(profession, _)| required.split('^').any(|value| value == profession))
                .count(),
            _ => return None,
        };
        (hits >= min).then_some(1)
    });
}

pub(super) fn advance_recruit_mission(
    package: Option<&Package>,
    season: &mut Value,
    profession: &str,
) {
    visit_missions(package, season, |def, current| {
        (def.template == "TowerRecruit" && param(def, 2) == profession).then_some(current + 1)
    });
}

fn push_unique(target: &mut Value, value: &str) {
    let mut values = target.as_array().cloned().unwrap_or_default();
    if !values
        .iter()
        .any(|existing| existing.as_str() == Some(value))
    {
        values.push(json!(value));
    }
    *target = Value::Array(values);
}
