use super::*;
use dtnext_ops::save_edit::RunPreview;

impl SavePartition<'_> {
    pub(super) fn stage_run(
        &self,
        player: &mut PlayerState,
        edit: Edit,
        value_changed: bool,
        result: &mut Value,
    ) -> Result<Option<(String, SaveWrite)>, EditError> {
        let Self {
            uid,
            key,
            now,
            package,
            ..
        } = *self;
        let Edit {
            mut value,
            apply,
            run_action,
            run_preview,
            ..
        } = edit;
        let pkg = package.ok_or_else(|| Invalid("未加载集成战略内容包".into()))?;
        let at = match (apply, &run_preview) {
            (true, Some(preview)) if preview.at <= now => preview.at,
            (true, None) if run_action.is_none() => now,
            (false, None) => now,
            _ => return Err(Invalid("请先重新预览局内修改".into())),
        };
        let mut staged = player.fork();
        if value_changed {
            dtnext_rules::rlv2::edit::normalize(
                &mut staged,
                pkg,
                &self.current["current"],
                &mut value["current"],
            )
            .map_err(|e| Invalid(e.to_string()))?;
            staged
                .import_partition_with_delta(key, value)
                .map_err(storage)?;
        }
        if let Some(action) = &run_action {
            dtnext_rules::rlv2::edit::apply(&mut staged, pkg, at, action)
                .map_err(|e| Invalid(e.to_string()))?;
        }
        value = staged.get(&[key]).ok_or(Missing)?;
        self.validate(player, &value)?;
        if self.current == value {
            return Err(Invalid("本次操作未产生局内变化".into()));
        }
        // 用相同业务时间重算，并核对节点真值等不会下发给控制台的关联变更。
        let after = guard(uid, key, &value)?;
        let hidden = staged.get(&[EXT_PARTITION, "rlv2"]).unwrap_or_default();
        let proof = guard(uid, key, &json!([at, after, guard(uid, key, &hidden)?]))?;
        if let Some(preview) = run_preview {
            if preview.result != proof {
                return Err(Conflict);
            }
        }
        if !apply {
            result["value"] = value;
            result["runPreview"] = json!(RunPreview { at, result: proof });
            return Ok(None);
        }
        Ok(Some((after, SaveWrite::Run(staged))))
    }
}
