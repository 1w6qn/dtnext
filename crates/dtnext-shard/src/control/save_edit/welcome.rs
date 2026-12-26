use super::*;
use dtnext_ops::control::OfficialSource;

impl SavePartition<'_> {
    pub(super) fn repair_guide(
        self,
        worker: &mut ShardWorker,
        edit: &Edit,
        source_uid: &str,
        preview: Option<&str>,
    ) -> EditResult {
        let Self {
            uid,
            key,
            now,
            request_id,
            before,
            package,
            ..
        } = self;
        let apply = edit.apply;
        if key != "mission"
            || !edit.value.is_null()
            || edit.run_action.is_some()
            || edit.run_preview.is_some()
            || apply != preview.is_some()
        {
            return Err(Invalid(
                "见习迁移必须单独预览并确认，不接受其他存档编辑".into(),
            ));
        }
        if (apply || !edit.expected.is_empty()) && edit.expected != before {
            return Err(Conflict);
        }
        let package = package.ok_or_else(|| Invalid("未加载见习任务内容包".into()))?;
        worker.require_edit_wal()?;
        let player = &mut worker.players.get_mut(uid).expect("loaded player").player;
        let source = player
            .get(&[EXT_PARTITION, "officialImport"])
            .and_then(|value| serde_json::from_value::<OfficialSource>(value).ok())
            .filter(|source| source.valid() && source.uid == source_uid)
            .ok_or_else(|| Invalid("目标不是已确认的同一官服来源存档".into()))?;
        let release = package
            .release
            .as_ref()
            .filter(|release| {
                release.client_version.as_deref() == Some(source.client_version.as_str())
                    && release.res_version.as_deref() == Some(source.res_version.as_str())
            })
            .ok_or_else(|| Invalid("需要与本次官服导入版本一致的已校验内容包".into()))?;
        let old_welcome = player.get(&["openServerV3"]).ok_or(Missing)?;
        let mut candidate = player.fork();
        let details =
            dtnext_rules::open_server::v3::repair_initial_guide(&mut candidate, package, now)
                .map_err(|err| Invalid(err.to_string()))?
                .ok_or_else(|| {
                    if apply {
                        Conflict
                    } else {
                        Invalid(
                            "旧版领取不完整或新版并非未领取的初始形态；为保留真实进度，拒绝修复"
                                .into(),
                        )
                    }
                })?;
        let after = guard(uid, "mission", &candidate.get(&["mission"]).ok_or(Missing)?)?;
        let new_welcome = candidate.get(&["openServerV3"]).ok_or(Missing)?;
        // 迁移确认同时绑定官服来源、内容版本及两个分区的变更前后值。
        let proof = guard(
            uid,
            "welcome-guide-repair",
            &json!([
                source,
                release.release_id,
                before,
                guard(uid, "openServerV3", &old_welcome)?,
                after,
                guard(uid, "openServerV3", &new_welcome)?
            ]),
        )?;
        if !apply {
            return Ok(
                json!({"uid":uid,"key":"mission","applied":false,"changed":true,
                "guard":before,"repairPreview":proof,"repair":details}),
            );
        }
        if preview != Some(proof.as_str()) {
            return Err(Conflict);
        }
        worker
            .commit_save_edit(uid, now, |staged| {
                *staged = candidate;
                Ok(())
            })
            .map_err(|err| {
                tracing::warn!(
                    uid,
                    request_id,
                    status = err.status,
                    "welcome guide repair failed"
                );
                Storage
            })?;

        tracing::info!(uid, request_id, "completed original guide migration");
        Ok(
            json!({"uid":uid,"key":"mission","applied":true,"changed":true,
            "guard":after,"repair":details}),
        )
    }
}
