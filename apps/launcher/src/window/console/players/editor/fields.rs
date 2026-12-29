use super::*;

mod picker;

const STATUS: &[(&str, &str)] = &[
    ("level", "博士等级"),
    ("exp", "博士经验"),
    ("ap", "当前理智"),
    ("maxAp", "理智上限"),
    ("gold", "龙门币"),
    ("diamondShard", "合成玉"),
    ("androidDiamond", "安卓至纯源石"),
    ("iosDiamond", "iOS 至纯源石"),
    ("hggShard", "高级凭证"),
    ("lggShard", "资质凭证"),
    ("classicShard", "通用凭证"),
    ("socialPoint", "信用"),
    ("gachaTicket", "寻访凭证"),
    ("tenGachaTicket", "十连寻访凭证"),
    ("classicGachaTicket", "中坚寻访凭证"),
    ("classicTenGachaTicket", "十连中坚寻访凭证"),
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
    ("noCostCnt", "旧版失败保护次数"),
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
    Field(&'static str, &'static str),
    Mastery {
        template: Option<String>,
        index: usize,
    },
    Count,
}

struct Number {
    target: Target,
    initial: String,
    input: Entity<InputState>,
}

impl Number {
    fn title(&self) -> String {
        match &self.target {
            Target::Mastery { index, .. } => tr_format!("技能 {} 专精", "Skill {} mastery", index + 1),
            Target::Field(_, name) => tr(name).to_owned(),
            Target::Count => tr("物品数量").to_owned(),
        }
    }
}

pub(super) struct Fields {
    section: Section,
    query: Option<Search>,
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
        let mut add = |target, value: &Value| {
            let initial = value.as_i64().map(|n| n.to_string()).unwrap_or_default();
            let input = localized_input("未设置", w, cx, |input| {
                input.default_value(initial.clone())
            });
            self.numbers.push(Number {
                target,
                initial,
                input,
            });
        };
        let properties = match self.section {
            Section::Status => STATUS,
            Section::Troop => OPERATOR,
            Section::Dungeon => STAGE,
            Section::Inventory => return add(Target::Count, row),
        };
        for &(key, title) in properties {
            if key != "noCostCnt" || row.get(key).is_some() {
                add(Target::Field(key, title), &row[key]);
            }
        }
        if self.section == Section::Troop {
            let Some((template, profile)) = dtnext_ops::save_overview::active_profile(row) else {
                return;
            };
            for (index, skill) in list(&profile["skills"])
                .iter()
                .enumerate()
                .filter(|(_, s)| s.is_object())
            {
                add(
                    Target::Mastery {
                        template: template.map(str::to_owned),
                        index,
                    },
                    &skill["specializeLevel"],
                );
            }
        }
    }

    pub(super) fn apply(&self, value: &mut Value, cx: &Context<Console>) -> Result<()> {
        if self.remove {
            let id = self.selected.as_deref().context(tr("请选择物品"))?;
            value.as_object_mut().context(tr("背包格式错误"))?.remove(id);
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
                .with_context(|| tr_format!("{}应填写非负整数", "{} must be a nonnegative integer", number.title()))?;
            updates.push((&number.target, n));
        }
        if updates.is_empty() {
            return Ok(());
        }
        let row = match self.section {
            Section::Status => value,
            Section::Troop => {
                &mut value["chars"][self.selected.as_deref().context(tr("请选择干员"))?]
            }
            Section::Dungeon => {
                &mut value["stages"][self.selected.as_deref().context(tr("请选择关卡"))?]
            }
            Section::Inventory => &mut value[self.selected.as_deref().context(tr("请选择物品"))?],
        };
        for (target, n) in updates {
            match target {
                Target::Field(key, _) => row[*key] = json!(n),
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
                        tr("撤销删除")
                    } else {
                        tr("删除物品")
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
                return body.child(label(tr("已标记删除，提交后生效"), 14., p.danger));
            }
        }
        let mut grid = row().flex_wrap().gap(px(10.));
        for number in &self.numbers {
            if matches!(number.target, Target::Field("state", _)) {
                let selected = number.input.read(cx).value();
                body = body.child(row().gap(px(6.)).flex_wrap().children(
                    STATES.iter().enumerate().map(|(i, name)| {
                        let state = number.input.clone();
                        command(
                            ("stage-state", i),
                            "",
                            tr(name),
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
                    .w(px(160.))
                    .child(label(number.title(), 13., p.muted))
                    .child(Input::new(&number.input)),
            );
        }
        body.child(grid)
    }
}
