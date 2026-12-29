use super::*;

fn regulation_summary_activity(versions: &Value, activity: &str) -> bool {
    // Old solo receipts have no version ID. Only project if every version of
    // this activity belongs to the known protocol family.
    let versions = some_or!(versions.as_object(), return false);
    let mut found = false;
    for (version, row) in versions {
        if row.get("activityId").and_then(Value::as_str) != Some(activity) {
            continue;
        }
        if !super::super::data::is_regulation_version(version) {
            return false;
        }
        found = true;
    }
    found
}

fn cached_solo_settlement_response(
    receipt: &Value,
    regulation: impl FnOnce() -> bool,
) -> Option<Value> {
    let response = receipt.get("response")?.clone();
    // 房间移除后联合回执也可能到达单人入口，带 roomId 的记录即使损坏也不能按单人解释。
    let solo = receipt.get("roomId").is_none() && !text(receipt, "gameId").is_empty();
    let regulation = solo
        && receipt["soloRegulationSummary"]
            .as_bool()
            .unwrap_or_else(regulation);
    Some(settlement::native_response(response, regulation, false))
}

pub fn http_command(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    let activity = args
        .get("activityId")
        .or_else(|| args.get("actId"))
        .and_then(Value::as_str)
        .filter(|activity| !activity.is_empty())
        .or_bad_request("缺少卫戍协议活动 ID")?;
    let receipt = ["dnExt", "autochess", "settlements", activity];
    let cached = state.get(&receipt);
    // TCP 已结束并结算后，旧场景的 HTTP 战报仍可能晚于下一局到达。
    if action == "multiBattleFinish"
        && !data.is_legacy()
        && cached.as_ref().is_some_and(|receipt| {
            !settlement::is_cooperative_receipt(receipt)
                && receipt["response"]["result"] == 0
                && !text(receipt, "gameId").is_empty()
                && receipt["gameId"] == args["sceneId"]
        })
    {
        return Ok(dtnext_rules_core::report::empty_battle_finish());
    }
    let time = RunTime::http(args, now);
    let current = Run::read(state, activity)?;
    if action == "getSceneInfo" {
        let Some(mut run) = current.filter(|run| {
            run.scene_id == text(args, "gameId")
                && !run.phase.is_lobby()
                && run.phase != Phase::Finished
                && run.season(data).is_ok()
        }) else {
            return Ok(json!({"result": 6, "sceneId": "", "address": "", "token": ""}));
        };
        if expire_reconnect(&mut run, time) {
            run.save(state)?;
            return Ok(json!({"result": 6, "sceneId": "", "address": "", "token": ""}));
        }
        let wanted_address = text(args, "serverAddress");
        if !wanted_address.is_empty() && wanted_address != run.address {
            run.address = wanted_address.to_owned();
            season::set_team(state, activity, run.team_info())?;
            run.save(state)?;
        }
        let mut scene = run.scene_info();
        scene["result"] = json!(0);
        return Ok(scene);
    }
    let is_regulation_summary =
        || !data.is_legacy() && regulation_summary_activity(&data.versions, activity);
    let Some(mut run) = current else {
        if action == "settleGame" {
            let value = cached.as_ref().and_then(|receipt| {
                if settlement::is_cooperative_receipt(receipt) {
                    settlement::evicted_cooperative_response(receipt, package, data, activity)
                } else {
                    cached_solo_settlement_response(receipt, is_regulation_summary)
                }
            });
            if let Some(value) = value {
                return Ok(value);
            }
            return Ok(json!({"result": 6, "gameSettleData": null}));
        }
        if action == "quitGame"
            && cached
                .as_ref()
                .is_some_and(|value| value["gameId"] == args["gameId"])
        {
            return Ok(json!({"result": 0, "battleInfo": empty_battle(activity)}));
        }
        if action == "quitSingleGame" {
            let result = if cached.is_some_and(|value| value["gameId"] == args["sceneId"]) {
                0
            } else {
                1
            };
            return Ok(json!({"result": result, "battleInfo": null}));
        }
        return Err(RuleError::bad_request("未找到对应卫戍协议模拟"));
    };
    match action {
        "quitGame" | "quitSingleGame" => {
            let id_field = if action == "quitSingleGame" {
                "sceneId"
            } else {
                "gameId"
            };
            if run.scene_id != text(args, id_field) {
                return Ok(json!({"result": 6, "battleInfo": run.battle_info()}));
            }
            if run.phase.is_lobby() {
                clear_team(state, activity)?;
                state.remove_value(&Run::path(activity))?;
                return Ok(json!({"result": 0, "battleInfo": empty_battle(activity)}));
            }
            if run.phase != Phase::Finished {
                run.quit_solo(time);
                run.save(state)?;
            }
            Ok(json!({"result": 0, "battleInfo": run.battle_info()}))
        }
        "multiBattleStart" => {
            run.season(data)?;
            if run.scene_id != text(args, "sceneId") || run.phase.is_lobby() {
                return Ok(json!({"result": 1, "battleId": ""}));
            }
            if run.refresh_report_login(state) {
                run.save(state)?;
            }
            Ok(json!({"result": 0, "battleId": run.battle_id}))
        }
        "multiBattleFinish" => {
            if run.scene_id != text(args, "sceneId") || run.phase.is_lobby() {
                tracing::warn!(round = run.round, phase = ?run.phase, "卫戍战报拒绝：场景或阶段不匹配");
                return Err(RuleError::bad_request("卫戍协议战报场景不匹配"));
            }
            // 原生暂停退出只关闭战斗场景，HTTP 回调不能据此结算。
            if run.phase == Phase::Paused && run.is_regulation() && run.login_time.is_some() {
                return Ok(dtnext_rules_core::report::empty_battle_finish());
            }
            if let Err(error) = validate_finish_report(&run, args) {
                // 只记录校验器的固定错误文案，不能记录战报、场景标识或账号会话数据。
                tracing::warn!(round = run.round, phase = ?run.phase, reason = %error, "卫戍战报拒绝");
                return Err(error);
            }
            if !run.finished_log {
                run.finished_log = true;
                run.save(state)?;
            }
            Ok(dtnext_rules_core::report::empty_battle_finish())
        }
        "settleGame" => {
            if run.phase.is_lobby() {
                return Ok(json!({"result": 6, "gameSettleData": null}));
            }
            if run.phase != Phase::Finished {
                if args["quitBattle"] != true {
                    return Ok(json!({"result": 6, "gameSettleData": null}));
                }
                run.quit_solo(time);
            }
            if run.game_code == 3 {
                if let Ok(season) = run.season(data) {
                    run.refresh_solo_diy_bonds(package, data, season);
                }
            }
            let result = settlement::settle(state, package, data, &run, None)?;
            if run.game_code == 3
                && season::active_version(data, now).is_ok_and(|(active, _)| active == activity)
            {
                season::refresh(state, package, data, now)?;
            }
            clear_team(state, activity)?;
            // 收据保留内部状态码，同时固定首个回执的映射，重启换包后不能重算映射。
            let regulation = is_regulation_summary() && run.is_regulation();
            state.set_value(
                &receipt,
                json!({"gameId": run.scene_id, "response": result, "soloRegulationSummary": regulation,
                    "resumeRound": run.resume_check.as_ref().map(|check| check.round),
                    "resumeMatched": run.resume_check.as_ref().and_then(|check| check.unchanged),
                    "settledAt": time.business, "version": run.version_id}),
            )?;
            state.remove_value(&Run::path(activity))?;
            Ok(settlement::native_response(result, regulation, false))
        }
        _ => Err(RuleError::bad_request("未知的卫戍协议模拟操作")),
    }
}

pub(super) fn validate_finish_report(run: &Run, args: &Value) -> RuleResult {
    let login_time = run.login_time.or_bad_request("卫戍协议战斗尚未开始")?;
    let report = dtnext_rules_core::report::decrypt_battle_data(text(args, "data"), login_time)
        .map_err(|_| RuleError::bad_request("卫戍协议战报解密失败"))?;
    if report["battleId"].as_str() != Some(&run.battle_id)
        || args
            .pointer("/battleData/isCheat")
            .and_then(Value::as_str)
            .is_some_and(|flag| !flag.is_empty() && flag != "0")
    {
        return Err(RuleError::bad_request("卫戍协议战报校验失败"));
    }
    Ok(())
}
