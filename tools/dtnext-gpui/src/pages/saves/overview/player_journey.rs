use super::*;

#[derive(Default)]
pub(super) struct JourneyView {
    pub(super) target: Option<u64>,
    pub(super) page: usize,
}

impl Desktop {
    pub(super) fn render_player_journey(
        &self, overview: &Overview, source: &str, cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let data = overview.journey.as_ref().unwrap_or(&Value::Null);
        let cleared = data["cleared"].as_u64().map(|n| n.to_string()).unwrap_or_else(|| "未读取".into());
        let mut view = card(cx, "出战与收支", format!("{source} · 有通关记录的关卡 {cleared}"));
        if let Some(id) = overview.stage.as_deref()
            && let Some(ap) = lib.catalog.journey_rules["costs"][id].as_i64()
        {
            view = view.child(format!("{} · 基础理智 {ap}", label(&lib.catalog.stage_names, id)));
        }
        if let Some(stages) = overview.progress.as_ref().and_then(|p| p["stages"].as_array()) {
            for row in stages {
                let Some(id) = row["stageId"].as_str() else { continue };
                if let Some(count) = row["clears"].as_u64() {
                    view = view.child(format!("{} · 已通关 {count} 次", label(&lib.catalog.stage_names, id)));
                }
            }
        }
        view
    }
}
