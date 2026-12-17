//! 错过的班次不补收、不补交；晚到的真实存档与手工确认历史二选一。
use super::*;
use serde_json::json;
use std::collections::BTreeMap;

impl Daily {
    fn assignments(&self, at: i64) -> Vec<&Value> {
        self.report["best"]["shifts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|shift| shift["from"] == at)
            .flat_map(|shift| shift["actionsAtStart"].as_array().into_iter().flatten())
            .filter(|action| action["route"] == "/building/assignChar")
            .collect()
    }

    fn checked(&self, at: i64) -> Vec<Value> {
        self.assignments(at)
            .into_iter()
            .enumerate()
            .filter(|(index, _)| self.actual.contains(index))
            .map(|(_, action)| action.clone())
            .collect()
    }

    /// 在续排页改锁时仍从已确认的边界起算，不重发预算或重新求解昨天的动作。
    pub(super) fn resume_for_locks(&self) -> Result<Option<Value>> {
        let old = &self.report["continuation"];
        if old.is_null() {
            return Ok(None);
        }
        let at = old["remainingFrom"].as_i64().context("原方案缺少续排边界")?;
        let remaining = self.visits.iter().map(|row| row.0)
            .filter(|&visit| visit > at).collect::<Vec<_>>();
        anyhow::ensure!(
            !remaining.is_empty() && old["confirmed"].is_array() && old["priorSettings"].is_object(),
            "缺少续排所需的原班次记录，请重新读取存档"
        );
        Ok(Some(json!({
            "snapshotDigest": self.report["snapshotDigest"], "contentHash": self.report["contentHash"],
            "origin": old["origin"], "at": at, "end": self.report["endTs"], "current": false,
            "confirmed": old["confirmed"], "remaining": remaining,
        })))
    }

    fn continuation(&self, current: bool, manual: bool) -> Option<Value> {
        let report = &self.report;
        let at = self.visits.get(self.index)?.0;
        let remaining = self
            .visits
            .iter()
            .skip(self.index + 1)
            .map(|v| v.0)
            .collect::<Vec<_>>();
        if remaining.is_empty() {
            return None;
        }
        let old = &report["continuation"];
        let origin = old["origin"]
            .as_i64()
            .or_else(|| report["startTs"].as_i64())?;
        let mut frames = BTreeMap::new();
        if !current {
            for row in old["confirmed"].as_array().into_iter().flatten() {
                frames.insert(row["at"].as_i64()?, row.clone());
            }
            for step in report["best"]["shifts"].as_array()? {
                for (key, actions, target) in [
                    ("from", "actionsAtStart", "start"),
                    ("through", "operationsAtEnd", "settle"),
                ] {
                    let t = step[key].as_i64()?;
                    if t >= at || frames.contains_key(&t) && t < report["startTs"].as_i64()? {
                        continue;
                    }
                    let frame = frames
                        .entry(t)
                        .or_insert_with(|| json!({"at":t,"settle":[],"start":[]}));
                    if !step[actions].as_array()?.is_empty() {
                        frame[target] = step[actions].clone();
                    }
                }
            }
            let actual = if manual {
                self.picker.changes.clone()
            } else {
                self.checked(at)
            };
            frames.insert(at, json!({"at":at, "settle":[], "start":actual}));
        }
        Some(json!({
            "snapshotDigest":report["snapshotDigest"], "contentHash":report["contentHash"],
            "origin":origin, "at":at, "end":report["endTs"], "current":current,
            "confirmed":frames.into_values().collect::<Vec<_>>(), "remaining":remaining,
        }))
    }
}

impl Desktop {
    pub(super) fn continue_daily(&mut self, current: bool, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let Some(request) = self
            .current_daily()
            .and_then(|plan| plan.continuation(current, self.planner.panel == 5))
        else {
            return;
        };
        self.planner.resume = Some(request);
        self.run(Tool::Plan, cx);
        self.planner.resume = None;
    }

    pub(super) fn render_resume(&self, plan: &Daily, cx: &mut Context<Self>) -> Div {
        let at = plan.visits[plan.index].0;
        let enabled = !self.tasks.busy();
        let actions = plan.assignments(at);
        let count = plan.visits.len().saturating_sub(plan.index + 1);
        let caption = if plan.actual.is_empty() {
            "本次没换，重排剩余班次"
        } else {
            "按勾选的换人续排"
        };
        card(cx, format!("{} · 剩余 {count} 次上线", daily::when(at)),
            "仅推算到原计划结束。下面勾选本次实际完成的换人；没换就留空。")
            .child(div().flex().flex_wrap().gap_2()
                .child(button("resume-cancel", "返回班次", false, enabled).on_click(cx.listener(|this, _, _, cx|{
                    this.planner.panel = 0;
                    cx.notify();
                })))
                .child(button("resume-submit", caption, true, enabled && count > 0)
                    .on_click(cx.listener(|this, _, _, cx| this.continue_daily(false, cx)))))
            .child(div().text_sm().child("继续即确认此前各班照做；本次未收货、交单或加速。只在副本复演过去，不重新求解过去。"))
            .when(actions.is_empty(), |page| page.child("此班原本没有换人。"))
            .child(div().id("resume-seat-list").max_h(px(166.)).overflow_y_scroll().child(
                div().flex().flex_col().gap_2().children(actions.into_iter().enumerate().map(|(i, action)| {
                    let label = action_line(action, &plan.report["assignedNames"]);
                    let selected = plan.actual.contains(&i);
                    let btn = Button::new(("resume-seat", i)).label(label).disabled(!enabled);
                    let btn = if selected { btn.primary() } else { btn };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(plan) = &mut this.planner.daily && !plan.actual.remove(&i) {
                            plan.actual.insert(i);
                        }
                        cx.notify();
                    }))
                }))
            ))
            .child(div().flex().child(button("resume-custom", "补记其他换人", false,
                enabled && count > 0 && plan.report["staffClasses"].is_object())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(plan) = &mut this.planner.daily {
                        plan.picker = super::picker::Picker::open(window, cx);
                        plan.picker.changes = plan.checked(at);
                        this.planner.panel = 5;
                    }
                    cx.notify();
                }))))
            .child(div().text_sm().child("已经交单、收货或游戏存档已更新时，用最新存档续排。为避免重复花费，不重发固定无人机和搓玉预算。"))
            .child(div().flex().child(button("resume-current", "以实际存档续排", false, enabled && count > 0)
                .on_click(cx.listener(|this, _, _, cx| this.continue_daily(true, cx)))))
    }
}
