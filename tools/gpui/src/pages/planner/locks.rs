//! 点选锁定只改本地约束。已满足约束的复演无需重新计算。
use serde_json::json;
use std::collections::BTreeSet;

use super::*;

#[derive(Clone, Default)]
pub(super) struct Locks {
    pub(super) staff: BTreeSet<i64>,
    rooms: BTreeSet<String>,
    recipes: BTreeSet<String>,
    room_index: usize,
}

fn toggle<T: Ord>(set: &mut BTreeSet<T>, value: T) {
    if !set.remove(&value) {
        set.insert(value);
    }
}

impl Locks {
    pub(super) fn is_empty(&self) -> bool {
        self.rooms.is_empty() && self.recipes.is_empty() && self.staff.is_empty()
    }
}

impl Daily {
    pub(super) fn apply_locks(&self, config: &mut Value) {
        let locks = &self.locks;
        config["locked_rooms"] = json!(locks.rooms);
        config["daily"]["locked_staff"] = json!(locks.staff);
        // 续排会复用上次配置，先清除当时由界面写入的配方锁，再应用当前选择。
        if let Some(recipes) = config
            .get_mut("room_production")
            .and_then(Value::as_object_mut)
        {
            recipes.retain(|_, mode| mode.as_str() != Some("keep"));
        }
        let mut trades = Vec::new();
        for room in self.report["openingRooms"].as_array().into_iter().flatten() {
            let Some(slot) = room["slot"].as_str() else {
                continue;
            };
            if locks.rooms.contains(slot) || locks.recipes.contains(slot) {
                if room["kind"] == "MANUFACTURE" {
                    config["room_production"][slot] = "keep".into();
                } else if room["kind"] == "TRADING" {
                    trades.push(slot);
                }
            }
        }
        config["daily"]["fixed_trades"] = json!(trades);
    }

    pub(super) fn conflicts(&self) -> bool {
        let locks = &self.locks;
        if locks.is_empty() {
            return false;
        }
        for change in self.report["replay"]["best"]["handovers"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if change["slot"]
                .as_str()
                .is_some_and(|id| locks.rooms.contains(id))
            {
                return true;
            }
            let position = |key: &str, id: i64| {
                change[key]
                    .as_array()
                    .and_then(|ids| ids.iter().position(|n| n.as_i64() == Some(id)))
            };
            if locks
                .staff
                .iter()
                .any(|&id| position("before", id) != position("after", id))
            {
                return true;
            }
        }
        self.report["best"]["shifts"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|step| step["actionsAtStart"].as_array().into_iter().flatten())
            .any(|action| {
                let body = &action["body"];
                let Some(slot) = body["roomSlotId"]
                    .as_str()
                    .or_else(|| body["slotId"].as_str())
                else {
                    return false;
                };
                locks.rooms.contains(slot)
                    || (locks.recipes.contains(slot) && action["route"] != "/building/assignChar")
            })
    }
}

impl Desktop {
    pub(super) fn render_locks(&self, plan: &Daily, cx: &mut Context<Self>) -> Div {
        let rooms = plan.report["openingRooms"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let locks = &plan.locks;
        let index = locks.room_index.min(rooms.len().saturating_sub(1));
        let enabled = !self.tasks.busy();
        let mut page =
            card(
                cx,
                "选择要保留的安排",
                "锁整间保留人员与生产；仅锁干员仍允许更换同房其他人。",
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(button("locks-return", "返回班次", false, enabled).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.planner.panel = 0;
                            cx.notify();
                        }),
                    ))
                    .child(
                        button(
                            "locks-idle",
                            "锁空闲干员",
                            false,
                            enabled && plan.report["staffClasses"].is_object(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(plan) = &mut this.planner.daily {
                                plan.picker = super::picker::Picker::open(window, cx);
                                this.planner.panel = 6;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        button(
                            "locks-clear",
                            "清空锁定",
                            false,
                            enabled && !locks.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(plan) = &mut this.planner.daily {
                                plan.locks = Locks::default();
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        button(
                            "locks-replan",
                            "按锁定重排",
                            true,
                            enabled && plan.conflicts(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.run(Tool::Plan, cx))),
                    ),
            )
            .child(div().text_sm().child(if plan.conflicts() {
                "原方案会动到锁定项，请重排。"
            } else {
                "原方案与当前锁定一致，无需重算。"
            }));
        let Some(room) = rooms.get(index) else {
            return page.child("未读到房间，请用当前构建重新规划。");
        };
        let slot = label(&room["slot"]);
        let key = slot.clone();
        let recipe = slot.clone();
        let whole = locks.rooms.contains(&slot);
        let production = room["kind"] == "MANUFACTURE" || room["kind"] == "TRADING";
        let kind = |room: &Value| match room["kind"].as_str() {
            Some("TRADING") => "贸易站",
            Some("MANUFACTURE") => "制造站",
            Some("CONTROL") => "中枢",
            Some("DORMITORY") => "宿舍",
            _ => "房间",
        };
        page = page
            .child(
                div()
                    .id("locked-rooms-list")
                    .max_h(px(134.))
                    .overflow_y_scroll()
                    .child(div().flex().flex_wrap().gap_2().children(
                        rooms.iter().enumerate().map(|(i, other)| {
                            let id = label(&other["slot"]);
                            let title = format!(
                                "{} {}{}",
                                kind(other),
                                id,
                                if locks.rooms.contains(&id) {
                                    " · 已锁"
                                } else {
                                    ""
                                }
                            );
                            let control = Button::new(("locks-room", i))
                                .label(title)
                                .disabled(!enabled);
                            let control = if index == i {
                                control.primary()
                            } else {
                                control
                            };
                            control.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(plan) = &mut this.planner.daily {
                                    plan.locks.room_index = i;
                                }
                                cx.notify();
                            }))
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(format!("{} {}", kind(room), slot))
                    .child(
                        button(
                            "locks-whole",
                            if whole { "已锁整间" } else { "锁整间" },
                            whole,
                            enabled,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(plan) = &mut this.planner.daily {
                                toggle(&mut plan.locks.rooms, key.clone());
                            }
                            cx.notify();
                        })),
                    )
                    .when(production, |row| {
                        row.child(
                            button(
                                "locks-recipe",
                                if room["kind"] == "TRADING" {
                                    "保留接单策略".to_owned()
                                } else {
                                    format!("保留配方 {}", label(&room["formula"]))
                                },
                                whole || locks.recipes.contains(&slot),
                                enabled && !whole,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(plan) = &mut this.planner.daily {
                                        toggle(&mut plan.locks.recipes, recipe.clone());
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            )
            .child(
                div().flex().flex_wrap().gap_2().children(
                    daily::operators(&room["occupants"])
                        .into_iter()
                        .enumerate()
                        .map(|(i, id)| {
                            let name = plan.report["assignedNames"]
                                .get(id.to_string())
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .unwrap_or_else(|| format!("干员 #{id}"));
                            let locked = whole || locks.staff.contains(&id);
                            let control = Button::new(("locks-char", i))
                                .label(format!("{} {}", if locked { "已锁" } else { "锁定" }, name))
                                .disabled(!enabled || whole);
                            let control = if locked { control.primary() } else { control };
                            control.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(plan) = &mut this.planner.daily {
                                    toggle(&mut plan.locks.staff, id);
                                }
                                cx.notify();
                            }))
                        }),
                ),
            );
        page
    }
}
