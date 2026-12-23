use super::*;

mod fields {
    use super::*;

    mod picker {
        use super::*;
        use gpui_component::input::InputEvent;

        const PAGE_SIZE: usize = 5;

        impl Section {
            pub(super) fn search(
                self,
                w: &mut Window,
                cx: &mut Context<Console>,
            ) -> Option<Entity<InputState>> {
                let placeholder = match self {
                    Self::Status => return None,
                    Self::Inventory => "筛选物品或输入新物品 ID",
                    Self::Troop => "筛选实例 ID 或 charId",
                    Self::Dungeon => "筛选关卡 ID",
                };
                let query = field(placeholder, w, cx);
                cx.subscribe(&query, |app, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && let Some(fields) = Fields::current(app)
                    {
                        fields.page = 0;
                        cx.notify();
                    }
                })
                .detach();
                Some(query)
            }

            fn entries(self, value: &Value) -> &Value {
                match self {
                    Self::Troop => &value["chars"],
                    Self::Dungeon => &value["stages"],
                    _ => value,
                }
            }

            pub(super) fn title(self, value: &Value, id: &str) -> String {
                match self {
                    Self::Troop => {
                        let row = &value["chars"][id];
                        let mut title = format!("#{id}　{}", string(&row["charId"]));
                        let current = string(&row["currentTmpl"]);
                        if !current.is_empty() && current != string(&row["charId"]) {
                            title.push_str(&format!("　当前职业 {current}"));
                        }
                        title
                    }
                    Self::Inventory if value.get(id).is_none() => {
                        format!("新增物品 {id}（填写数量后生效）")
                    }
                    _ => id.to_owned(),
                }
            }
        }

        impl Fields {
            pub(super) fn current(app: &mut Console) -> Option<&mut Self> {
                app.players.editor.as_mut()?.fields.as_mut()
            }

            fn select(app: &mut Console, id: &str, w: &mut Window, cx: &mut Context<Console>) {
                let Some(editor) = app.players.editor.as_mut() else {
                    return;
                };
                let Some(fields) = editor.fields.as_mut() else {
                    return;
                };
                if fields.selected.as_deref() == Some(id) {
                    return;
                }
                if let Err(error) = fields.apply(&mut editor.value, cx) {
                    return app.notice(error.to_string(), true, cx);
                }
                fields.selected = Some(id.to_owned());
                fields.load(&fields.section.entries(&editor.value)[id], w, cx);
            }

            pub(super) fn picker(
                &self,
                value: &Value,
                query: &Entity<InputState>,
                p: Palette,
                cx: &Context<Console>,
            ) -> Div {
                let entries = self.section.entries(value);
                let text = query.read(cx).value();
                let term = text.trim().to_ascii_lowercase();
                let mut matches = Vec::new();
                for (id, row) in entries.as_object().into_iter().flatten() {
                    if self.section != Section::Inventory && !row.is_object() {
                        continue;
                    }
                    if term.is_empty()
                        || id.to_ascii_lowercase().contains(&term)
                        || (self.section == Section::Troop
                            && string(&row["charId"]).to_ascii_lowercase().contains(&term))
                    {
                        matches.push((id, row));
                        if id.eq_ignore_ascii_case(&term) {
                            let last = matches.len() - 1;
                            matches.swap(0, last);
                        }
                    }
                }
                let mut controls = row().gap(px(6.)).child(edit(query));
                if self.section == Section::Inventory
                    && !term.is_empty()
                    && entries.get(text.trim()).is_none()
                {
                    let id = text.trim().to_owned();
                    controls = controls.child(command(
                        "add-item",
                        "",
                        "新增此 ID",
                        false,
                        p,
                        cx,
                        move |app, w, c| Self::select(app, &id, w, c),
                    ));
                }
                let pages = matches.len().div_ceil(PAGE_SIZE);
                let page = self.page.min(pages.saturating_sub(1));
                let count = if pages > 1 {
                    format!("共 {} 项　{}/{} 页", matches.len(), page + 1, pages)
                } else {
                    format!("共 {} 项", matches.len())
                };
                let mut footer = row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(label(count, 13., p.muted))
                    .child(label("切换时保留修改", 13., p.muted).flex_1());
                for (name, target) in [
                    ("上一页", page.checked_sub(1)),
                    ("下一页", (page + 1 < pages).then_some(page + 1)),
                ] {
                    if let Some(target) = target {
                        footer = footer.child(command(
                            name,
                            "",
                            name,
                            false,
                            p,
                            cx,
                            move |app, _, _| {
                                if let Some(fields) = Self::current(app) {
                                    fields.page = target;
                                }
                            },
                        ));
                    }
                }
                let mut list = col().gap(px(4.)).child(controls);
                for (i, (id, entry)) in matches
                    .into_iter()
                    .skip(page * PAGE_SIZE)
                    .take(PAGE_SIZE)
                    .enumerate()
                {
                    let active = self.selected.as_ref() == Some(id);
                    let detail = match self.section {
                        Section::Inventory => format!("× {entry}"),
                        Section::Troop => {
                            format!("精英 {}　Lv. {}", entry["evolvePhase"], entry["level"])
                        }
                        Section::Dungeon => {
                            let state = entry["state"]
                                .as_u64()
                                .and_then(|s| STATES.get(s as usize))
                                .copied()
                                .unwrap_or("未设置");
                            format!("{state}　通关 {} 次", entry["completeTimes"])
                        }
                        Section::Status => unreachable!(),
                    };
                    let id = id.clone();
                    list = list.child(click(
                        ("edit-entry", i),
                        row()
                            .px(px(10.))
                            .h(px(30.))
                            .gap(px(8.))
                            .rounded(px(7.))
                            .when(active, |r| r.bg(p.selected))
                            .child(
                                label(
                                    self.section.title(value, &id),
                                    14.,
                                    if active { p.accent } else { p.text },
                                )
                                .truncate()
                                .flex_1(),
                            )
                            .child(label(detail, 13., p.muted)),
                        cx,
                        move |app, w, c| Self::select(app, &id, w, c),
                    ));
                }
                list.child(footer)
            }
        }
    }

    const STATUS: &[(&str, &str)] = &[
        ("level", "博士等级"),
        ("exp", "博士经验"),
        ("ap", "当前理智"),
        ("maxAp", "理智上限"),
        ("gold", "龙门币"),
        ("diamondShard", "合成玉"),
        ("androidDiamond", "安卓源石"),
        ("iosDiamond", "iOS 源石"),
        ("hggShard", "高级凭证"),
        ("lggShard", "资质凭证"),
        ("classicShard", "通用凭证"),
        ("socialPoint", "信用"),
        ("gachaTicket", "寻访券"),
        ("tenGachaTicket", "十连寻访券"),
        ("classicGachaTicket", "中坚寻访券"),
        ("classicTenGachaTicket", "中坚十连券"),
        ("recruitLicense", "招聘许可"),
        ("instantFinishTicket", "加急许可"),
        ("practiceTicket", "演习券"),
    ];
    const OPERATOR: &[(&str, &str)] = &[
        ("level", "干员等级"),
        ("exp", "经验"),
        ("evolvePhase", "精英阶段"),
        ("potentialRank", "潜能提升次数"),
        ("mainSkillLvl", "技能等级"),
    ];
    const STAGE: &[(&str, &str)] = &[
        ("state", "关卡状态"),
        ("startTimes", "作战次数"),
        ("completeTimes", "通关次数"),
        ("practiceTimes", "演习次数"),
        ("noCostCnt", "免费次数"),
    ];
    const STATES: [&str; 4] = ["已解锁", "已尝试", "已通过", "三星完成"];

    #[derive(PartialEq, Clone, Copy)]
    enum Section {
        Status,
        Inventory,
        Troop,
        Dungeon,
    }

    enum Target {
        Field(&'static str),
        Mastery {
            template: Option<String>,
            index: usize,
        },
        Count,
    }

    struct Number {
        target: Target,
        label: String,
        initial: String,
        input: Entity<InputState>,
    }

    pub(super) struct Fields {
        section: Section,
        query: Option<Entity<InputState>>,
        page: usize,
        selected: Option<String>,
        remove: bool,
        numbers: Vec<Number>,
    }

    impl Fields {
        pub(super) fn new(
            key: &str,
            value: &Value,
            w: &mut Window,
            cx: &mut Context<Console>,
        ) -> Option<Self> {
            let section = match key {
                "status" if value.is_object() => Section::Status,
                "inventory" if value.is_object() => Section::Inventory,
                "troop" if value["chars"].is_object() => Section::Troop,
                "dungeon" if value["stages"].is_object() => Section::Dungeon,
                _ => return None,
            };
            let mut fields = Self {
                section,
                query: section.search(w, cx),
                page: 0,
                selected: None,
                remove: false,
                numbers: Vec::new(),
            };
            if section == Section::Status {
                fields.load(value, w, cx);
            }
            Some(fields)
        }

        fn load(&mut self, row: &Value, w: &mut Window, cx: &mut Context<Console>) {
            self.numbers.clear();
            self.remove = false;
            let mut add = |target, label: String, value: &Value| {
                let initial = value.as_i64().map(|n| n.to_string()).unwrap_or_default();
                let input = cx.new(|c| {
                    InputState::new(w, c)
                        .placeholder("未设置")
                        .default_value(initial.clone())
                });
                self.numbers.push(Number {
                    target,
                    label,
                    initial,
                    input,
                });
            };
            let properties = match self.section {
                Section::Status => STATUS,
                Section::Troop => OPERATOR,
                Section::Dungeon => STAGE,
                Section::Inventory => return add(Target::Count, "物品数量".into(), row),
            };
            for &(key, title) in properties {
                add(Target::Field(key), title.into(), &row[key]);
            }
            if self.section == Section::Troop {
                let base = string(&row["charId"]);
                let current = row["currentTmpl"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(base);
                let (template, profile) = match row["tmpl"].get(current) {
                    Some(profile) => (Some(current.to_owned()), profile),
                    None if current == base => (None, row),
                    None => return,
                };
                for (index, skill) in list(&profile["skills"])
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.is_object())
                {
                    add(
                        Target::Mastery {
                            template: template.clone(),
                            index,
                        },
                        format!("技能 {} 专精", index + 1),
                        &skill["specializeLevel"],
                    );
                }
            }
        }

        pub(super) fn apply(&self, value: &mut Value, cx: &Context<Console>) -> Result<()> {
            if self.remove {
                let id = self.selected.as_deref().context("请选择物品")?;
                value.as_object_mut().context("背包格式错误")?.remove(id);
                return Ok(());
            }
            let mut updates = Vec::new();
            for number in &self.numbers {
                let text = number.input.read(cx).value();
                if text.trim() == number.initial {
                    continue;
                }
                let n = text
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .filter(|&n| n >= 0)
                    .with_context(|| format!("{}应填写非负整数", number.label))?;
                updates.push((&number.target, n));
            }
            if updates.is_empty() {
                return Ok(());
            }
            let row = match self.section {
                Section::Status => value,
                Section::Troop => {
                    &mut value["chars"][self.selected.as_deref().context("请选择干员")?]
                }
                Section::Dungeon => {
                    &mut value["stages"][self.selected.as_deref().context("请选择关卡")?]
                }
                Section::Inventory => &mut value[self.selected.as_deref().context("请选择物品")?],
            };
            for (target, n) in updates {
                match target {
                    Target::Field(key) => row[*key] = json!(n),
                    Target::Count => *row = json!(n),
                    Target::Mastery { template, index } => {
                        let profile = match template {
                            Some(id) => &mut row["tmpl"][id],
                            None => &mut *row,
                        };
                        profile["skills"][*index]["specializeLevel"] = json!(n);
                    }
                }
            }
            Ok(())
        }

        pub(super) fn render(&self, value: &Value, p: Palette, cx: &Context<Console>) -> Div {
            let mut body = col().gap(px(10.));
            if let Some(query) = &self.query {
                body = body.child(self.picker(value, query, p, cx));
                let Some(id) = &self.selected else {
                    return body;
                };
                let mut title = row().gap(px(8.)).child(
                    bold(self.section.title(value, id), 15., p.accent)
                        .truncate()
                        .flex_1(),
                );
                if self.section == Section::Inventory && value.get(id).is_some() {
                    title = title.child(command(
                        "remove-item",
                        "",
                        if self.remove {
                            "撤销删除"
                        } else {
                            "删除物品"
                        },
                        false,
                        p,
                        cx,
                        |app, _, _| {
                            if let Some(fields) = Self::current(app) {
                                fields.remove = !fields.remove;
                            }
                        },
                    ));
                }
                body = body.child(title);
                if self.remove {
                    return body.child(label("已标记删除，提交后生效", 14., p.danger));
                }
            }
            let mut grid = row().flex_wrap().gap(px(10.));
            for number in &self.numbers {
                if matches!(number.target, Target::Field("state")) {
                    let selected = number.input.read(cx).value();
                    body = body.child(row().gap(px(6.)).flex_wrap().children(
                        STATES.iter().enumerate().map(|(i, name)| {
                            let state = number.input.clone();
                            command(
                                ("stage-state", i),
                                "",
                                name,
                                selected.as_str() == i.to_string(),
                                p,
                                cx,
                                move |_, w, c| {
                                    state
                                        .update(c, |input, c| input.set_value(i.to_string(), w, c));
                                },
                            )
                        }),
                    ));
                    continue;
                }
                grid = grid.child(
                    col()
                        .gap(px(4.))
                        .w(px(136.))
                        .child(label(number.label.clone(), 13., p.muted))
                        .child(Input::new(&number.input)),
                );
            }
            body.child(grid)
        }
    }
}
mod json_editor;
mod rogue;
mod preview {
    use serde_json::Value;

    pub(super) fn child_path(path: &str, key: &str) -> String {
        format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
    }

    fn summary(value: Option<&Value>) -> String {
        match value {
            None => "（无）".into(),
            Some(Value::Array(items)) => format!("数组（{} 项）", items.len()),
            Some(Value::Object(items)) => format!("对象（{} 项）", items.len()),
            Some(v) => {
                let text = v.to_string();
                if text.chars().count() > 80 {
                    format!("{}…", text.chars().take(80).collect::<String>())
                } else {
                    text
                }
            }
        }
    }

    #[derive(Default)]
    struct Changes {
        count: usize,
        lines: Vec<String>,
    }

    impl Changes {
        fn compare(&mut self, path: &str, old: Option<&Value>, new: Option<&Value>) {
            match (old, new) {
                (Some(Value::Object(a)), Some(Value::Object(b))) => {
                    for (key, from) in a {
                        self.compare(&child_path(path, key), Some(from), b.get(key));
                    }
                    for (key, to) in b {
                        if !a.contains_key(key) {
                            self.compare(&child_path(path, key), None, Some(to));
                        }
                    }
                }
                (Some(Value::Array(a)), Some(Value::Array(b))) => {
                    for i in 0..a.len().max(b.len()) {
                        self.compare(&format!("{path}/{i}"), a.get(i), b.get(i));
                    }
                }
                _ if old != new => {
                    self.count += 1;
                    if self.lines.len() < 40 {
                        self.lines
                            .push(format!("{path}\n{}  →  {}", summary(old), summary(new)));
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn describe(uid: &str, key: &str, before: &Value, after: &Value) -> String {
        let mut changes = Changes::default();
        changes.compare(key, Some(before), Some(after));
        let rest = changes.count - changes.lines.len();
        if rest > 0 {
            changes
                .lines
                .push(format!("另有 {rest} 处未显示，确认时将一并写入。"));
        }
        format!(
            "UID {uid}  ·  {} 处修改\n\n{}",
            changes.count,
            changes.lines.join("\n\n")
        )
    }
}

use fields::Fields;
use json_editor::JsonEditor;

pub(super) fn rogue_overview(value: &Value, p: Palette) -> Div {
    let current = &value["current"];
    let active = string(&current["game"]["theme"]);
    let mut view = col().gap(px(10.));
    let number = |v: &Value| {
        v.as_i64()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "—".into())
    };
    if active.is_empty() {
        view = view.child(label("暂无进行中的探索", 14., p.muted));
    } else {
        let property = &current["player"]["property"];
        let state = if current["record"]["brief"].is_object() {
            "待结算"
        } else {
            "当前探索"
        };
        let mut metrics = row().flex_wrap().gap(px(12.));
        for (title, amount) in [
            (
                "生命",
                format!(
                    "{} / {}",
                    number(&property["hp"]["current"]),
                    number(&property["hp"]["max"])
                ),
            ),
            ("护盾", number(&property["shield"])),
            ("源石锭", number(&property["gold"])),
            (
                "希望已用",
                format!(
                    "{} / {}",
                    number(&property["population"]["cost"]),
                    number(&property["population"]["max"])
                ),
            ),
        ] {
            metrics = metrics.child(
                col()
                    .gap(px(3.))
                    .min_w(px(68.))
                    .child(label(title, 13., p.muted))
                    .child(bold(amount, 16., p.text)),
            );
        }
        view = view.child(
            col()
                .bg(p.surface)
                .rounded(px(10.))
                .p(px(13.))
                .gap(px(10.))
                .child(bold(
                    format!("{state}  ·  {}", rogue::theme_name(active)),
                    15.,
                    p.accent,
                ))
                .child(metrics),
        );
    }
    let Some(themes) = value["outer"].as_object().filter(|v| !v.is_empty()) else {
        return view.child(label("暂无主题养成记录", 14., p.muted));
    };
    let line = |theme: String, points: String, growth: String, bank: String, color| {
        row()
            .gap(px(6.))
            .min_h(px(33.))
            .border_b_1()
            .border_color(p.border.opacity(0.18))
            .child(label(theme, 14., color).flex_1().truncate())
            .children(
                [points, growth, bank]
                    .into_iter()
                    .map(|n| label(n, 13., color).w(px(74.)).text_right()),
            )
    };
    view.child(
        col()
            .child(line(
                "主题".into(),
                "里程碑积分".into(),
                "可用成长点".into(),
                "投资余额".into(),
                p.muted,
            ))
            .children(themes.iter().map(|(id, data)| {
                line(
                    rogue::theme_name(id).to_owned(),
                    number(&data["bp"]["point"]),
                    number(&data["buff"]["pointOwned"]),
                    number(&data["bank"]["current"]),
                    p.text,
                )
            })),
    )
}

pub(super) struct Editor {
    uid: String,
    key: String,
    guard: String,
    original: Value,
    value: Value,
    fields: Option<Fields>,
    rogue: Option<rogue::Rogue>,
    json: Option<JsonEditor>,
}

impl Editor {
    fn new(
        uid: String,
        key: String,
        guard: String,
        value: Value,
        catalog: Value,
        w: &mut Window,
        cx: &mut Context<Console>,
    ) -> Self {
        let fields = Fields::new(&key, &value, w, cx);
        let rogue = (key == "rlv2").then(|| rogue::Rogue::new(&value, catalog, w, cx));
        let json =
            (fields.is_none() && rogue.is_none()).then(|| JsonEditor::new("", &value, w, cx));
        Self {
            uid,
            key,
            guard,
            original: value.clone(),
            value,
            fields,
            rogue,
            json,
        }
    }

    fn candidate(&self, cx: &Context<Console>) -> Result<Value> {
        let mut value = self.value.clone();
        if let Some(json) = &self.json {
            json.apply(&mut value, cx)?;
        } else if let Some(rogue) = &self.rogue {
            rogue.apply(&mut value, cx)?;
        } else if let Some(fields) = &self.fields {
            fields.apply(&mut value, cx)?;
        }
        Ok(value)
    }

    fn changed(&self, cx: &Context<Console>) -> bool {
        !self.candidate(cx).is_ok_and(|v| v == self.original)
    }

    pub(super) fn render(&self, p: Palette, cx: &Context<Console>) -> Div {
        let mut header = row()
            .gap(px(10.))
            .flex_wrap()
            .child(tile("edit", 42., p))
            .child(
                col()
                    .flex_1()
                    .min_w(px(130.))
                    .child(
                        bold(
                            format!(
                                "编辑存档  ·  {}",
                                if self.rogue.is_some() {
                                    "集成战略"
                                } else {
                                    &self.key
                                }
                            ),
                            17.,
                            p.text,
                        )
                        .truncate(),
                    )
                    .child(label(format!("UID {}", self.uid), 13., p.muted).truncate()),
            );
        if self.fields.is_some() || self.rogue.is_some() {
            header = header.child(command(
                "switch-mode",
                "",
                if self.json.is_some() {
                    "表单编辑"
                } else {
                    "JSON 编辑"
                },
                false,
                p,
                cx,
                Console::switch_mode,
            ));
        }
        header = header.child(command(
            "exit-editor",
            "",
            "返回",
            false,
            p,
            cx,
            Console::close_editor,
        ));
        if self.json.is_some() || !self.rogue.as_ref().is_some_and(rogue::Rogue::action_page) {
            header = header.child(command(
                "preview-save",
                "check",
                "预览修改",
                true,
                p,
                cx,
                Console::preview_save,
            ));
        }
        let content = match (&self.json, &self.fields, &self.rogue) {
            (Some(json), _, _) => json.render(&self.value, p, cx),
            (_, Some(fields), _) => fields.render(&self.value, p, cx),
            (_, _, Some(rogue)) => rogue.render(&self.value, p, cx),
            _ => unreachable!(),
        };
        col().flex_shrink_0().gap(px(14.))
            .child(panel(p).p(px(16.)).gap(px(14.)).child(header)
                .child(div().h(px(1.)).bg(p.border.opacity(0.24)))
                .child(content))
            .child(div().text_size(px(13.)).text_color(p.muted)
                .child(if self.key == "rlv2" {
                    "建议先备份存档。确认保存后，客户端桥会通知本服当前在线的同一角色同步集成战略，无需重新登录。"
                } else {
                    "确认保存后才会写入当前分区。建议先在「存档备份」中创建备份，游戏在线时请在保存后重新登录。"
                }))
    }
}

impl Console {
    pub(super) fn open_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Tab::Partition(key) = self.players.tab.clone() else {
            return;
        };
        let uid = self.players.uid().to_owned();
        let route = self.players.route(&format!("save/{}", encode(&key)));
        self.run(
            "正在读取完整存档分区",
            move |s| {
                let mut data = s
                    .get(&route)
                    .context("读取编辑数据失败，请确认服务端已更新并重启")?;
                ensure!(
                    data["uid"] == uid && data["key"] == key && data.get("value").is_some(),
                    "未收到对应玩家的完整存档分区"
                );
                let guard = data["guard"].as_str().context("缺少分区版本")?.to_owned();
                Ok((
                    uid,
                    key,
                    guard,
                    data["value"].take(),
                    data["runCatalog"].take(),
                ))
            },
            |a, (uid, key, guard, value, catalog), w, c| {
                a.players.editor = Some(Editor::new(uid, key, guard, value, catalog, w, c));
            },
            w,
            cx,
        );
    }

    pub(super) fn reload_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.players.editor.as_ref().is_some_and(|e| e.changed(cx)) {
            self.confirm(
                "重新读取存档？",
                "刷新将丢弃当前分区的未保存修改。",
                "丢弃并刷新",
                Self::open_editor,
            );
        } else {
            self.open_editor(w, cx);
        }
    }

    fn close_editor(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.players.editor.as_ref().is_some_and(|e| e.changed(cx)) {
            self.confirm(
                "放弃修改？",
                "当前分区的修改还没有保存。",
                "放弃修改",
                |a, _, _| a.players.editor = None,
            );
        } else {
            self.players.editor = None;
        }
    }

    fn switch_mode(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &mut self.players.editor else {
            return;
        };
        let value = match e.candidate(cx) {
            Ok(value) => value,
            Err(err) => return self.notice(format!("{err:#}"), true, cx),
        };
        if e.json.is_some() && e.key == "rlv2" {
            let mut previous = e.rogue.take().expect("集成战略表单");
            let mut form = rogue::Rogue::new(&value, previous.catalog.take(), w, cx);
            form.resume(previous);
            e.rogue = Some(form);
            e.json = None;
        } else if e.json.is_some() {
            let Some(fields) = Fields::new(&e.key, &value, w, cx) else {
                return self.notice("当前 JSON 结构无法使用表单编辑", true, cx);
            };
            e.fields = Some(fields);
            e.json = None;
        } else {
            e.json = Some(JsonEditor::new("", &value, w, cx));
        }
        e.value = value;
    }

    fn preview_save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.preview_edit(None, w, cx);
    }

    fn preview_run_action(
        &mut self,
        title: String,
        action: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preview_edit(Some((title, action)), w, cx);
    }

    fn preview_edit(
        &mut self,
        action: Option<(String, Value)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = &self.players.editor else {
            return;
        };
        let value = match e.candidate(cx) {
            Ok(value) if action.is_none() && value == e.original => {
                return self.notice("没有需要保存的修改", false, cx);
            }
            Ok(value) => value,
            Err(err) => return self.notice(format!("{err:#}"), true, cx),
        };
        let uid = e.uid.clone();
        let key = e.key.clone();
        let route = self.players.route(&format!("save/{}", encode(&key)));
        let mut body = json!({"expected":e.guard,"apply":false});
        let title = action.map(|(title, action)| {
            body["runAction"] = action;
            title
        });
        body["value"] = value;
        self.run(
            "正在校验存档修改",
            move |s| {
                let mut data = s.post(&route, &body)?;
                ensure!(
                    data["uid"] == uid
                        && data["key"] == key
                        && data["applied"] == false
                        && data["changed"] == true,
                    "服务端未确认本次变更"
                );
                if data["runPreview"].is_object() {
                    ensure!(data["value"].is_object(), "缺少局内修改预览");
                    body["runPreview"] = data["runPreview"].take();
                } else {
                    ensure!(body.get("runAction").is_none(), "服务端未返回局内修改预览");
                }
                body["apply"] = Value::Bool(true);
                Ok((
                    uid,
                    key,
                    route,
                    body,
                    data.get_mut("value").map(Value::take),
                ))
            },
            move |app, (uid, key, route, body, output), _, _| {
                let Some(editor) = &app.players.editor else {
                    return;
                };
                let result = output.as_ref().unwrap_or(&body["value"]);
                let mut detail = preview::describe(&uid, &key, &editor.original, result);
                if let Some(title) = &title {
                    detail = format!("{title}\n{detail}");
                }
                app.confirm(
                    "存档修改预览",
                    detail,
                    "确认保存",
                    move |app, w, c| {
                        let Some(editor) = &app.players.editor else {
                            return;
                        };
                        if editor.uid != uid
                            || editor.key != key
                            || body["expected"] != editor.guard
                            || !editor.candidate(c).is_ok_and(|v| v == body["value"])
                        {
                            return app.notice("内容已变化，请重新预览", true, c);
                        }
                        let repo = app.repo.clone();
                        let service = app.service.clone();
                        app.run(
                            "正在保存修改",
                            move |s| {
                                let data = s.post(&route, &body)?;
                                ensure!(
                                    data["uid"] == uid
                                        && data["key"] == key
                                        && data["applied"] == true,
                                    "保存结果未确认，请刷新核对"
                                );
                                let message = if key == "rlv2" {
                                    match crate::native::sync_roguelike(&repo, &service, &uid) {
                                        Ok(true) => "集成战略已保存，游戏已发起同步",
                                        Ok(false) => "集成战略已保存，本机未连接该角色",
                                        Err(_) => "集成战略已保存，未确认即时同步。请检查客户端桥，或在游戏内进行一次联网操作。",
                                    }
                                } else {
                                    "存档已保存，已在线的角色请重新登录游戏"
                                };
                                Ok((Players::load(s, &uid, Tab::Partition(key)), message))
                            },
                            |a, (selected, message), w, c| {
                                let previous = a.players.editor.take().filter(|e| e.json.is_none());
                                match selected {
                                    Ok(selection) => {
                                        a.players.select(selection, w, c);
                                        if let Some(old) = previous.and_then(|e| e.rogue)
                                            && let Some(guard) = a.players.data["guard"].as_str()
                                        {
                                            let mut editor = Editor::new(
                                                a.players.uid().to_owned(),
                                                "rlv2".into(),
                                                guard.to_owned(),
                                                a.players.data["value"].clone(),
                                                a.players.data["runCatalog"].take(),
                                                w,
                                                c,
                                            );
                                            if let Some(form) = &mut editor.rogue {
                                                form.resume(old);
                                            }
                                            a.players.editor = Some(editor);
                                        }
                                        a.notice(message, false, c);
                                    }
                                    Err(err) => {
                                        a.players.data =
                                            json!({"error":"存档已保存，请刷新后查看"});
                                        a.notice(
                                            format!("存档已保存，重新读取失败 · {err:#}"),
                                            true,
                                            c,
                                        );
                                    }
                                }
                            },
                            w,
                            c,
                        );
                    },
                );
            },
            w,
            cx,
        );
    }
}
