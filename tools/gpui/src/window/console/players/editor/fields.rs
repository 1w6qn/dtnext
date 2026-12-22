use super::*;

mod picker;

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
                                state.update(c, |input, c| input.set_value(i.to_string(), w, c));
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
