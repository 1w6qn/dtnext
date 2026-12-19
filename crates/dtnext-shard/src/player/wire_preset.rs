//! Managed preset values available only to native client serializers.
//! A preset view never authorizes a claim and is not saved to WAL.

use dtnext_state::PlayerState;
use serde_json::Value;

use super::PlayerWorker;

fn set_overlay(
    view: &mut PlayerState,
    path: &mut Vec<String>,
    value: &Value,
) -> anyhow::Result<bool> {
    if let Value::Object(children) = value {
        let mut changed = false;
        for (key, child) in children {
            path.push(key.clone());
            changed |= set_overlay(view, path, child)?;
            path.pop();
        }
        return Ok(changed);
    }
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    view.set_value(&path, value.clone())
}

fn apply_task_view(view: &mut PlayerState, projection: &Value) -> Option<bool> {
    if projection
        .pointer("/provenance/kind")
        .and_then(Value::as_str)
        != Some("managed_local_preset")
        || projection.pointer("/provenance/displayOnly") != Some(&Value::Bool(true))
    {
        return None;
    }
    let root = projection.get("overlay")?.as_object()?;
    let mut changed = false;
    for (section, data) in root {
        // Never let a UI preview alter status, assets, building or hidden state.
        if !matches!(section.as_str(), "mission" | "openServerV3") {
            return None;
        }
        changed |= set_overlay(view, &mut vec![section.clone()], data).ok()?;
    }
    Some(changed)
}

impl PlayerWorker {
    pub(super) fn managed_progress_wire_view(&mut self, ts: i64) -> Option<PlayerState> {
        if !dtnext_rules::is_managed_maxed_sandbox(&mut self.player) {
            return None;
        }
        let package = self.package.as_deref()?;
        let projections = [
            dtnext_rules::mission::project_managed_welcome_progress(&mut self.player, package, ts),
            dtnext_rules::mission::project_managed_standard_missions(&mut self.player, package, ts),
        ];
        let mut view = self.player.fork();
        let mut changed = false;
        for projection in projections.into_iter().flatten() {
            changed |= apply_task_view(&mut view, &projection)?;
        }
        if let Some(mode_view) =
            dtnext_rules::autochess::season::managed_band_progress_wire_view(&mut view, package, ts)
        {
            view = mode_view;
            changed = true;
        }
        changed.then_some(view)
    }
}
