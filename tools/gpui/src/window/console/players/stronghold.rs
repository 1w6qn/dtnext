use super::*;
mod round;

#[derive(Clone, Copy, PartialEq)]
enum Draft {
    None,
    Number(&'static str),
    Swap(usize),
}

pub(super) struct Stronghold {
    round: round::RoundEditor,
    season: usize,
    draft: Draft,
    value: Entity<InputState>,
}

impl Stronghold {
    pub(super) fn new(data: &Value, w: &mut Window, cx: &mut Context<Console>) -> Self {
        Self {
            round: round::RoundEditor::new(w, cx),
            season: list(&data["seasons"])
                .iter()
                .position(|s| s["current"] == true)
                .unwrap_or_default(),
            draft: Draft::None,
            value: field("输入新值", w, cx),
        }
    }

    fn lineup(&self, round: &Value, writable: bool, p: Palette, cx: &Context<Console>) -> Div {
        let units = list(&round["lineup"]);
        let mut body = col().gap(px(8.));
        let can_swap = writable && units.iter().any(|u| u["deployed"] == false);
        for (i, unit) in units.iter().enumerate() {
            let deployed = unit["deployed"] == true;
            let name = format!("{}  #{}", string(&unit["label"]), unit["id"]);
            let mut entry = row()
                .min_h(px(32.))
                .gap(px(10.))
                .child(label(if deployed { "在场" } else { "替补" }, 13., p.muted))
                .child(bold(name.clone(), 14., p.text).flex_1().truncate());
            if can_swap && deployed {
                let selected = self.draft == Draft::Swap(i);
                entry = entry.child(command(
                    ("swap-out", i),
                    "",
                    if selected {
                        "取消换下"
                    } else {
                        "选为换下"
                    },
                    selected,
                    p,
                    cx,
                    move |app, _, _| {
                        if let Some(view) = &mut app.players.stronghold {
                            view.draft = if selected {
                                Draft::None
                            } else {
                                Draft::Swap(i)
                            };
                        }
                    },
                ));
            } else if writable && let Draft::Swap(index) = self.draft {
                let out = &units[index];
                let (Some(from), Some(to)) = (out["id"].as_i64(), unit["id"].as_i64()) else {
                    continue;
                };
                let detail = format!("换下 {}  #{from}\n换上 {name}", string(&out["label"]));
                entry = entry.child(command(
                    ("swap-in", i),
                    "",
                    "预览换上",
                    true,
                    p,
                    cx,
                    move |app, _, _| app.preview_stronghold("roundSwap", from, to, &detail),
                ));
            }
            body = body.child(entry);
        }
        body
    }
}

impl Console {
    pub(super) fn stronghold(&self, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let data = &self.players.data;
        let Some(view) = &self.players.stronghold else {
            return empty("请刷新卫戍协议存档", p);
        };
        let seasons = list(&data["seasons"]);
        let Some(season) = seasons.get(view.season) else {
            return empty("该玩家暂无卫戍协议赛季存档", p);
        };
        let mut tabs = row().flex_wrap().gap(px(6.));
        for (i, s) in seasons.iter().enumerate() {
            let current = if s["current"] == true {
                "当前 · "
            } else {
                ""
            };
            let title = format!("{current}{} / {}", string(&s["id"]), string(&s["version"]));
            let selected = i == view.season;
            tabs = tabs.child(click(
                ("season", i),
                row()
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(if selected { p.selected } else { p.surface })
                    .child(bold(title, 13., if selected { p.accent } else { p.muted })),
                cx,
                move |app, _, _| {
                    if let Some(view) = &mut app.players.stronghold
                        && view.season != i
                    {
                        view.season = i;
                        view.draft = Draft::None;
                    }
                },
            ));
        }
        let round = &data["roundEditor"];
        let has_editor = round.is_object()
            && round["activity"] == season["id"]
            && round["version"] == season["version"];
        let preparing = season["solo"]["phase"] == "preparation";
        let reason = if self.readonly() {
            Some("当前控制台为只读模式")
        } else if season["current"] != true {
            Some("仅可修改当前赛季")
        } else if data["persistent"] != true {
            Some("未开启存档持久化，无法修改")
        } else if data["roomUnavailable"] == true {
            Some("协作房间状态不可用，暂时无法修改")
        } else if data["roomActive"] == true {
            Some("协作房间进行中，暂时无法修改。")
        } else if !has_editor && season["solo"].is_object() {
            let solo = &season["solo"];
            Some(if solo["matching"] == false {
                "本局内容版本与服务端不一致，无法修改。"
            } else if solo["resumePhase"] == "battle" || solo["phase"] == "battle" {
                "战斗中暂时无法编辑。进入普通整备阶段后刷新即可。"
            } else if solo["resumePhase"] == "specialPreparation"
                || solo["phase"] == "specialPreparation"
            {
                "请完成机变选择，进入普通整备阶段后刷新。"
            } else if preparing || solo["phase"] == "paused" {
                "本局未开放编辑，请确认使用本机新版服务端及当前规程单人模拟存档。"
            } else {
                "单人模拟进入普通整备阶段后，刷新即可编辑本局。"
            })
        } else if data["busy"] != false && !has_editor {
            Some("请结束模拟、结算或协作房间后再修改")
        } else {
            None
        };
        let writable = reason.is_none();
        let season_edit = writable && data["busy"] == false;
        let mut body = col().gap(px(10.)).child(tabs);
        if let Some(reason) = reason {
            body = body.child(label(reason, 13., p.muted));
        } else if has_editor {
            body = body.child(
                div()
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(if preparing {
                        "保存后将同步到游戏。若在游戏中进行了操作，请刷新后再编辑。"
                    } else {
                        "暂停期间可调整本回合，继续模拟时生效。"
                    }),
            );
        }

        let number = |key: &'static str,
                      title: &'static str,
                      raw: &Value,
                      min: i64,
                      max: i64,
                      enabled: bool| {
            let mut line = row()
                .min_h(px(35.))
                .gap(px(10.))
                .child(label(title, 14., p.muted));
            let Some(expected) = raw.as_i64() else {
                return line.child(label("—", 14., p.muted));
            };
            line = line.child(bold(expected.to_string(), 15., p.text));
            if !enabled {
                return line;
            }
            if view.draft == Draft::Number(key) {
                line.child(edit(&view.value))
                    .child(command(key, "", "预览", true, p, cx, move |app, _, c| {
                        let Some(view) = &app.players.stronghold else {
                            return;
                        };
                        let Some(value) = view
                            .value
                            .read(c)
                            .value()
                            .trim()
                            .parse::<i64>()
                            .ok()
                            .filter(|n| (min..=max).contains(n))
                        else {
                            return app.notice(
                                format!("{title}须为 {min} 至 {max} 的整数"),
                                true,
                                c,
                            );
                        };
                        if value == expected {
                            return app.notice("数值没有变化", false, c);
                        }
                        app.preview_stronghold(
                            key,
                            expected,
                            value,
                            &format!("{title}　{expected} → {value}"),
                        );
                    }))
                    .child(command(
                        "cancel-number",
                        "",
                        "取消",
                        false,
                        p,
                        cx,
                        |app, _, _| {
                            if let Some(view) = &mut app.players.stronghold {
                                view.draft = Draft::None;
                            }
                        },
                    ))
            } else {
                line.child(div().flex_1()).child(command(
                    key,
                    "edit",
                    "修改",
                    false,
                    p,
                    cx,
                    move |app, w, c| {
                        if let Some(view) = &mut app.players.stronghold {
                            view.draft = Draft::Number(key);
                            view.value.update(c, |state, cx| {
                                state.set_value(expected.to_string(), w, cx)
                            });
                        }
                    },
                ))
            }
        };
        if has_editor {
            let phase = if preparing { "整备中" } else { "已暂停" };
            body = body.child(bold(
                format!(
                    "单人模拟 · 第 {} 回合{phase}　金币 {}　生命 {}/{}",
                    round["round"], round["coin"], round["hp"], round["maxHp"]
                ),
                15.,
                p.accent,
            ));
            if writable && round["editor"].is_object() {
                body = body.child(view.round.tabs(p, cx));
                if let Some(content) = view.round.render(&round["editor"], p, cx) {
                    return body.child(content);
                }
            }
            body = body.child(number(
                "roundCoin",
                "回合金币",
                &round["coin"],
                0,
                255,
                writable,
            ));
            if let Some(max) = round["maxHp"].as_i64() {
                body = body.child(number(
                    "roundHp",
                    "回合生命",
                    &round["hp"],
                    1,
                    max,
                    writable,
                ));
            }
            body = body.child(view.lineup(round, writable, p, cx));
        } else if let (Some(round), Some(coin), Some(hp)) = (
            season["solo"]["round"].as_u64(),
            season["solo"]["coin"].as_i64(),
            season["solo"]["hp"].as_i64(),
        ) {
            body = body.child(label(
                format!("单人模拟 · 第 {round} 回合　金币 {coin}　生命 {hp}"),
                14.,
                p.accent,
            ));
        } else if season_edit {
            body = body.child(div().text_size(px(13.)).text_color(p.muted).child(
                "暂无单人模拟。进入普通整备阶段后刷新，即可编辑本局干员、装备、商店和盟约。",
            ));
        }
        body = body.child(bold("赛季记录", 15., p.accent));
        for (key, title) in [("balance", "商店余额"), ("trophies", "奖杯")] {
            body = body.child(number(
                key,
                title,
                &season[key],
                0,
                i64::from(i32::MAX),
                season_edit,
            ));
        }
        if let Some(earned) = season["earned"].as_i64() {
            body = body.child(label(format!("累计获得　{earned}"), 14., p.muted));
        }
        for mode in list(&season["modes"]) {
            let progress = if mode["unlocked"] == true {
                format!("胜利 {} 次", mode["wins"])
            } else {
                "未解锁".to_owned()
            };
            body = body.child(
                row()
                    .gap(px(8.))
                    .child(
                        label(string(&mode["name"]).to_owned(), 14., p.text)
                            .flex_1()
                            .truncate(),
                    )
                    .child(label(progress, 13., p.muted)),
            );
        }
        let strategies = list(&season["strategies"]);
        if !strategies.is_empty() {
            body = body.child(bold("策略", 15., p.accent));
        }
        for (i, strategy) in strategies.iter().enumerate() {
            let name = string(&strategy["name"]);
            let mut entry = row()
                .gap(px(8.))
                .min_h(px(32.))
                .child(label(name.to_owned(), 14., p.text).flex_1().truncate());
            if strategy["unlocked"] == true {
                entry = entry.child(label("已解锁", 13., p.good));
            } else {
                if let (Some(done), Some(total)) =
                    (strategy["progress"].as_i64(), strategy["target"].as_i64())
                {
                    entry = entry.child(label(format!("{done} / {total}"), 13., p.muted));
                }
                if season_edit {
                    let key = format!("strategy:{}", string(&strategy["id"]));
                    let detail = format!("解锁策略「{name}」\n解锁后无法在控制台重新锁定。");
                    entry = entry.child(command(
                        ("strategy", i),
                        "",
                        "解锁",
                        false,
                        p,
                        cx,
                        move |app, _, _| app.preview_stronghold(&key, 0, 1, &detail),
                    ));
                } else {
                    entry = entry.child(label("未解锁", 13., p.muted));
                }
            }
            body = body.child(entry);
        }
        body
    }

    fn preview_stronghold(&mut self, key: &str, expected: i64, value: i64, detail: &str) {
        let Some(view) = &self.players.stronghold else {
            return;
        };
        let uid = self.players.uid().to_owned();
        let data = &self.players.data;
        let season = &data["seasons"][view.season];
        let mut payload = json!({
            "activity": season["id"], "version": season["version"],
            "field": key, "expected": expected, "value": value,
        });
        let mut preview = format!(
            "UID {uid}　{} / {}\n",
            string(&season["id"]),
            string(&season["version"]),
        );
        if key.starts_with("round") {
            let round = &data["roundEditor"];
            payload["roundRevision"] = round["revision"].clone();
            preview.push_str(&format!("单人模拟 · 第 {} 回合\n", round["round"]));
        }
        preview.push_str(detail);
        let route = self.players.route("stronghold/save");
        self.confirm(
            "卫戍协议修改预览",
            preview,
            "确认保存",
            move |app, w, c| app.save_stronghold(uid, route, payload, w, c),
        );
    }

    fn save_stronghold(
        &mut self,
        uid: String,
        route: String,
        payload: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if uid != self.players.uid()
            || (payload.get("roundRevision").is_some()
                && payload["roundRevision"] != self.players.data["roundEditor"]["revision"])
        {
            return self.notice("所选存档已变化，请重新预览", true, cx);
        }
        self.run(
            "正在保存卫戍协议存档",
            move |session| {
                let receipt = session.post(&route, &payload)?;
                ensure!(
                    receipt["uid"] == uid && receipt["saved"] == true,
                    "保存结果未确认，请刷新核对"
                );
                Ok(receipt)
            },
            |a, receipt, w, c| {
                let mut next = Stronghold::new(&receipt, w, c);
                if let Some(old) = a.players.stronghold.take()
                    && receipt["roundEditor"]["editor"].is_object()
                {
                    next.round = old.round;
                }
                let preparing = receipt["seasons"][next.season]["solo"]["phase"] == "preparation";
                a.players.data = receipt;
                a.players.stronghold = Some(next);
                a.notice(
                    if preparing {
                        "本回合已保存，正在同步至在线游戏"
                    } else {
                        "卫戍协议存档已保存"
                    },
                    false,
                    c,
                );
            },
            w,
            cx,
        );
    }
}
