//! 配方、材料来源、可用设施均从当前资源与已提交快照读取。只计算，不提交。
use super::*;
use serde_json::json;

#[derive(Default)]
pub(super) struct Selection {
    recipe: usize,
    factory: usize,
    trade: usize,
    reserve: usize,
    goal: usize,
    wallet: usize,
    accelerate: usize,
}

const FLOORS: [i64; 4] = [75, 50, 25, 0];
const QUOTAS: [i64; 4] = [1, 20, 100, 600];
const COSTS: [i64; 4] = [0, 1000, 5000, 10000];

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn names(v: &Value) -> Vec<String> {
    array(v).iter().map(label).collect()
}

fn ingredients(item: &Value) -> String {
    array(&item["materials"])
        .iter()
        .map(|m| format!("{} × {}", label(&m["name"]), label(&m["perBatch"])))
        .collect::<Vec<_>>()
        .join("、")
}

fn pick<'a>(list: &'a Value, index: usize) -> Result<&'a Value> {
    array(list)
        .get(index)
        .context("当前存档没有可用的配方或设施，请刷新")
}

fn floor(stock: i64, percent: i64) -> i64 {
    ((i128::from(stock.max(0)) * i128::from(percent) + 99) / 100) as i64
}

impl Selection {
    pub(super) fn apply(&self, plan: &Daily, config: &mut Value) -> Result<()> {
        let catalog = &plan.report["orundumCatalog"];
        let recipe = pick(&catalog["recipes"], self.recipe)?;
        let factory = pick(&catalog["factories"], self.factory)?
            .as_str()
            .context("制造站不存在")?;
        let trade = pick(&catalog["trades"], self.trade)?
            .as_str()
            .context("贸易站不存在")?;
        anyhow::ensure!(
            config["room_production"].get(factory).is_none()
                && !array(&config["daily"]["fixed_trades"])
                    .iter()
                    .any(|v| v == trade),
            "该站已锁定，请另选房间或返回解除锁定"
        );
        config["orundum"] = json!({
            "min":QUOTAS[self.goal], "manufacture_slot":factory, "trade_slot":trade,
            "formula":recipe["formula"], "accelerate_orders": self.accelerate != 0,
        });
        config["min_lmd"] = json!(-COSTS[self.wallet]);
        config["daily"]["compare_regular"] = true.into();
        for material in array(&recipe["materials"]) {
            let id = material["id"].as_str().context("材料缺少编号")?;
            let initial = material["opening"].as_i64().context("材料缺少库存")?;
            config["daily"]["material_floor"][id] = json!(floor(initial, FLOORS[self.reserve]));
        }
        Ok(())
    }
}

pub(super) fn costs(report: &Value) -> Vec<String> {
    let plan = &report["configuration"]["orundum"];
    if !plan.is_object() {
        return Vec::new();
    }
    let catalog = &report["orundumCatalog"];
    let mut lines = Vec::new();
    let comparison = &report["regularPlan"];
    if comparison["verified"] == true {
        let delta = &comparison["change"];
        lines.push(format!(
            "相对同档常规优化：龙门币 {:+}、经验 {:+}、合成玉 {:+}",
            delta["netLmd"].as_i64().unwrap_or_default(),
            delta["netExp"].as_i64().unwrap_or_default(),
            delta["netOrundum"].as_i64().unwrap_or_default()
        ));
    } else {
        lines.push("没有同条件的常规优化结果，不推断机会成本。".into());
    }
    if let Some(recipe) = array(&catalog["recipes"])
        .iter()
        .find(|r| r["formula"] == plan["formula"])
    {
        for item in array(&recipe["materials"]) {
            lines.push(format!(
                "{}：仓库 {} → {}，消耗 {}，保留线 {}",
                label(&item["name"]),
                label(&item["opening"]),
                label(&item["closing"]),
                label(&item["spent"]),
                label(&item["reserved"])
            ));
        }
    }
    lines.push(format!(
        "源石碎片 {} → {} · 已付费的在产批次不会重复扣料。",
        label(&catalog["openingShards"]),
        label(&catalog["closingShards"])
    ));
    lines
}

fn select(
    cx: &mut Context<Desktop>,
    name: &'static str,
    values: Vec<String>,
    index: usize,
    enabled: bool,
    set: fn(&mut Selection, usize),
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(name)
        .children(values.into_iter().enumerate().map(|(i, text)| {
            let control = Button::new((name, i)).label(text).disabled(!enabled);
            let control = if index == i {
                control.primary()
            } else {
                control
            };
            control.on_click(cx.listener(move |this, _, _, cx| {
                if !this.tasks.busy() {
                    set(&mut this.planner.jade, i);
                    cx.notify();
                }
            }))
        }))
}

impl Desktop {
    pub(super) fn render_orundum(&self, plan: &Daily, cx: &mut Context<Self>) -> Div {
        let catalog = &plan.report["orundumCatalog"];
        let selected = &self.planner.jade;
        let enabled = !self.tasks.busy();
        let mut page = card(
            cx,
            "搓玉成本",
            "按已解锁配方与实际库存计算。对照组保持相同时段、锁定和无人机额度，不设置搓玉目标。",
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    button("jade-return", "返回班次", false, enabled).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.planner.panel = 0;
                            cx.notify();
                        },
                    )),
                )
                .child(format!(
                    "现有源石碎片 {} · 龙门币 {}",
                    label(&catalog["openingShards"]),
                    label(&catalog["openingLmd"])
                )),
        );
        let choices = array(&catalog["recipes"]);
        let Some(recipe) = choices.get(selected.recipe).or_else(|| choices.first()) else {
            return page.child("没有可用的源石碎片配方，请先在游戏中解锁相应生产。");
        };
        if array(&catalog["trades"]).is_empty() || array(&catalog["factories"]).is_empty() {
            return page.child("需要已建成的制造站，以及已解锁「开采协力」的贸易站。");
        }
        page = page
            .child(select(
                cx,
                "制造站",
                names(&catalog["factories"]),
                selected.factory,
                enabled,
                |s, i| s.factory = i,
            ))
            .child(select(
                cx,
                "贸易站",
                names(&catalog["trades"]),
                selected.trade,
                enabled,
                |s, i| s.trade = i,
            ))
            .child(select(
                cx,
                "每批原料",
                choices.iter().map(ingredients).collect(),
                selected.recipe,
                enabled,
                |s, i| s.recipe = i,
            ))
            .child(div().text_sm().child(format!(
                "另耗 {} 龙门币 → {} 源石碎片，贸易交单后才计为合成玉。",
                label(&recipe["lmdPerBatch"]),
                label(&recipe["partsPerBatch"])
            )))
            .child(select(
                cx,
                "仓库至少保留",
                FLOORS.iter().map(|n| format!("{n}%")).collect(),
                selected.reserve,
                enabled,
                |s, i| s.reserve = i,
            ));
        for material in array(&recipe["materials"]) {
            let title = label(&material["name"]);
            let stock = material["opening"].as_i64().unwrap_or_default();
            let reserved = floor(stock, FLOORS[selected.reserve]);
            let stages = names(&material["stageCodes"]);
            let sources = if stages.is_empty() {
                "未收录掉落关卡，不计新增来源".to_string()
            } else {
                format!("掉落参考 {}（不计未来掉落）", stages.join("、"))
            };
            page = page.child(div().text_sm().child(format!(
                "{title}：现库存 {stock}，至少留 {reserved}，本次最多用 {}。{sources}。",
                stock.saturating_sub(reserved)
            )));
        }
        if let Ok(factory) = pick(&catalog["factories"], selected.factory)
            && let Some(prepaid) = factory
                .as_str()
                .and_then(|id| catalog["prepaidBatches"].get(id))
                .and_then(Value::as_i64)
        {
            page = page.child(format!("该制造站另有 {prepaid} 批已预付。"));
        }
        page.child(select(
            cx,
            "新增合成玉",
            vec![
                "至少一单".into(),
                "≥ 20".into(),
                "≥ 100".into(),
                "≥ 600".into(),
            ],
            selected.goal,
            enabled,
            |s, i| s.goal = i,
        ))
        .child(select(
            cx,
            "最大净亏（龙门币）",
            COSTS.iter().map(i64::to_string).collect(),
            selected.wallet,
            enabled,
            |s, i| s.wallet = i,
        ))
        .child(select(
            cx,
            "可用无人机",
            vec!["不加速玉单".into(), "按已有额度加速".into()],
            selected.accelerate,
            enabled,
            |s, i| s.accelerate = i,
        ))
        .child(div().flex().child(
            button("jade-run", "计算两种方案", true, enabled).on_click(cx.listener(
                |this, _, _, cx| {
                    if this.tasks.busy() {
                        return;
                    }
                    this.planner.quote = true;
                    this.run(Tool::Plan, cx);
                    this.planner.quote = false;
                },
            )),
        ))
    }
}
