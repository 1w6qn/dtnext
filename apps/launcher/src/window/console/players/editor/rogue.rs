use super::*;

mod items;
pub(super) mod map;
mod operators;
pub(super) mod overview;
mod route;

pub(super) fn theme_name(id: &str) -> &str {
    match id {
        "rogue_1" => tr("傀影与猩红孤钻"),
        "rogue_2" => tr("水月与深蓝之树"),
        "rogue_3" => tr("探索者的银凇止境"),
        "rogue_4" => tr("萨卡兹的无终奇语"),
        "rogue_5" => tr("岁的界园志异"),
        "rogue_6" => tr("沉沦者的黑流树海"),
        _ => tr("未知主题"),
    }
}

const RUN: &[(&str, &str)] = &[
    ("/level", "指挥等级"),
    ("/exp", "指挥经验"),
    ("/hp/current", "当前生命"),
    ("/hp/max", "生命上限"),
    ("/shield", "护盾"),
    ("/gold", "源石锭"),
    ("/population/max", "希望总额"),
    ("/capacity", "编队上限"),
];
const MODULE: &[(&str, &str)] = &[
    ("/san/sanity", "灯火"),
    ("/dice/count", "骰子数量"),
    ("/vision/value", "视野"),
    ("/chaos/value", "坍缩值"),
    ("/fragment/limitWeight", "负荷上限"),
    ("/disaster/disperseStep", "驱散步数"),
    ("/gridZone/stepRemain", "剩余行动步数"),
    ("/scrap/limit", "零件箱容量"),
];
const GROWTH: &[(&str, &str)] = &[
    ("/bp/point", "里程碑积分"),
    ("/buff/score", "累计积分"),
    ("/buff/pointOwned", "可用成长点"),
    ("/bank/current", "投资余额"),
];

pub(super) fn route_summary(uid: &str, before: &Value, after: &Value) -> String {
    let mut lines = vec![format!("UID {uid}")];
    let old = &before["current"];
    let new = &after["current"];
    fn compare(lines: &mut Vec<String>, from: &Value, to: &Value, fields: &[(&str, &str)]) {
        for &(path, label) in fields {
            if let (Some(a), Some(b)) =
                (from.pointer(path).and_then(Value::as_i64), to.pointer(path).and_then(Value::as_i64))
                && a != b
            {
                lines.push(format!("{}  {a} → {b}", tr(label)));
            }
        }
    }
    compare(&mut lines, &old["game"], &new["game"], &[("/modeGrade", "难度"), ("/equivalentGrade", "等效难度")]);
    compare(&mut lines, &old["player"]["property"], &new["player"]["property"], RUN);
    compare(&mut lines, &old["module"], &new["module"], MODULE);
    compare(&mut lines, &old["module"], &new["module"], &[("/chaos/level", "坍缩等级")]);
    if old["module"]["chaos"]["chaosList"] != new["module"]["chaos"]["chaosList"] {
        lines.push(tr("坍缩范式将随等级调整。").into());
    }
    for (id, data) in before["outer"].as_object().into_iter().flatten() {
        let next = &after["outer"][id];
        if data == next {
            continue;
        }
        lines.push(tr_format!("同时保存「{}」的局外修改", "Also save progress changes for “{}”", theme_name(id)));
        compare(&mut lines, data, next, GROWTH);
        compare(&mut lines, data, next, &[("/bank/record", "历史最高余额")]);
        if data["collect"] != next["collect"] {
            lines.push(tr("图鉴状态将一并更新。").into());
        }
    }
    lines.join("\n")
}

struct Number {
    path: &'static str,
    title: &'static str,
    initial: i64,
    input: Entity<InputState>,
}

impl Number {
    fn load(
        data: &Value,
        fields: &'static [(&str, &str)],
        w: &mut Window,
        cx: &mut Context<Console>,
    ) -> Vec<Self> {
        fields
            .iter()
            .filter_map(|&(path, title)| {
                let initial = data.pointer(path)?.as_i64()?;
                let input = cx.new(|c| InputState::new(w, c).default_value(initial.to_string()));
                Some(Self { path, title, initial, input })
            })
            .collect()
    }

    fn apply(&self, data: &mut Value, cx: &Context<Console>) -> Result<()> {
        let value = self
            .input
            .read(cx)
            .value()
            .trim()
            .parse::<i64>()
            .with_context(|| tr_format!("{}应填写整数", "{} must be an integer", tr(self.title)))?;
        if value == self.initial {
            return Ok(());
        }
        ensure!(value >= 0, tr_format!("{}不能为负数", "{} cannot be negative", tr(self.title)));
        *data.pointer_mut(self.path).context(tr("缺少集成战略存档字段"))? = json!(value);
        if self.path == "/bank/current" {
            let record = data["bank"]["record"].as_i64().context(tr("缺少历史最高投资余额"))?;
            data["bank"]["record"] = json!(record.max(value));
        }
        Ok(())
    }
}

fn grid(numbers: &[Number], p: Palette) -> Div {
    row().flex_wrap().gap(px(10.)).children(numbers.iter().map(|number| {
        col().gap(px(4.)).w(px(136.)).child(label(tr(number.title), 13., p.muted)).child(Input::new(&number.input))
    }))
}

fn summary(data: &Value, fields: &[(&str, &str)], p: Palette) -> Div {
    row().flex_wrap().gap(px(14.)).children(fields.iter().filter_map(|&(path, title)| {
        let n = data.pointer(path)?.as_i64()?;
        Some(label(format!("{title} {n}"), 13., p.muted))
    }))
}

#[derive(Clone, Copy, PartialEq)]
enum Collection {
    Grade,
    Band,
    Relic,
}

impl Collection {
    fn path(self) -> &'static str {
        match self {
            Self::Grade => "/collect/modeGrade/NORMAL",
            Self::Band => "/collect/band",
            Self::Relic => "/collect/relic",
        }
    }

    fn choices(self) -> &'static [(i64, &'static str)] {
        match self {
            Self::Grade => &[(0, "未解锁"), (1, "已解锁"), (2, "已使用")],
            Self::Band => &[(0, "未解锁"), (1, "已解锁")],
            Self::Relic => &[(0, "未解锁"), (1, "已解锁"), (2, "已获得")],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Resources,
    Operators,
    Items,
    Route,
    Outer,
}

pub(super) struct Rogue {
    section: Section,
    pub(super) catalog: Value,
    operators: operators::Operators,
    items: items::Items,
    route: route::Route,
    run: Vec<Number>,
    module: Vec<Number>,
    themes: Vec<(String, Vec<Number>)>,
    selected: usize,
    collection: Collection,
    query: Search,
}

impl Rogue {
    pub(super) fn new(value: &Value, catalog: Value, w: &mut Window, cx: &mut Context<Console>) -> Self {
        let current = &value["current"];
        let active = string(&current["game"]["theme"]);
        let run = if active.is_empty() || current["record"]["brief"].is_object() || catalog["battle"] == true {
            Vec::new()
        } else {
            Number::load(&current["player"]["property"], RUN, w, cx)
        };
        let themes: Vec<_> = value["outer"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, data)| data.is_object())
            .map(|(id, data)| (id.clone(), Number::load(data, GROWTH, w, cx)))
            .collect();
        let selected = themes.iter().position(|(id, _)| id == active).unwrap_or(0);
        let query = Search::new("筛选难度或图鉴 ID", 6, |app| Some(&mut Self::current(app)?.query), w, cx);
        Self {
            section: if run.is_empty() { Section::Outer } else { Section::Resources },
            catalog,
            operators: operators::Operators::new(w, cx),
            items: items::Items::new(w, cx),
            route: route::Route::default(),
            module: Number::load(&current["module"], MODULE, w, cx),
            run,
            themes,
            selected,
            collection: Collection::Grade,
            query,
        }
    }

    pub(super) fn resume(&mut self, previous: Self) {
        if !self.run.is_empty() {
            self.section = previous.section;
            self.items = previous.items;
            self.operators = previous.operators;
            self.route = previous.route;
        }
        if let Some((id, _)) = previous.themes.get(previous.selected)
            && let Some(index) = self.themes.iter().position(|(key, _)| key == id)
        {
            self.selected = index;
            self.collection = previous.collection;
            self.query = previous.query;
        }
    }

    pub(super) fn action_page(&self) -> bool {
        matches!(self.section, Section::Operators | Section::Items | Section::Route)
    }

    fn current(app: &mut Console) -> Option<&mut Self> {
        app.players.editor.as_mut()?.rogue.as_mut()
    }

    pub(super) fn apply(&self, value: &mut Value, cx: &Context<Console>) -> Result<()> {
        for number in &self.run {
            number.apply(&mut value["current"]["player"]["property"], cx)?;
        }
        for number in &self.module {
            number.apply(&mut value["current"]["module"], cx)?;
        }
        for (id, numbers) in &self.themes {
            for number in numbers {
                number.apply(&mut value["outer"][id], cx).with_context(|| theme_name(id).to_owned())?;
            }
        }
        Ok(())
    }

    pub(super) fn render(
        &self, value: &Value, map: &map::Preview, p: Palette, cx: &Context<Console>,
    ) -> Div {
        let current = &value["current"];
        let active = string(&current["game"]["theme"]);
        let mut body = col().gap(px(10.));
        if active.is_empty() {
            body = body.child(label(tr("当前没有进行中的探索"), 14., p.muted));
        } else {
            let status = if current["record"]["brief"].is_object() { tr("待结算") } else { tr("当前探索") };
            body =
                body.child(bold(format!("{status}  ·  {}", theme_name(active)), 15., p.accent)).child(summary(
                    current,
                    &[
                        ("/game/modeGrade", tr("难度")),
                        ("/player/property/level", tr("指挥等级")),
                        ("/player/property/maxLevel", tr("等级上限")),
                        ("/player/property/exp", tr("指挥经验")),
                        ("/player/property/population/cost", tr("已用希望")),
                    ],
                    p,
                ));
        }
        if self.catalog["battle"] == true {
            body = body.child(label(tr("战斗中，请结束战斗后刷新再编辑本局。"), 14., p.muted));
        }
        if !self.run.is_empty() {
            use self::Section::*;
            let mut nav = row().flex_wrap().gap(px(6.));
            for (section, title) in [
                (Resources, "指挥与资源"),
                (Operators, "干员"),
                (Items, "藏品与道具"),
                (Route, "地图与难度"),
                (Outer, "局外养成"),
            ] {
                nav = nav.child(command(title, "", tr(title), self.section == section, p, cx, move |app, _, _| {
                    if let Some(form) = Self::current(app) {
                        form.section = section;
                    }
                }));
            }
            body = body.child(nav);
            if self.action_page() {
                if self.catalog.is_null() {
                    if self.section == Route {
                        body = body.child(map.render(current, &self.catalog, p, cx).0);
                    }
                    return body.child(label(
                        tr("缺少本局目录，请确认内容包已加载并重启新版服务端。"),
                        14.,
                        p.muted,
                    ));
                }
                body = body.child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.muted)
                        .child(tr("点击操作可预览结果，其他页未保存的数值和图鉴修改将一并提交。")),
                );
            }
            match self.section {
                Operators => {
                    return body.child(self.operators.render(current, &self.catalog["operators"], p, cx));
                }
                Items => {
                    return body.child(self.items.render(current, &self.catalog["items"], p, cx));
                }
                Route => {
                    return body.child(self.route.render(current, &self.catalog["route"], map, p, cx));
                }
                Resources => {
                    body = body.child(grid(&self.run, p)).child(
                        div().text_size(px(13.)).text_color(p.muted).child(
                            tr("经验足够时自动升级。等级变动会调整生命、希望和编队上限，手动修改的字段优先。"),
                        ),
                    );
                    if !self.module.is_empty() {
                        body = body.child(bold(tr("主题资源"), 15., p.accent)).child(grid(&self.module, p));
                    }
                    return body;
                }
                Outer => {}
            }
        }
        let Some((theme, numbers)) = self.themes.get(self.selected) else {
            return body.child(label(tr("尚无局外养成记录"), 14., p.muted));
        };
        let outer = &value["outer"][theme];
        let mut tabs = row().flex_wrap().gap(px(6.));
        for (i, (id, _)) in self.themes.iter().enumerate() {
            let selected = i == self.selected;
            tabs = tabs.child(click(
                ("rogue-theme", i),
                row()
                    .rounded(px(8.))
                    .px(px(10.))
                    .h(px(34.))
                    .bg(if selected { p.primary } else { p.surface })
                    .child(bold(
                        theme_name(id).to_owned(),
                        13.,
                        if selected { p.on_primary } else { p.accent },
                    )),
                cx,
                move |app, w, c| {
                    if let Some(form) = Self::current(app) {
                        form.selected = i;
                        form.query.clear(w, c);
                    }
                },
            ));
        }
        body.child(div().h(px(1.)).bg(p.border.opacity(0.24)))
            .child(bold(tr("局外养成"), 15., p.accent))
            .child(tabs)
            .child(summary(
                outer,
                &[
                    ("/buff/pointCost", tr("已用成长点")),
                    ("/bank/record", tr("历史最高余额")),
                    ("/bank/totalPut", tr("累计投资")),
                ],
                p,
            ))
            .child(grid(numbers, p))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(tr("投资余额超过历史最高值时会更新纪录。切换主题保留草稿。")),
            )
            .child(self.archive(theme, outer, p, cx))
    }

    fn archive(&self, theme: &str, outer: &Value, p: Palette, cx: &Context<Console>) -> Div {
        use Collection::*;
        let mut tabs = row().gap(px(6.)).flex_wrap();
        for (kind, title) in [(Grade, "常规难度"), (Band, "分队"), (Relic, "藏品")] {
            tabs = tabs.child(command(title, "", tr(title), self.collection == kind, p, cx, move |app, w, c| {
                if let Some(form) = Self::current(app) {
                    form.collection = kind;
                    form.query.clear(w, c);
                }
            }));
        }
        let term = self.query.term(cx);
        let path = self.collection.path();
        let mut items: Vec<_> = outer
            .pointer(path)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(key, _)| term.is_empty() || key.to_ascii_lowercase().contains(&term))
            .filter_map(|(key, entry)| Some((key, entry["state"].as_i64()?)))
            .collect();
        if self.collection == Grade {
            items.sort_by_key(|(key, _)| key.parse::<i64>().ok());
        }
        let mut body = col()
            .gap(px(6.))
            .child(tabs.child(div().min_w(px(160.)).flex_1().child(Input::new(&self.query.input))))
            .child(div().text_size(px(13.)).text_color(p.muted).child(
                tr("仅修改已有图鉴状态，通关记录与奖励保持不变。重新进入玩法时，已达成的解锁条件可能再次生效。"),
            ));
        if items.is_empty() {
            return body.child(label(
                if term.is_empty() { tr("存档中没有此类记录") } else { tr("没有匹配的记录") },
                13.,
                p.muted,
            ));
        }
        let choices = self.collection.choices();
        let (page, items) = self.query.page(items);
        for (i, (id, state)) in items {
            let title = if self.collection == Grade { tr_format!("难度 {id}", "Difficulty {id}") } else { id.clone() };
            let mut line = row().gap(px(6.)).child(label(title, 14., p.text).truncate().flex_1());
            if !choices.iter().any(|&(s, _)| s == state) {
                line = line.child(label(tr_format!("状态 {state}", "Status {state}"), 13., p.muted));
            }
            for &(n, name) in choices {
                let theme = theme.to_owned();
                let id = id.clone();
                line = line.child(command((name, i), "", tr(name), state == n, p, cx, move |app, _, _| {
                    if let Some(editor) = app.players.editor.as_mut()
                        && let Some(entries) = editor.value["outer"][&theme].pointer_mut(path)
                    {
                        entries[&id]["state"] = json!(n);
                    }
                }));
            }
            body = body.child(line);
        }
        let count = tr_format!("第 {} / {} 页", "Page {} / {}", page.index + 1, page.pages);
        body.child(page.footer(count, p, cx))
    }
}
