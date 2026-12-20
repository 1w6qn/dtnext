use super::{Args, Session, backend, identifier, os, payload, status};
use anyhow::{Context, Result, bail, ensure};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{io::Write, process::Stdio};
use uuid::Uuid;

pub(super) fn action(session: &Session, args: &Args) -> Result<Value> {
    let uid = args.req("Key")?;
    ensure!(identifier(uid, 64), "玩家 UID 无效。");
    let kind = args.req("Kind")?;
    let hash = session.check_package(args)?;
    let route = format!("players/{uid}/backups");
    let mut data = match kind {
        "import-preview" | "import-create" | "import-replace" => {
            import(session, args, uid, &kind[7..])?
        }
        "backup-preview" | "backup-create" | "backup-delete" | "backup-restore" => {
            let id = args.req("BackupId")?;
            ensure!(
                id.len() == 32
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "备份 ID 无效。"
            );
            let mut request = json!({"action":&kind[7..], "id":id});
            if kind == "backup-create" {
                request["label"] = json!("桌面手动备份");
            } else if kind == "backup-restore" {
                ensure!(
                    os::processes("Arknights").is_empty(),
                    "请先退出游戏再恢复存档。"
                );
                let guard = args.req("Guard")?;
                ensure!(backend::hex64(guard), "缺少有效的恢复预览。");
                request["guard"] = json!(guard);
            }
            let mut reply = session.post(&route, &request)?;
            if kind != "backup-preview" {
                ensure!(
                    reply.is_object() && reply.get("uid").is_none_or(|value| value == uid),
                    "备份回执与目标不符，请刷新核对。"
                );
                reply["uid"] = json!(uid);
            }
            reply
        }
        _ => bail!("未知存档操作。"),
    };
    if !kind.ends_with("-preview") {
        data["checkedPackage"] = json!(hash);
        data["saveAction"] = json!(kind);
        match session.get(&route) {
            Ok(list) => data["backupList"] = list,
            Err(_) => eprintln!("存档操作已完成，暂时无法刷新备份列表。"),
        }
    }
    Ok(data)
}

fn rescue_backup(session: &Session, uid: &str) -> Result<String> {
    let id = Uuid::new_v4().simple().to_string();
    let body = json!({"action":"create", "id":id, "label":"桌面覆盖前备份"});
    session
        .post(&format!("players/{uid}/backups"), &body)
        .and_then(|reply| {
            ensure!(
                reply["backup"]["id"] == id && reply["alreadyCreated"] == false,
                "未确认生成新的备份。"
            );
            Ok(())
        })
        .with_context(|| format!("未覆盖。请刷新核对覆盖前备份 {id}"))?;
    ensure!(
        session.ready() && os::processes("Arknights").is_empty(),
        "已创建备份 {id}，但客户端或服务状态已变化，未覆盖。"
    );
    Ok(id)
}

fn import(session: &Session, args: &Args, uid: &str, mode: &str) -> Result<Value> {
    let source = std::path::Path::new(args.req("SaveFile")?);
    ensure!(os::plain(source), "请选择本机磁盘上的存档 JSON。");
    let path = backend::local(args.req("SaveFile")?)?;
    let bytes = backend::read_limit(&path, 8 * 1024 * 1024)
        .context("请选择本机不超过 8 MiB 的存档 JSON。")?;
    ensure!(!bytes.is_empty(), "存档为空，请重新选择。");
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let apply = mode != "preview";
    if apply {
        ensure!(
            args.req("SourceHash")? == hash,
            "源存档已改变，请重新预览。"
        );
        ensure!(
            os::processes("Arknights").is_empty(),
            "请先退出游戏再导入。"
        );
    }
    let rescue = (mode == "replace")
        .then(|| rescue_backup(session, uid))
        .transpose()?;
    let route = format!("players/{uid}/import-save?mode={mode}");
    let mut data = session
        .request(&route, Some(bytes))
        .map_err(|e| match &rescue {
            Some(id) => e.context(format!("已创建覆盖前备份 {id}，未收到导入成功回执。")),
            None => e,
        })?;
    if data["uid"] != uid
        || data["applied"] != apply
        || !data["existed"].is_boolean()
        || (apply && data["existed"] != rescue.is_some())
    {
        if let Some(id) = rescue {
            bail!("已创建覆盖前备份 {id}，导入回执不符，请刷新核对。");
        }
        bail!("导入回执与目标不符，请刷新核对。");
    }
    if !apply {
        data["sourceHash"] = json!(hash);
    }
    if let Some(id) = rescue {
        data["rescueId"] = json!(id);
    }
    Ok(data)
}

pub(super) fn replay(session: &Session, args: &Args) -> Result<Value> {
    let stage = args.req("StageId")?;
    let record = args.req("RecordId")?;
    ensure!(
        identifier(&stage.replace('#', "_"), 120) && backend::hex64(record),
        "录像标识无效。"
    );
    let route = format!("players/1/replays/{}~{record}", stage.replace('#', "%23"));
    let receipt = session.get(&route)?;
    ensure!(
        receipt["stageId"] == stage && receipt["recordId"] == record,
        "录像回执不匹配。"
    );
    let replay = receipt["battleReplay"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("服务端没有返回可用的录像")?;
    let exe = backend::tool_binary(args.repo(), "server")?;
    let mut child = backend::command(&exe, args.repo())
        .args([
            "--decode-save-replay",
            "--replay-stage",
            stage,
            "--replay-out",
            args.req("OutputPath")?,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let sent = child
        .stdin
        .take()
        .context("无法写入录像")?
        .write_all(replay.as_bytes());
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "录像提取失败。");
    sent?;
    let mut result: Value = dtnext_json::from_slice(&out.stdout)?;
    ensure!(
        result["stageId"] == stage && result["status"] == "exported",
        "提取工具的关卡或回执状态不匹配"
    );
    result["recordId"] = json!(record);
    result["uid"] = json!("1");
    result["source"] = json!("live");
    Ok(result)
}

pub(super) fn instance(slot: &Value) -> Option<u64> {
    slot["charInstId"]
        .as_u64()
        .filter(|id| (1..=i32::MAX as u64).contains(id))
}

pub(super) const SQUAD_SLOTS: usize = 12;

fn valid_members(slots: &[Value]) -> bool {
    slots.iter().all(|slot| slot.is_null() || instance(slot).is_some())
}

pub(super) fn readable_slots(slots: &Value) -> bool {
    slots.as_array().is_some_and(|slots| slots.len() <= SQUAD_SLOTS && valid_members(slots))
}

fn full_squad(slots: &Value) -> Option<&[Value]> {
    let slots = slots.as_array()?;
    (slots.len() == SQUAD_SLOTS).then_some(slots)
}

fn squad_request(
    args: &Args,
    id: &str,
    verify: bool,
    operation: &str,
    hash: &str,
) -> Result<(Value, bool)> {
    let session = Session::open(args, false)?;
    if verify {
        let journal = session.partition("journeyOverview")?;
        ensure!(
            journal["contentHash"] == hash,
            "不能确认本机服务版本，请刷新。"
        );
        let receipts = journal["receipts"]
            .as_array()
            .context("未能确认操作记录，请刷新。")?;
        let committed = receipts
            .iter()
            .filter(|r| r["kind"] == "squad" && r["subject"] == id && r["action"] == operation)
            .count()
            == 1;
        let mut troop = session.partition("troop")?;
        ensure!(
            readable_slots(&troop["squads"][id]["slots"]),
            "未找到可读的编队成员。"
        );
        return Ok((troop["squads"][id]["slots"].take(), committed));
    }
    let mut request = payload(args)?;
    request["operationId"] = json!(operation);
    request["packageHash"] = json!(hash);
    ensure!(
        full_squad(&request["slots"]).is_some() && full_squad(&request["expectedMemberIds"]).is_some(),
        "提交缺少完整的原编队或目标编队。"
    );
    let reply = session.post(&format!("players/1/squads/{id}"), &request)?;
    ensure!(
        reply["operationId"] == operation
            && reply["squadId"]
                .as_u64()
                .is_some_and(|n| n.to_string() == id)
            && reply["changed"] == true
            && full_squad(&reply["slots"]).is_some_and(valid_members),
        "编队回执结构不正确。"
    );
    Ok((reply, true))
}

pub(super) fn squad(args: &Args) -> Result<Value> {
    let id = args.req("SquadId")?;
    let request = args.req("RequestId")?;
    let digits =
        |s: &str, max| (1..=max).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit());
    ensure!(
        digits(id, 10) && digits(request, 20),
        "编队或请求标识无效。"
    );
    let operation = args.req("OperationId")?;
    let hash = args.req("PackageHash")?;
    ensure!(
        backend::hex64(hash)
            && operation.len() == 32
            && operation
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "编队操作标识或内容包无效。"
    );
    let verify = args.flag("Verify");
    ensure!(
        verify == args.get("RequestJson").is_none_or(|s| s.trim().is_empty()),
        "编队操作必须为提交或只读核对之一。"
    );
    // 请求中断时，服务端可能已提交，交给界面只读核对。
    let (outcome, data, committed) = match squad_request(args, id, verify, operation, hash) {
        Ok((data, committed)) => (if verify { "read" } else { "saved" }, data, committed),
        Err(_) if verify => ("read-failed", Value::Null, false),
        Err(e) if status(&e) == Some(StatusCode::CONFLICT) => ("conflict", Value::Null, false),
        Err(_) => ("uncertain", Value::Null, false),
    };
    Ok(
        json!({"requestId":request, "operationId":operation, "committed":committed, "squadId":id, "outcome":outcome, "data":data}),
    )
}
