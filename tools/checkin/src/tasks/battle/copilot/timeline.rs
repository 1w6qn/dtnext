use super::{roster::Team, *};

const MAX_ACTIONS: usize = 500;

fn normalized(s: &str) -> String {
    s.chars()
        .filter(|&c| !c.is_whitespace() && !matches!(c, '_' | '-'))
        .collect::<String>()
        .to_ascii_lowercase()
}

fn direction(raw: &Value, notes: &mut Notes) -> i64 {
    match normalized(text(raw)).as_str() {
        "up" | "上" => 0,
        "right" | "右" | "none" | "无" => 1,
        "down" | "下" => 2,
        "left" | "左" => 3,
        _ => {
            notes.add("部署方向缺失或无法识别，按向右处理");
            1
        }
    }
}

fn location(action: &Value) -> Option<(i64, i64)> {
    let point = &action["location"];
    Some((point[0].as_f64()? as i64, point[1].as_f64()? as i64))
}

struct Board<'a> {
    rows: i64,
    cols: i64,
    tiles: &'a Value,
    row_first: bool,
}

impl<'a> Board<'a> {
    fn new(
        stage: &'a Value,
        configured: &str,
        actions: &[Value],
        notes: &mut Notes,
    ) -> Result<Self> {
        let mut board = Self {
            rows: number(&stage["rows"], 0),
            cols: number(&stage["cols"], 0),
            tiles: &stage["tiles"],
            row_first: false,
        };
        ensure!(board.rows > 0 && board.cols > 0, "关卡缺少棋盘尺寸");
        board.row_first = match configured {
            "row-col" => true,
            "col-row" => false,
            _ => {
                let mut row_first = false;
                let mut col_first = false;
                for (a, b) in actions.iter().filter_map(location) {
                    row_first |= board.inside(a, b);
                    col_first |= board.inside(b, a);
                }
                if row_first && col_first {
                    notes.add("两种坐标顺序都能落入棋盘，采用 MAA 默认的列、行顺序");
                }
                row_first && !col_first
            }
        };
        Ok(board)
    }

    fn inside(&self, row: i64, col: i64) -> bool {
        (0..self.rows).contains(&row) && (0..self.cols).contains(&col)
    }

    fn allows(&self, row: i64, col: i64, position: &str) -> bool {
        let mask = match position {
            "MELEE" => 2,
            "RANGED" => 4,
            "ALL" => 6,
            _ => return false,
        };
        self.tiles[row as usize]
            .as_str()
            .and_then(|line| line.as_bytes().get(col as usize))
            .is_some_and(|tile| tile & mask != 0)
    }

    fn point(&self, action: &Value) -> Option<(i64, i64)> {
        let (a, b) = location(action)?;
        Some(if self.row_first { (a, b) } else { (b, a) })
    }
}

fn trigger(action: &Value) -> Value {
    let mut values = json!({});
    for (source, key) in [
        ("kills", "kills"),
        ("costs", "costs"),
        ("cooling", "cooling"),
        ("cost_changes", "costChanges"),
    ] {
        let n = number(&action[source], if source == "cooling" { -1 } else { 0 });
        if n > 0 || (source == "cooling" && n == 0) || (source == "cost_changes" && n < 0) {
            values[key] = json!(n);
        }
    }
    for (source, key) in [
        ("elapsed_time", "elapsedTime"),
        ("timeout", "timeout"),
        ("pre_delay", "preDelay"),
        ("post_delay", "postDelay"),
    ] {
        let ms = number(&action[source], -1);
        if ms > 0 || (source == "timeout" && ms == 0) {
            values[key] = json!(ms as f64 / 1000.);
        }
    }
    values
}

#[derive(Default)]
pub(super) struct Queue {
    pub ops: Vec<Value>,
    pub daemon: bool,
    row_first: bool,
    deployed: BTreeSet<String>,
    ignored: usize,
    skipped: usize,
}

impl Queue {
    pub fn build(
        plan: &Value,
        stage: &Value,
        coordinates: &str,
        team: &Team,
        notes: &mut Notes,
    ) -> Result<Self> {
        let all = list(&plan["actions"]);
        if all.len() > MAX_ACTIONS {
            notes.add(format!("动作数为 {}，仅解析前 {MAX_ACTIONS} 条", all.len()));
        }
        let actions = &all[..all.len().min(MAX_ACTIONS)];
        let board = Board::new(stage, coordinates, actions, notes)?;
        let mut queue = Self {
            row_first: board.row_first,
            ..Default::default()
        };
        for (i, action) in actions.iter().enumerate() {
            if let Err(error) = queue.push(action, &board, team, notes) {
                queue.skipped += 1;
                notes.add(format!("第 {} 条动作已跳过，{error}", i + 1));
            }
        }
        ensure!(!queue.deployed.is_empty(), "作业缺少可执行的部署动作");
        Ok(queue)
    }

    fn push(
        &mut self,
        action: &Value,
        board: &Board<'_>,
        team: &Team,
        notes: &mut Notes,
    ) -> Result<()> {
        ensure!(action.is_object(), "动作格式错误");
        let raw = text(&action["type"]);
        let kind = match normalized(raw).as_str() {
            "" | "deploy" | "部署" => "deploy",
            "skill" | "技能" => "skill",
            "retreat" | "撤退" => "retreat",
            "skillusage" | "技能用法" => "skillusage",
            "resetstopwatch" | "重置全局计时器" => "reset",
            "skilldaemon" | "摆完挂机" => {
                self.daemon = true;
                notes.add("摆完挂机按未指定用法的干员自动开技能处理");
                self.ignored += 1;
                return Ok(());
            }
            "movecamera" | "移动镜头" => {
                notes.add("移动镜头未换算，后续动作使用原坐标");
                self.ignored += 1;
                return Ok(());
            }
            "speedup" | "二倍速" | "2倍速" | "bullettime" | "子弹时间" | "output" | "打印" =>
            {
                self.ignored += 1;
                return Ok(());
            }
            "click" | "点击" | "swipe" | "滑动" | "setunitlocation" | "设置单位坐标" => {
                notes.add(format!("未模拟界面操作 {raw}"));
                self.ignored += 1;
                return Ok(());
            }
            _ => anyhow::bail!("无法识别动作 {raw}"),
        };
        let mut op = json!({"kind":kind, "time":0, "trigger":trigger(action)});
        if kind == "reset" {
            self.ops.push(op);
            return Ok(());
        }
        let name = text(&action["name"]);
        let target = team.member(name);
        if let Some(member) = target {
            op["charId"] = member["charId"].clone();
            op["uniqueId"] = member["charInstId"].clone();
        }
        let point = board.point(action);
        if kind != "skillusage" {
            if let Some((row, col)) = point {
                ensure!(board.inside(row, col), "位置 ({row},{col}) 超出棋盘");
                op["row"] = json!(row);
                op["col"] = json!(col);
            }
        }
        match kind {
            "deploy" => {
                let member = target.with_context(|| format!("未找到干员或编组「{name}」"))?;
                let (row, col) = point.context("部署缺少 location")?;
                ensure!(
                    board.allows(row, col, text(&member["position"])),
                    "地形不允许 {name} 部署在 ({row},{col})"
                );
                if !self.deployed.insert(text(&member["charId"]).to_owned()) {
                    notes.add(format!("{name} 有多次部署，按队列等候再部署"));
                }
                op["direction"] = json!(direction(&action["direction"], notes));
            }
            "skillusage" => {
                ensure!(
                    target.is_some() && action["skill_usage"].is_number(),
                    "技能用法缺少目标或 skill_usage"
                );
                op["skillUsage"] = json!(number(&action["skill_usage"], 0).clamp(0, 3));
                op["skillTimes"] = json!(number(&action["skill_times"], 1).max(1));
            }
            _ => ensure!(
                target.is_some() || point.is_some(),
                "技能或撤退缺少有效目标"
            ),
        }
        self.ops.push(op);
        Ok(())
    }

    pub fn describe(&self) -> String {
        let count = |key: &str| self.ops.iter().filter(|op| op["kind"] == key).count();
        let order = if self.row_first {
            "行、列"
        } else {
            "列、行"
        };
        format!("坐标顺序为{order}，部署 {} 次，技能 {} 次，撤退 {} 次，技能用法 {} 次，重置计时 {} 次，忽略 {} 条，跳过 {} 条",
            count("deploy"), count("skill"), count("retreat"), count("skillusage"), count("reset"), self.ignored, self.skipped)
    }
}
