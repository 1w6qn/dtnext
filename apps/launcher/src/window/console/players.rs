use super::*;
use std::collections::HashMap;

mod editor;
mod mail;
mod saves;
mod search;
mod stronghold;

use search::Search;

#[derive(Clone, PartialEq)]
enum Tab {
    Partition(String),
    Stronghold,
    Backups,
    Mail(u64),
}

impl Default for Tab {
    fn default() -> Self {
        Self::Partition("status".into())
    }
}

pub(super) struct Players {
    query: Entity<InputState>,
    results: Value,
    meta: Value,
    tab: Tab,
    data: Value,
    editor: Option<editor::Editor>,
    rogue_map: editor::MapPreview,
    stronghold: Option<stronghold::Stronghold>,
    show_more: bool,
    importing: bool,
    target: Entity<InputState>,
    seconds: Entity<InputState>,
    remark: Entity<InputState>,
    draft: Option<mail::Draft>,
    mail_templates: Value,
    mail_search: Search,
    expanded: Option<i64>,
    pending_mail: HashMap<String, Value>,
    pending_backup: HashMap<String, Value>,
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn date(value: &Value) -> String {
    value
        .as_i64()
        .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

fn on_preview(
    preview: fn(&mut Console, String, Value, &mut Window, &mut Context<Console>),
    title: String,
    action: Value,
) -> impl Fn(&mut Console, &mut Window, &mut Context<Console>) {
    move |app, w, cx| preview(app, title.clone(), action.clone(), w, cx)
}

fn note(text: impl Into<SharedString>, p: Palette) -> Div {
    div().text_size(px(13.)).text_color(p.muted).child(text.into())
}

fn choice(title: String, selected: bool, p: Palette) -> Div {
    row()
        .h(px(32.))
        .px(px(9.))
        .rounded(px(8.))
        .bg(if selected { p.primary } else { p.surface })
        .child(bold(title, 13., if selected { p.on_primary } else { p.accent }).truncate())
}

fn edit(state: &Entity<InputState>) -> Div {
    div().flex_1().min_w_0().child(Input::new(state))
}

impl Players {
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some()
    }

    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let query = search_field("输入 UID 或前缀", w, cx, |app, w, cx| app.search_players(false, w, cx));
        let mail_search = Search::new(
            "搜索邮件标题或历史日期", 12, |app| Some(&mut app.players.mail_search), w, cx,
        );
        Self {
            query,
            results: Value::Null,
            meta: Value::Null,
            tab: Tab::default(),
            data: Value::Null,
            editor: None,
            rogue_map: Default::default(),
            stronghold: None,
            show_more: false,
            importing: false,
            target: field("目标私服 UID", w, cx),
            seconds: cx.new(|c| InputState::new(w, c).default_value("3600")),
            remark: field("备份备注（可选）", w, cx),
            draft: None,
            mail_templates: Value::Null,
            mail_search,
            expanded: None,
            pending_mail: HashMap::new(),
            pending_backup: HashMap::new(),
        }
    }

    fn uid(&self) -> &str {
        string(&self.meta["uid"])
    }
    fn route(&self, suffix: &str) -> String {
        format!("players/{}/{}", encode(self.uid()), suffix)
    }

    fn load(session: &Session, uid: &str, mut tab: Tab) -> Result<(Value, Tab, Value)> {
        let base = format!("players/{}", encode(uid));
        let meta = session.get(&base)?;
        let keys = list(&meta["partitions"]);
        if let Tab::Partition(key) = &mut tab {
            if key != "rlv2" && !keys.iter().any(|v| string(v) == key.as_str()) {
                *key = keys.first().map(string).unwrap_or_default().to_owned();
            }
            if key == "autochessPerm" {
                tab = Tab::Stronghold;
            }
        }
        let data = match &tab {
            Tab::Stronghold => {
                let view = session.get(&format!("{base}/stronghold/save"))?;
                ensure!(
                    view["uid"] == uid && view["seasons"].is_array(),
                    tr("未收到该玩家的卫戍协议存档")
                );
                view
            }
            Tab::Partition(key) if key == "rlv2" => {
                if keys.iter().any(|k| k == "rlv2") {
                    let view = session.get(&format!("{base}/save/rlv2"))?;
                    ensure!(
                        view["uid"] == uid && view["key"] == "rlv2" && view["value"].is_object(),
                        tr("未收到该玩家的集成战略存档")
                    );
                    view
                } else {
                    Value::Null
                }
            }
            Tab::Partition(key) => {
                if key.is_empty() {
                    Value::Null
                } else {
                    match session.get(&format!("{base}/partitions/{}", encode(key))) {
                        Ok(data) => data,
                        Err(e) if Session::unauthorized(&e) || !session.ready() => return Err(e),
                        Err(e) => json!({"error":format!("{e:#}")}),
                    }
                }
            }
            Tab::Backups => session.get(&format!("{base}/backups"))?,
            Tab::Mail(offset) => session.get(&format!("{base}/mails/inbox?offset={offset}"))?,
        };
        Ok((meta, tab, data))
    }

    fn select(
        &mut self,
        (meta, tab, data): (Value, Tab, Value),
        w: &mut Window,
        cx: &mut Context<Console>,
    ) {
        if self.meta["uid"] != meta["uid"] {
            self.draft = None;
            self.mail_templates = Value::Null;
            self.mail_search.first();
            self.show_more = false;
            self.remark.update(cx, |s, c| s.set_value("", w, c));
            self.target.update(cx, |s, c| {
                s.set_value(string(&meta["uid"]).to_owned(), w, c)
            });
        }
        if self.meta["uid"] != meta["uid"] || self.tab != tab
            || self.data.pointer("/value/current/player/cursor") != data.pointer("/value/current/player/cursor")
        {
            self.rogue_map = Default::default();
        }
        self.expanded = None;
        self.stronghold =
            (tab == Tab::Stronghold).then(|| stronghold::Stronghold::new(&data, w, cx));
        self.meta = meta;
        self.tab = tab;
        self.data = data;
    }
}

impl Console {
    pub(super) fn refresh_players(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.players.editor.is_some() {
            return self.reload_editor(w, cx);
        }
        self.search_players(true, w, cx)
    }

    fn search_players(&mut self, retain: bool, w: &mut Window, cx: &mut Context<Self>) {
        let query = encode(self.players.query.read(cx).value().trim());
        let uid = self.players.uid().to_owned();
        let tab = self.players.tab.clone();
        self.run(
            tr("正在查询玩家"),
            move |s| {
                let results = s.get(&format!("players?q={query}&limit=50"))?;
                let items = list(&results["items"]);
                let selected = if retain && items.iter().any(|v| v["uid"] == uid) {
                    Players::load(s, &uid, tab)?
                } else if let Some(v) = items.first() {
                    Players::load(s, string(&v["uid"]), Tab::default())?
                } else {
                    (Value::Null, Tab::default(), Value::Null)
                };
                Ok((results, selected))
            },
            |app, (results, selected), w, cx| {
                app.players.results = results;
                app.players.select(selected, w, cx)
            },
            w,
            cx,
        );
    }

    fn open_player(&mut self, uid: String, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        self.run(
            tr("正在读取玩家"),
            move |s| Players::load(s, &uid, tab),
            |app, selected, w, cx| app.players.select(selected, w, cx),
            w,
            cx,
        )
    }

    fn player_tab(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        self.open_player(self.players.uid().to_owned(), tab, w, cx)
    }

    pub(super) fn players_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let v = &self.players;
        if let Some(editor) = &v.editor {
            return editor.render(&v.rogue_map, p, cx);
        }
        let items = list(&v.results["items"]);
        let mut sidebar = card(tr("玩家列表"), p)
            .when(!compact, |d| d.w(px(236.)))
            .child(
                row()
                    .gap(px(6.))
                    .p(px(12.))
                    .child(edit(&v.query))
                    .child(command(
                        "search-player",
                        "search",
                        "",
                        true,
                        p,
                        cx,
                        |a, w, c| a.search_players(false, w, c),
                    )),
            )
            .child(
                col()
                    .id("uids")
                    .overflow_y_scroll()
                    .max_h(px(if compact { 150. } else { 425. }))
                    .px(px(10.))
                    .children(items.iter().enumerate().map(|(i, item)| {
                        let uid = string(&item["uid"]).to_owned();
                        let active = uid == v.uid();
                        click(
                            ("uid", i),
                            row()
                                .gap(px(10.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .h(px(40.))
                                .when(active, |d| d.bg(p.selected))
                                .child(
                                    bold(uid.clone(), 15., if active { p.accent } else { p.text })
                                        .truncate()
                                        .flex_1(),
                                )
                                .child(label(tr_format!("分片 {}", "Shard {}", item["shard"]), 13., p.muted)),
                            cx,
                            move |a, w, c| a.open_player(uid.clone(), Tab::default(), w, c),
                        )
                    })),
            )
            .child(
                label(
                    if v.results.is_null() {
                        tr("尚未读取玩家列表").into()
                    } else if items.is_empty() {
                        tr("没有匹配的 UID").into()
                    } else {
                        tr_format!("显示 {} / {} 名玩家", "Showing {} of {} players", items.len(), v.results["total"])
                    },
                    13.,
                    p.muted,
                )
                .p(px(14.)),
            );
        if self.service.managed() {
            sidebar = sidebar.child(col().px(px(12.)).pb(px(6.)).child(command(
                "official-account-import",
                "upload",
                tr("官服账号导入"),
                true,
                p,
                cx,
                Self::open_official_import,
            )));
        }
        if !self.readonly() {
            sidebar = sidebar.child(col().px(px(12.)).pb(px(12.)).child(command(
                "import",
                "upload",
                if v.importing {
                    tr("取消导入")
                } else {
                    tr("从 JSON 导入存档")
                },
                false,
                p,
                cx,
                |a, _, _| a.players.importing = !a.players.importing,
            )));
        }
        let mut main = col().gap(px(16.)).min_w_0().when(!compact, |d| d.flex_1());
        if !self.readonly() && v.importing {
            main = main.child(
                card(tr("导入存档"), p)
                    .child(
                        div().p(px(12.)).text_size(px(13.)).text_color(p.muted)
                            .child(tr("手机号密码登录：请到启动台 → 存档管理 → 官服账号导入。")),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .p(px(16.))
                            .child(edit(&v.target))
                            .child(command(
                                "pick-save",
                                "",
                                tr("选取 JSON 并预览"),
                                true,
                                p,
                                cx,
                                Self::pick_save,
                            )),
                    ),
            );
        }
        if v.uid().is_empty() {
            let hint = if self.jobs.busy() {
                tr("正在读取玩家…")
            } else if v.query.read(cx).value().trim().is_empty() {
                tr("暂无玩家存档。可以导入已有存档，或在游戏中创建角色后刷新。")
            } else {
                tr("按 UID 查询并选择玩家，查看存档、备份和邮件。")
            };
            main = main.child(card(tr("玩家详情"), p).child(empty(hint, p)));
        } else {
            let (index, body) = match &v.tab {
                Tab::Partition(key) => (0, self.partitions(key, cx)),
                Tab::Stronghold => (0, self.partitions("autochessPerm", cx)),
                Tab::Backups => (1, self.backups(cx)),
                Tab::Mail(offset) => (2, self.mailbox(*offset, cx)),
            };
            let tabs = row()
                .border_b_1()
                .border_color(p.border.opacity(0.4))
                .px(px(8.))
                .children(
                    [tr("存档分区"), tr("存档备份"), tr("玩家邮件")]
                        .into_iter()
                        .enumerate()
                        .map(|(i, name)| {
                            let active = i == index;
                            click(
                                ("player-tab", i),
                                row()
                                    .px(px(12.))
                                    .h(px(44.))
                                    .border_b_2()
                                    .border_color(if active {
                                        p.primary
                                    } else {
                                        transparent_black()
                                    })
                                    .child(bold(
                                        name,
                                        15.,
                                        if active { p.accent } else { p.muted },
                                    )),
                                cx,
                                move |a, w, c| {
                                    a.player_tab(
                                        match i {
                                            1 => Tab::Backups,
                                            2 => Tab::Mail(0),
                                            _ => Tab::default(),
                                        },
                                        w,
                                        c,
                                    )
                                },
                            )
                        }),
                );
            main = main.child(
                panel(p)
                    .child(
                        row()
                            .p(px(18.))
                            .gap(px(12.))
                            .child(tile("users", 42., p))
                            .child(
                                col()
                                    .min_w_0()
                                    .flex_1()
                                    .child(bold(format!("UID {}", v.uid()), 18., p.text).truncate())
                                    .child(label(
                                        tr_format!(
                                            "分片 {}　状态版本 v{}", "Shard {}  State v{}",
                                            v.meta["shard"], v.meta["version"]
                                        ),
                                        13.,
                                        p.muted,
                                    )),
                            )
                            .child(label(tr("已加载"), 14., p.good)),
                    )
                    .child(tabs)
                    .child(body.p(px(16.))),
            );
        }
        col()
            .gap(px(16.))
            .flex_shrink_0()
            .when(!compact, |d| d.flex_row().items_start())
            .child(sidebar)
            .child(main)
    }

    fn partitions(&self, key: &str, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let v = &self.players;
        let keys = list(&v.meta["partitions"]);
        let common = [
            ("status", tr("基础状态")),
            ("inventory", tr("背包")),
            ("troop", tr("干员")),
            ("building", tr("基建")),
            ("dungeon", tr("关卡")),
            ("rlv2", tr("集成战略")),
            ("autochessPerm", tr("卫戍协议")),
        ];
        let mut tags = row().flex_wrap().gap(px(6.));
        let mut other = Vec::new();
        for part in keys.iter().map(string) {
            if !common.iter().any(|(id, _)| *id == part) {
                other.push((part, part));
            }
        }
        let more = !other.is_empty();
        for (i, (part, name)) in common
            .into_iter()
            .filter(|(id, _)| {
                matches!(*id, "rlv2" | "autochessPerm") || keys.iter().any(|k| k == id)
            })
            .chain(other.into_iter().filter(|_| v.show_more))
            .enumerate()
        {
            let selected = part == key;
            let tab = if part == "autochessPerm" {
                Tab::Stronghold
            } else {
                Tab::Partition(part.to_owned())
            };
            tags = tags.child(click(
                ("partition", i),
                row()
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(if selected { p.selected } else { p.surface })
                    .child(bold(
                        name.to_owned(),
                        14.,
                        if selected { p.accent } else { p.muted },
                    )),
                cx,
                move |a, w, c| a.player_tab(tab.clone(), w, c),
            ));
        }
        if more {
            tags = tags.child(click(
                "more-partitions",
                bold(
                    if v.show_more {
                        tr("收起")
                    } else {
                        tr("更多分区")
                    },
                    14.,
                    p.accent,
                )
                .px(px(6.)),
                cx,
                |a, _, _| a.players.show_more = !a.players.show_more,
            ));
        }
        let mut body = col().gap(px(14.)).child(tags);
        match key {
            "" => return body.child(empty(tr("暂无分区"), p)),
            "autochessPerm" => return body.child(self.stronghold(cx)),
            "rlv2" if v.data.is_null() => {
                return body.child(empty(tr("该玩家还没有集成战略存档，进入玩法后可刷新查看。"), p));
            }
            _ => {}
        }
        if !self.readonly() && key != "dnExt" {
            body = body.child(
                row()
                    .gap(px(10.))
                    .child(
                        bold(
                            if key == "rlv2" { tr("集成战略") } else { key }.to_owned(),
                            15.,
                            p.accent,
                        )
                        .flex_1()
                        .truncate(),
                    )
                    .child(command(
                        "edit-save",
                        "edit",
                        tr("编辑存档"),
                        true,
                        p,
                        cx,
                        Self::open_editor,
                    )),
            );
        }
        if key == "rlv2" {
            return body.child(editor::rogue_overview(v, p, cx));
        }
        let data = &v.data["json"];
        if key == "status"
            && let (Some(level), Some(ap), Some(max)) = (
                data["level"].as_u64(),
                data["ap"].as_u64(),
                data["maxAp"].as_u64(),
            )
        {
            body = body
                .child(
                    row()
                        .justify_between()
                        .child(bold(tr_format!("博士等级　Lv. {level}", "Doctor level  Lv. {level}"), 16., p.text))
                        .child(label(tr_format!("理智　{ap} / {max}", "Sanity  {ap} / {max}"), 14., p.accent)),
                )
                .child(
                    div().rounded_full().bg(p.surface).h(px(6.)).child(
                        div()
                            .rounded_full()
                            .h_full()
                            .bg(p.good)
                            .w(relative((ap as f32 / max.max(1) as f32).min(1.))),
                    ),
                );
        }
        if key == "building" && !self.readonly() {
            body = body.child(
                row()
                    .gap(px(8.))
                    .child(label(tr("快进秒数"), 14., p.muted))
                    .child(edit(&v.seconds))
                    .child(command(
                        "fast-forward",
                        "play",
                        tr("预览快进"),
                        false,
                        p,
                        cx,
                        Self::fast_forward,
                    )),
            );
        }
        if let Some(message) = v.data["error"].as_str() {
            return body.child(empty(format!("{key} · {}", tr(message)), p));
        }
        let text = v.data["textPreview"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| serde_json::to_string_pretty(data).unwrap_or_default());
        body.child(label(
            format!("{key} · {} B", v.data["rawLen"]),
            13.,
            p.muted,
        ))
        .child(
            col()
                .id("partition-data")
                .max_h(px(390.))
                .overflow_y_scroll()
                .child(code_block(text, p)),
        )
    }
}
