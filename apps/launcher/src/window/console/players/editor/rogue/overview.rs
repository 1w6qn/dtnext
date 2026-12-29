use super::*;

pub(in crate::window::console::players) fn render(players: &Players, p: Palette, cx: &Context<Console>) -> Div {
    let value = &players.data["value"];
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
                    format!("{state}  ·  {}", theme_name(active)),
                    15.,
                    p.accent,
                ))
                .child(metrics),
        );
        let catalog = &players.data["runCatalog"]["route"];
        view = view.child(players.rogue_map.render(current, catalog, p, cx).0);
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
                    theme_name(id).to_owned(),
                    number(&data["bp"]["point"]),
                    number(&data["buff"]["pointOwned"]),
                    number(&data["bank"]["current"]),
                    p.text,
                )
            })),
    )
}
