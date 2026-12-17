//! The examples are drawn from this installation's validated settings. No game or save read.
use super::*;

fn access(id: &str) -> (&'static str, &'static str) {
    match id {
        "friend-login-time" => ("好友最近登录时间", "好友卡片文字"),
        "frame-rate" => ("帧率与垂直同步", "本次运行的显示设置"),
        "postprocess" => ("场景后处理参数", "当前场景泛光"),
        "maa" => (
            "任务、公招、编队、仓库",
            "按所选任务操作客户端，可能消耗理智或许可",
        ),
        "stronghold-helper" => ("回合、金币、生命、敌波", "看板、复制内容及可选训练记录"),
        "battle" => ("当前作战与已启用模块", "由下列子模块分别控制"),
        "enemy-hp" => ("当前敌人生命", "敌方原生血条文字"),
        "enemy-inspector" => ("选中目标的属性、路径", "目标标记和路线预览"),
        "battle-camera" => ("本场相机", "视角，退出时还原"),
        "battle-stats" => ("本场伤害、技能与治疗", "击杀区统计，不改结算"),
        "battle-buffs" => ("入场增益与词条", "击杀区文字"),
        "battle-timeline" => ("本机演习帧与画面", "演习检查点，回读会改变当前进度"),
        "battle-tools" => ("战斗状态、按键", "单人控制；逐帧仅演习"),
        "battle-truth" => ("作战事件与单位快照", "本地记录文件"),
        "battle-rng" => ("随机流与检查点", "修改需要暂停并单独允许"),
        "battle-training" => ("演练与单位状态", "已开启的训练选项可能改变作战结果"),
        "local-service" => ("当前服务与资源选项", "服务连接和本机身份，重启生效"),
        "unity-log" => ("游戏日志", "本机诊断记录"),
        "network-monitor" => ("网络诊断信息", "本机记录，原始内容可能含敏感数据"),
        _ => ("未声明", "未声明，请先核对来源"),
    }
}

pub(super) fn disclosure(view: &PluginView, row: &PluginRow, p: Palette) -> Div {
    let (reads, writes) = access(&row.id);
    let compatibility = view
        .schema_version
        .map(|v| format!("本机配置 v{v}"))
        .unwrap_or_else(|| "配置版本未知".to_owned());
    div()
        .min_w_0()
        .text_xs()
        .text_color(p.muted)
        .child(format!("{compatibility} · 读：{reads} · 写：{writes}"))
}

impl PluginRow {
    fn setting(&self, name: &str) -> Option<&Value> {
        self.fields.iter().find(|f| f.key == name).map(|f| &f.value)
    }

    fn number(&self, key: &str, fallback: i64) -> i64 {
        self.setting(key)
            .and_then(Value::as_i64)
            .unwrap_or(fallback)
    }

    fn option<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.setting(key)
            .and_then(Value::as_str)
            .unwrap_or(fallback)
    }
}

fn chip(p: Palette, title: &'static str) -> Div {
    div()
        .rounded_md()
        .bg(p.selected)
        .text_color(p.accent)
        .px_2()
        .py_1()
        .text_xs()
        .child(title)
}

fn anchored(p: Palette, native: Div, label: Div, side: &str) -> Div {
    let root = div().min_w_0().flex().flex_wrap().gap_1();
    match side {
        "left" | "left-middle" => root.items_center().child(label).child(native),
        "right" | "right-middle" => root.items_center().child(native).child(label),
        "left-top" => root.flex_col().items_start().child(label).child(native),
        "right-top" => root.flex_col().items_end().child(label).child(native),
        "right-below" => root.flex_col().items_end().child(native).child(label),
        _ => root.flex_col().items_start().child(native).child(label),
    }
}

pub(super) fn sample(view: &PluginView, row: &PluginRow, p: Palette) -> Option<Div> {
    let example = match row.id.as_str() {
        "battle-stats" => {
            let font = row.number("fontSize", 18).clamp(14, 24) as f32;
            let leading = match row.option("density", "normal") {
                "compact" => 2.,
                "relaxed" => 8.,
                _ => 4.,
            };
            let align = row.option("align", "left");
            let annotation = div()
                .min_w_0()
                .flex()
                .flex_col()
                .when(align == "left", |d| d.items_start())
                .when(align == "center", |d| d.items_center())
                .when(align == "right", |d| d.items_end())
                .border_t_1()
                .border_color(p.good)
                .child(
                    div()
                        .text_size(px(font))
                        .line_height(px(font + leading))
                        .child("总伤 2.6k / 总治疗 420"),
                )
                .child(
                    div()
                        .text_size(px(font - 2.))
                        .line_height(px(font + leading))
                        .text_color(p.muted)
                        .child("DPS 80 · HPS 12"),
                );
            anchored(
                p,
                chip(p, "击杀  8 / 32"),
                annotation,
                row.option("position", "left-below"),
            )
        }
        "enemy-hp" | "enemy-inspector" => {
            let font = view
                .rows
                .iter()
                .find(|r| r.id == "enemy-hp")
                .map_or(16, |r| r.number("fontSize", 16))
                .clamp(12, 28) as f32;
            let hp = div()
                .border_b_1()
                .border_color(p.danger)
                .text_size(px(font))
                .child("800 / 1200");
            if row.id == "enemy-inspector" {
                anchored(
                    p,
                    hp,
                    chip(p, "攻击 290 · 防御 80"),
                    row.option("position", "right-top"),
                )
            } else {
                hp
            }
        }
        "maa" => {
            let count = row.number("maxRows", 3).clamp(1, 4);
            let candidates = row
                .setting("showCandidates")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut sample = div()
                .flex()
                .flex_col()
                .gap_1()
                .text_size(px(row.number("fontSize", 18).clamp(12, 22) as f32));
            for i in 1..=count {
                sample = sample.child(format!(
                    "推荐组合 {i}{}",
                    if candidates { " · 候选干员" } else { "" }
                ));
            }
            sample
        }
        _ => return None,
    };
    Some(
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(p.surface)
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("布局预览 · 示例数据，空间不足时避让原按钮"),
            )
            .child(example),
    )
}
