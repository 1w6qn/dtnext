use super::*;

// 规程「战前选择」超时随机分配。按稳定顺序使用本局已保存的种子，重连不重抽。
pub(super) fn timeout_strategy<'a>(
    run: &Run,
    seat: usize,
    candidates: impl Iterator<Item = (&'a String, &'a Value)>,
) -> Option<(&'a String, &'a Value)> {
    let mut candidates: Vec<_> = candidates.collect();
    candidates.sort_unstable_by_key(|(id, row)| (int(row, "sortId"), id.as_str()));
    if candidates.is_empty() {
        return None;
    }
    let index = if run.is_regulation() {
        let seed = (u64::from(run.stage_seed as u32) << 32) | seat as u64;
        StdRng::seed_from_u64(seed).gen_range(0..candidates.len())
    } else {
        0
    };
    Some(candidates[index])
}

pub(super) fn choose_strategy(
    run: &mut Run,
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    band: &str,
    now: i64,
) -> RuleResult {
    let choices = rows(season, "bandDataListDict")?;
    let banned = run
        .opening_bonds
        .as_ref()
        .map(|draft| draft.selected_bans(&season["modeDataDict"][&run.mode_id]));
    let allowed = |id: &str, row: &Value| {
        band_allowed(run, id, row)
            && !banned.as_ref().is_some_and(|bans| {
                row["relateBondList"].as_array().is_some_and(|ids| {
                    !ids.is_empty()
                        && ids
                            .iter()
                            .all(|id| id.as_str().is_some_and(|id| bans.contains(id)))
                })
            })
    };
    let selected = if band.is_empty() {
        timeout_strategy(run, 0, choices.iter().filter(|(id, row)| allowed(id, row)))
    } else {
        choices
            .get_key_value(band)
            .filter(|(id, row)| allowed(id, row))
    }
    .or_bad_request("卫戍协议策略不可用")?;
    run.band_id = selected.0.clone();
    if let Some(draft) = &mut run.opening_bonds {
        let mode = &season["modeDataDict"][&run.mode_id];
        draft.lock_options(package, &data.shared, season, mode, &run.squad);
        let bans = draft.selected_bans(mode);
        if let Some(squad) = run.squad.as_object_mut() {
            squad.retain(|id, slot| {
                !opening_bonds::slot_excluded(package, &data.shared, season, id, slot, &bans)
            });
        }
        run.economy.set_opening_bans(bans);
    }
    super::super::chess_pool::add_strategy_reward_slots(
        package,
        data,
        season,
        &run.band_id,
        &mut run.squad,
    )?;
    run.hp = int(selected.1, "totalHp");
    if data.is_legacy() {
        run.phase = Phase::Loading;
        run.deadline = 0;
    } else {
        run.phase = Phase::Diy;
        run.deadline = now.saturating_add(enter_seconds(package, data, "CUSTOM_CHECK")?);
    }
    Ok(())
}

pub(super) fn band_allowed(run: &Run, id: &str, row: &Value) -> bool {
    !list_has(&row["inactiveModeIdList"], &run.mode_id)
        && int(row, "totalHp") > 0
        && run
            .available_bands
            .as_ref()
            .is_none_or(|bands| bands.contains(id))
}

pub(super) fn select_diy(run: &mut Run, season: &Value, ids: &Value) -> RuleResult {
    let ids = ids
        .as_array()
        .filter(|ids| ids.len() <= 4)
        .or_bad_request("无效的卫戍协议自选编队")?;
    let squad = run
        .squad
        .as_object()
        .or_internal("invalid AutoChess squad")?;
    let options = rows(season, "diyChessDict")?;
    let chess = rows(season, "charChessDataDict")?;
    let mut selected = BTreeSet::new();
    let mut tier_counts = BTreeMap::<i64, i64>::new();
    for id in ids {
        let id = id
            .as_i64()
            .and_then(|id| i16::try_from(id).ok())
            .filter(|id| selected.insert(*id))
            .or_bad_request("无效或重复的卫戍协议自选干员")?;
        let tier = options
            .keys()
            .find(|key| {
                squad.contains_key(key.as_str())
                    && chess
                        .get(key.as_str())
                        .is_some_and(|row| int(row, "identifier") == i64::from(id))
            })
            .and_then(|key| season["charShopChessDatas"].get(key))
            .and_then(|row| row["chessLevel"].as_i64())
            .or_bad_request("卫戍协议自选干员未配置")?;
        let count = tier_counts.entry(tier).or_default();
        let limit = int(
            &season["constData"]["diyCharLimitForLevels"],
            &tier.to_string(),
        );
        RuleError::reject_if(*count >= limit, "该调度阶段自选干员已达上限")?;
        *count += 1;
    }
    run.diy = selected.into_iter().collect();
    run.squad
        .as_object_mut()
        .expect("validated squad")
        .retain(|key, _| {
            !options.contains_key(key)
                || chess
                    .get(key)
                    .and_then(|row| row["identifier"].as_i64())
                    .and_then(|id| i16::try_from(id).ok())
                    .is_some_and(|id| run.diy.contains(&id))
        });
    run.phase = Phase::Loading;
    run.deadline = 0;
    Ok(())
}
