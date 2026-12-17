//! 只编辑离线复演的已发生换班，不向游戏提交。职业和人数来自所选存档与内容包。
use super::*;
use crate::search_select::SearchQuery;
use gpui::{Entity, Window};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Picker {
    room: usize,
    seat: usize,
    role: String,
    page: usize,
    query: Option<Entity<InputState>>,
    pub(super) changes: Vec<Value>,
}

impl Picker {
    pub(super) fn open(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let query = crate::input(window, cx, "搜索干员名称或编号", String::new());
        cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(plan) = &mut this.planner.daily {
                    plan.picker.page = 0;
                }
                cx.notify();
            }
        })
        .detach();
        Self { query: Some(query), ..Self::default() }
    }
}

const PAGE: usize = 24;
type Rooms = BTreeMap<String, Vec<i64>>;

fn title(key: &str) -> &str {
    match key {
        "PIONEER" => "先锋",
        "WARRIOR" => "近卫",
        "TANK" => "重装",
        "SNIPER" => "狙击",
        "CASTER" => "术师",
        "MEDIC" => "医疗",
        "SUPPORT" => "辅助",
        "SPECIAL" => "特种",
        "" => "全部",
        _ => key,
    }
}

fn team(value: &Value, seats: usize) -> Vec<i64> {
    let mut ids: Vec<_> = value
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_i64().filter(|&id| id > 0).unwrap_or(-1))
        .collect();
    ids.resize(seats, -1);
    ids
}

impl Daily {
    fn roster_name(&self, id: i64) -> String {
        if id <= 0 {
            return "空位".into();
        }
        self.report["assignedNames"]
            .get(id.to_string())
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("#{id}"))
    }

    fn rooms_at_visit(&self, manual: bool) -> Rooms {
        let mut rooms: Rooms = self.report["openingRooms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|room| {
                let seats = room["seats"].as_u64().filter(|n| (1..=12).contains(n))?;
                Some((
                    room["slot"].as_str()?.to_owned(),
                    team(&room["occupants"], seats as usize),
                ))
            })
            .collect();
        if !manual {
            return rooms;
        }
        let at = self.visits[self.index].0;
        for change in self.report["replay"]["best"]["handovers"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if change["at"].as_i64().is_some_and(|time| time < at)
                && let Some(row) = change["slot"].as_str().and_then(|id| rooms.get_mut(id))
            {
                *row = team(&change["after"], row.len());
            }
        }
        // 与 assignChar 一致：新岗位整间替换，跨房调入的原位自动腾空。
        for change in &self.picker.changes {
            let body = &change["body"];
            let Some(slot) = body["roomSlotId"].as_str() else {
                continue;
            };
            let Some(current) = rooms.get(slot) else {
                continue;
            };
            let next = team(&body["charInstIdList"], current.len());
            for id in rooms.values_mut().flatten() {
                if *id > 0 && next.contains(id) {
                    *id = -1;
                }
            }
            rooms.insert(slot.to_owned(), next);
        }
        rooms
    }

    fn replace_seat(&mut self, id: i64) {
        let rooms = self.rooms_at_visit(true);
        let Some((slot, people)) = rooms.iter().nth(self.picker.room) else {
            return;
        };
        if people.get(self.picker.seat).is_none_or(|&v| v == id) {
            return;
        }
        let mut updated = people.clone();
        if let Some(previous) = updated.iter().position(|&v| v == id) {
            updated[previous] = -1;
        }
        updated[self.picker.seat] = id;
        self.picker
            .changes
            .push(json!({"route":"/building/assignChar",
            "body":{"roomSlotId":slot, "charInstIdList":updated}}));
    }
}

impl Desktop {
    pub(super) fn render_staff_picker(
        &self,
        plan: &Daily,
        manual: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let picker = &plan.picker;
        let enabled = !self.tasks.busy();
        let rooms = plan.rooms_at_visit(manual);
        let mut page = card(
            cx,
            if manual {
                "补记本次实际换人"
            } else {
                "锁定空闲干员"
            },
            if manual {
                "先选房间和座位，再点实际进驻的干员。跨房调入会同时腾空原位。只在副本复演。"
            } else {
                "点选后保持空闲，规划时不会被调入任何房间。"
            },
        );
        let occupied: BTreeMap<_, _> = rooms
            .iter()
            .flat_map(|(slot, ids)| ids.iter().filter(|&&id| id > 0).map(move |&id| (id, slot)))
            .collect();
        let people = plan.report["staffClasses"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| Some((key.parse::<i64>().ok()?, value.as_str()?)))
            .filter(|(id, _)| manual || !occupied.contains_key(id))
            .collect::<Vec<_>>();
        let roles: BTreeSet<_> = std::iter::once("")
            .chain(people.iter().map(|(_, role)| *role))
            .collect();
        let search = picker.query.as_ref()
            .map(|field| SearchQuery::new(&field.read(cx).value()));
        let mut choices: Vec<_> = people
            .into_iter()
            .filter(|(_, role)| picker.role.is_empty() || *role == picker.role.as_str())
            .map(|(id, _)| (plan.roster_name(id), id))
            .filter(|(name, id)| search.as_ref().is_none_or(|q| q.matches(&id.to_string(), name)))
            .collect();
        choices.sort();
        let last = choices.len().saturating_sub(1) / PAGE;
        let offset = picker.page.min(last);
        page = page.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "picker-back",
                        if manual {
                            "取消补记"
                        } else {
                            "返回锁定"
                        },
                        false,
                        enabled,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.planner.panel = if manual { 3 } else { 1 };
                        cx.notify();
                    })),
                )
                .when(manual, |row| {
                    row.child(
                        button(
                            "picker-undo",
                            "撤销上一步",
                            false,
                            enabled && !picker.changes.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(plan) = &mut this.planner.daily {
                                plan.picker.changes.pop();
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        button(
                            "picker-submit",
                            format!("按记录续排 · {} 步", picker.changes.len()),
                            true,
                            enabled && !picker.changes.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.continue_daily(false, cx))),
                    )
                }),
        );
        let mut current = None;
        if manual {
            let Some((_, seats)) = rooms.iter().nth(picker.room) else {
                return page.child("未读到可调整的房间，请重新规划。");
            };
            current = seats.get(picker.seat).copied();
            page = page
                .child(
                    div()
                        .id("manual-rooms")
                        .max_h(px(88.))
                        .overflow_y_scroll()
                        .child(div().flex().flex_wrap().gap_2().children(
                            rooms.keys().enumerate().map(|(index, slot)| {
                                let btn = Button::new(("picker-room", index))
                                    .label(slot.clone())
                                    .disabled(!enabled);
                                let btn = if index == picker.room {
                                    btn.primary()
                                } else {
                                    btn
                                };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(plan) = &mut this.planner.daily {
                                        plan.picker.room = index;
                                        plan.picker.seat = 0;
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
                        .gap_2()
                        .children(seats.iter().enumerate().map(|(index, &id)| {
                            let btn = Button::new(("picker-seat", index))
                                .label(format!("{} · {}", index + 1, plan.roster_name(id)))
                                .disabled(!enabled);
                            let btn = if index == picker.seat {
                                btn.primary()
                            } else {
                                btn
                            };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(plan) = &mut this.planner.daily {
                                    plan.picker.seat = index;
                                }
                                cx.notify();
                            }))
                        }))
                        .child(
                            button(
                                "picker-blank",
                                "撤下",
                                false,
                                enabled && current.is_some_and(|v| v > 0),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(plan) = &mut this.planner.daily {
                                    plan.replace_seat(-1);
                                }
                                cx.notify();
                            })),
                        ),
                )
                .when_some(picker.changes.last(), |page, action| {
                    page.child(div().text_sm().child(format!(
                        "最后一步：{}",
                        action_line(action, &plan.report["assignedNames"])
                    )))
                });
        }
        page.when_some(picker.query.as_ref(), |page, query| {
            page.child(div().w_full().max_w(px(360.)).child(Input::new(query).w_full().cleanable(true)))
        })
        .when(choices.is_empty(), |page| {
            page.child(div().text_sm().child("没有匹配的干员，可改选职业或清空搜索。"))
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(roles.into_iter().enumerate().map(|(index, role)| {
                    let key = role.to_owned();
                    let btn = Button::new(("picker-role", index))
                        .label(title(role).to_owned())
                        .disabled(!enabled);
                    let btn = if picker.role == role {
                        btn.primary()
                    } else {
                        btn
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(plan) = &mut this.planner.daily {
                            plan.picker.role = key.clone();
                            plan.picker.page = 0;
                        }
                        cx.notify();
                    }))
                })),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(
                    button("picker-prev", "上一页", false, enabled && offset > 0).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(plan) = &mut this.planner.daily {
                                plan.picker.page = offset.saturating_sub(1);
                            }
                            cx.notify();
                        }),
                    ),
                )
                .child(format!(
                    "{} 人 · {} / {}",
                    choices.len(),
                    offset + 1,
                    last + 1
                ))
                .child(
                    button("picker-next", "下一页", false, enabled && offset < last).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(plan) = &mut this.planner.daily {
                                plan.picker.page = (offset + 1).min(last);
                            }
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(
            div()
                .id(("staff-candidates", offset))
                .max_h(px(186.))
                .overflow_y_scroll()
                .child(
                    div().flex().flex_wrap().gap_2().children(
                        choices
                            .into_iter()
                            .skip(offset * PAGE)
                            .take(PAGE)
                            .enumerate()
                            .map(|(i, (mut name, id))| {
                                let selected = if manual {
                                    current == Some(id)
                                } else {
                                    plan.locks.staff.contains(&id)
                                };
                                if let Some(slot) = occupied.get(&id) {
                                    name.push_str(&format!(" · {slot}"));
                                }
                                let btn = Button::new(("picker-choice", i))
                                    .label(name)
                                    .disabled(!enabled || (manual && selected));
                                let btn = if selected { btn.primary() } else { btn };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(plan) = &mut this.planner.daily {
                                        if manual {
                                            plan.replace_seat(id);
                                        } else if !plan.locks.staff.remove(&id) {
                                            plan.locks.staff.insert(id);
                                        }
                                    }
                                    cx.notify();
                                }))
                            }),
                    ),
                ),
        )
    }
}
