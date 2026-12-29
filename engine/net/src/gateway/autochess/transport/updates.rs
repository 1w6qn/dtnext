use super::commands::actions_at;
use super::*;

pub(super) async fn send_history(
    writer: &mut (impl AsyncWrite + Unpin),
    snapshot: &Value,
    sequence: i32,
    end: i32,
) -> io::Result<()> {
    let start = sequence.max(0).min(end);
    for start in (start..end).step_by(128) {
        let end = end.min(start.saturating_add(128));
        let actions: Vec<_> = (start..end)
            .map(|step| actions_at(snapshot, step))
            .collect::<io::Result<_>>()?;
        let steps: Vec<_> = (start..end)
            .zip(&actions)
            .map(|(sequence, actions)| BattleStep {
                sequence,
                duration: BOSS_STEP_MS as i32,
                actions,
            })
            .collect();
        send(
            writer,
            Frame {
                message_id: wire::BATTLE_BOSS_HISTORY_DN,
                body: battle::encode_battle_history(&steps)?,
            },
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn finish_boss_frames(
    writer: &mut (impl AsyncWrite + Unpin),
    snapshot: &Value,
    next_step: i32,
) -> io::Result<()> {
    let Some(terminal) = snapshot["boss"]["lastSavedStep"].as_i64() else {
        return Ok(());
    };
    let terminal = i32::try_from(terminal)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "卫戍协议领袖战末帧序号超限"))?;
    for sequence in next_step..=terminal {
        send(writer, boss_step(snapshot, sequence)?).await?;
    }
    Ok(())
}

pub(super) fn teammate_changed(previous: &Value, current: &Value) -> bool {
    let own = number(current, "seat") as usize;
    let before = previous["seats"].as_array().map_or(&[][..], Vec::as_slice);
    let after = current["seats"].as_array().map_or(&[][..], Vec::as_slice);
    before.len() != after.len()
        || before
            .iter()
            .zip(after)
            .enumerate()
            .any(|(index, (old, new))| index != own && old != new)
}

// 席位状态包不含领袖分组和共享生命，休整期间这两项变化都需要重发场景。
pub(super) fn scene_changed(previous: &Value, current: &Value) -> bool {
    if ["phase", "round", "sceneLost"]
        .iter()
        .any(|&key| current[key] != previous[key])
    {
        return true;
    }
    matches!(
        string(current, "phase"),
        "preparation" | "specialPreparation"
    ) && !current["bossTeamHp"].is_null()
        && (current["groups"] != previous["groups"]
            || current["bossTeamHp"] != previous["bossTeamHp"])
}

pub(super) async fn send_update(
    writer: &mut (impl AsyncWrite + Unpin),
    ticket: &Ticket<'_>,
    previous: &Value,
    current: &Value,
) -> io::Result<()> {
    // 切换观战席时，两份独立机变队列不能按槽位比较。
    if !ticket.team && previous["observer"] != current["observer"] {
        return send(writer, ticket.project(current, View::Phase)?).await;
    }
    if !ticket.team
        && ticket.cooperative
        && previous["phase"] == "specialPreparation"
        && previous["round"] == current["round"]
    {
        let before = &previous["specialPreparation"];
        let special = &current["specialPreparation"];
        let shared = special["isCoopSelection"] == true;
        let mut sent_pick = false;
        for (index, choice) in list(&special["playersQueue"]).enumerate() {
            if number(choice, "choice") < 0 || choice == &before["playersQueue"][index] {
                continue;
            }
            let player_index = if shared {
                number(choice, "uidIndex") as u8
            } else {
                current["observationSeat"]
                    .as_i64()
                    .unwrap_or_else(|| number(current, "seat")) as u8
            };
            send(
                writer,
                ticket.preparation_pick(special, player_index, choice),
            )
            .await?;
            sent_pick = true;
        }
        // 跳过退出席或无可领项的席位时没有选择回执，玩家状态包也不携带机变游标。
        if shared
            && !sent_pick
            && current["phase"] == "specialPreparation"
            && (special["currQueueIndex"] != before["currQueueIndex"]
                || special["finTs"] != before["finTs"])
        {
            return send(writer, ticket.project(current, View::Phase)?).await;
        }
    }
    if ticket.team || scene_changed(previous, current) {
        send(writer, ticket.project(current, View::Phase)?).await
    } else if ticket.cooperative {
        send(writer, ticket.project(current, View::PlayerStatus)?).await?;
        let observed = current["observer"].as_u64().map(|index| index as usize);
        if observed.is_some_and(|index| {
            let player = &current["seats"][index];
            let before = &previous["seats"][index];
            [
                "economy",
                "playerSkill",
                "battleSpecialEffects",
                "skillBondMaxAdd",
                "bounties",
            ]
            .iter()
            .any(|&key| player[key] != before[key])
        }) {
            send(writer, ticket.project(current, View::Preparation)?).await?;
        }
        Ok(())
    } else {
        Ok(())
    }
}
