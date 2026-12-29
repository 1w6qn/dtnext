use super::*;

pub(super) fn edit_blocker(
    data: &Value,
    season: &Value,
    readonly: bool,
    has_editor: bool,
) -> Option<&'static str> {
    if readonly {
        Some(tr("当前控制台为只读模式"))
    } else if season["current"] != true {
        Some(tr("仅可修改当前赛季"))
    } else if data["persistent"] != true {
        Some(tr("未开启存档持久化，无法修改"))
    } else if data["roomUnavailable"] == true {
        Some(tr("协作房间状态不可用，暂时无法修改"))
    } else if data["roomActive"] == true {
        Some(tr("协作房间进行中，暂时无法修改。"))
    } else if !has_editor && season["solo"].is_object() {
        Some(solo_blocker(&season["solo"]))
    } else if data["busy"] != false && !has_editor {
        Some(tr("请结束模拟、结算或协作房间后再修改"))
    } else {
        None
    }
}

fn solo_blocker(solo: &Value) -> &'static str {
    if solo["matching"] == false {
        tr("本局内容版本与服务端不一致，无法修改。")
    } else if solo["resumePhase"] == "battle" || solo["phase"] == "battle" {
        tr("战斗中暂时无法编辑。进入普通整备阶段后刷新即可。")
    } else if solo["resumePhase"] == "specialPreparation" || solo["phase"] == "specialPreparation" {
        tr("请完成机变选择，进入普通整备阶段后刷新。")
    } else if solo["phase"] == "preparation" || solo["phase"] == "paused" {
        tr("本局未开放编辑，请确认使用本机新版服务端及当前规程单人模拟存档。")
    } else {
        tr("单人模拟进入普通整备阶段后，刷新即可编辑本局。")
    }
}

pub(super) fn solo_summary(body: Div, solo: &Value, season_edit: bool, p: Palette) -> Div {
    if let (Some(round), Some(coin), Some(hp)) = (
        solo["round"].as_u64(),
        solo["coin"].as_i64(),
        solo["hp"].as_i64(),
    ) {
        body.child(label(
            tr_format!("单人模拟 · 第 {round} 回合　金币 {coin}　生命 {hp}", "Solo · Round {round}  Coins {coin}  HP {hp}"),
            14.,
            p.accent,
        ))
    } else if season_edit {
        body.child(
            div().text_size(px(13.)).text_color(p.muted).child(
                tr("暂无单人模拟。进入普通整备阶段后刷新，即可编辑本局干员、装备、商店和盟约。"),
            ),
        )
    } else {
        body
    }
}

impl Stronghold {
    pub(super) fn season_tabs(&self, seasons: &[Value], p: Palette, cx: &Context<Console>) -> Div {
        let mut tabs = row().flex_wrap().gap(px(6.));
        for (i, s) in seasons.iter().enumerate() {
            let current = if s["current"] == true {
                tr("当前 · ")
            } else {
                ""
            };
            let title = format!("{current}{} / {}", string(&s["id"]), string(&s["version"]));
            let selected = i == self.season;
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
        tabs
    }

    pub(super) fn season_records(
        &self,
        mut body: Div,
        season: &Value,
        season_edit: bool,
        p: Palette,
        cx: &Context<Console>,
    ) -> Div {
        body = body.child(bold(tr("赛季记录"), 15., p.accent));
        for (key, title) in [("balance", tr("商店余额")), ("trophies", tr("奖杯"))] {
            let field = NumberField::new(key, title, 0, i64::from(i32::MAX));
            body = body.child(field.row(&season[key], self, season_edit, p, cx));
        }
        if let Some(earned) = season["earned"].as_i64() {
            body = body.child(label(tr_format!("累计获得　{earned}", "Total earned  {earned}"), 14., p.muted));
        }
        for mode in list(&season["modes"]) {
            let progress = if mode["unlocked"] == true {
                tr_format!("胜利 {} 次", "{} wins", mode["wins"])
            } else {
                tr("未解锁").to_owned()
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
            body = body.child(bold(tr("策略"), 15., p.accent));
        }
        for (i, strategy) in strategies.iter().enumerate() {
            body = body.child(strategy_row(i, strategy, season_edit, p, cx));
        }
        body
    }
}

fn strategy_row(
    i: usize,
    strategy: &Value,
    season_edit: bool,
    p: Palette,
    cx: &Context<Console>,
) -> Div {
    let name = string(&strategy["name"]);
    let mut entry = row()
        .gap(px(8.))
        .min_h(px(32.))
        .child(label(name.to_owned(), 14., p.text).flex_1().truncate());
    if strategy["unlocked"] == true {
        return entry.child(label(tr("已解锁"), 13., p.good));
    }
    if let (Some(done), Some(total)) = (strategy["progress"].as_i64(), strategy["target"].as_i64())
    {
        entry = entry.child(label(format!("{done} / {total}"), 13., p.muted));
    }
    if !season_edit {
        return entry.child(label(tr("未解锁"), 13., p.muted));
    }
    let key = format!("strategy:{}", string(&strategy["id"]));
    let detail = tr_format!("解锁策略「{name}」\n解锁后无法在控制台重新锁定。", "Unlock strategy “{name}”\nThe console cannot lock it again.");
    entry.child(command(
        ("strategy", i),
        "",
        tr("解锁"),
        false,
        p,
        cx,
        move |app, _, _| app.preview_stronghold(&key, 0, 1, &detail),
    ))
}
