mod number;
mod round;
mod season;

use super::*;
use number::NumberField;

#[derive(Clone, Copy, PartialEq)]
enum Draft {
    None,
    Number(&'static str),
    Swap(usize),
}

pub(super) struct Stronghold {
    round: round::RoundEditor,
    season: usize,
    draft: Draft,
    value: Entity<InputState>,
}

impl Stronghold {
    pub(super) fn new(data: &Value, w: &mut Window, cx: &mut Context<Console>) -> Self {
        Self {
            round: round::RoundEditor::new(w, cx),
            season: list(&data["seasons"])
                .iter()
                .position(|s| s["current"] == true)
                .unwrap_or_default(),
            draft: Draft::None,
            value: field("输入新值", w, cx),
        }
    }

    fn round_overview(
        &self,
        mut body: Div,
        round: &Value,
        writable: bool,
        p: Palette,
        cx: &Context<Console>,
    ) -> Div {
        let coin = NumberField::new("roundCoin", tr("回合金币"), 0, 255);
        body = body.child(coin.row(&round["coin"], self, writable, p, cx));
        if let Some(max) = round["maxHp"].as_i64() {
            let hp = NumberField::new("roundHp", tr("回合生命"), 1, max);
            body = body.child(hp.row(&round["hp"], self, writable, p, cx));
        }
        body.child(self.lineup(round, writable, p, cx))
    }

    fn lineup(&self, round: &Value, writable: bool, p: Palette, cx: &Context<Console>) -> Div {
        let units = list(&round["lineup"]);
        let mut body = col().gap(px(8.));
        let can_swap = writable && units.iter().any(|u| u["deployed"] == false);
        for (i, unit) in units.iter().enumerate() {
            let deployed = unit["deployed"] == true;
            let name = format!("{}  #{}", string(&unit["label"]), unit["id"]);
            let mut entry = row()
                .min_h(px(32.))
                .gap(px(10.))
                .child(label(if deployed { tr("在场") } else { tr("替补") }, 13., p.muted))
                .child(bold(name.clone(), 14., p.text).flex_1().truncate());
            if can_swap && deployed {
                let selected = self.draft == Draft::Swap(i);
                entry = entry.child(command(
                    ("swap-out", i),
                    "",
                    if selected {
                        tr("取消换下")
                    } else {
                        tr("选为换下")
                    },
                    selected,
                    p,
                    cx,
                    move |app, _, _| {
                        if let Some(view) = &mut app.players.stronghold {
                            view.draft = if selected {
                                Draft::None
                            } else {
                                Draft::Swap(i)
                            };
                        }
                    },
                ));
            } else if writable && let Draft::Swap(index) = self.draft {
                let out = &units[index];
                let (Some(from), Some(to)) = (out["id"].as_i64(), unit["id"].as_i64()) else {
                    continue;
                };
                let detail = tr_format!("换下 {}  #{from}\n换上 {name}", "Remove {}  #{from}\nAdd {name}", string(&out["label"]));
                entry = entry.child(command(
                    ("swap-in", i),
                    "",
                    tr("预览换上"),
                    true,
                    p,
                    cx,
                    move |app, _, _| app.preview_stronghold("roundSwap", from, to, &detail),
                ));
            }
            body = body.child(entry);
        }
        body
    }
}

impl Console {
    pub(super) fn stronghold(&self, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let data = &self.players.data;
        let Some(view) = &self.players.stronghold else {
            return empty(tr("请刷新卫戍协议存档"), p);
        };
        let seasons = list(&data["seasons"]);
        let Some(season) = seasons.get(view.season) else {
            return empty(tr("该玩家暂无卫戍协议赛季存档"), p);
        };
        let tabs = view.season_tabs(seasons, p, cx);
        let round = &data["roundEditor"];
        let has_editor = round.is_object()
            && round["activity"] == season["id"]
            && round["version"] == season["version"];
        let preparing = season["solo"]["phase"] == "preparation";
        let reason = season::edit_blocker(data, season, self.readonly(), has_editor);
        let writable = reason.is_none();
        let season_edit = writable && data["busy"] == false;
        let mut body = col().gap(px(10.)).child(tabs);
        if let Some(reason) = reason {
            body = body.child(label(reason, 13., p.muted));
        } else if has_editor {
            body = body.child(
                div()
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(if preparing {
                        tr("保存后将同步到游戏。若在游戏中进行了操作，请刷新后再编辑。")
                    } else {
                        tr("暂停期间可调整本回合，继续模拟时生效。")
                    }),
            );
        }

        if has_editor {
            let phase = if preparing { tr("整备中") } else { tr("已暂停") };
            body = body.child(bold(
                tr_format!(
                    "单人模拟 · 第 {} 回合{phase}　金币 {}　生命 {}/{}", "Solo · Round {}{phase}  Coins {}  HP {}/{}",
                    round["round"], round["coin"], round["hp"], round["maxHp"]
                ),
                15.,
                p.accent,
            ));
            if writable && round["editor"].is_object() {
                body = body.child(view.round.tabs(p, cx));
                if let Some(content) = view.round.render(&round["editor"], p, cx) {
                    return body.child(content);
                }
            }
            body = view.round_overview(body, round, writable, p, cx);
        } else {
            body = season::solo_summary(body, &season["solo"], season_edit, p);
        }
        view.season_records(body, season, season_edit, p, cx)
    }

    fn preview_stronghold(&mut self, key: &str, expected: i64, value: i64, detail: &str) {
        let Some(view) = &self.players.stronghold else {
            return;
        };
        let uid = self.players.uid().to_owned();
        let data = &self.players.data;
        let season = &data["seasons"][view.season];
        let mut payload = json!({
            "activity": season["id"], "version": season["version"],
            "field": key, "expected": expected, "value": value,
        });
        let mut preview = format!(
            "UID {uid}　{} / {}\n",
            string(&season["id"]),
            string(&season["version"]),
        );
        if key.starts_with("round") {
            let round = &data["roundEditor"];
            payload["roundRevision"] = round["revision"].clone();
            preview.push_str(&tr_format!("单人模拟 · 第 {} 回合\n", "Solo · Round {}\n", round["round"]));
        }
        preview.push_str(detail);
        let route = self.players.route("stronghold/save");
        self.confirm(
            tr("卫戍协议修改预览"),
            preview,
            tr("确认保存"),
            move |app, w, c| app.save_stronghold(uid, route, payload, w, c),
        );
    }

    fn save_stronghold(
        &mut self,
        uid: String,
        route: String,
        payload: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if uid != self.players.uid()
            || (payload.get("roundRevision").is_some()
                && payload["roundRevision"] != self.players.data["roundEditor"]["revision"])
        {
            return self.notice(tr("所选存档已变化，请重新预览"), true, cx);
        }
        self.run(
            tr("正在保存卫戍协议存档"),
            move |session| {
                let receipt = session.post(&route, &payload)?;
                ensure!(
                    receipt["uid"] == uid && receipt["saved"] == true,
                    tr("保存结果未确认，请刷新核对")
                );
                let sync = if payload.get("roundRevision").is_some() {
                    tr("本回合已保存，整备阶段将自动同步棋盘").to_owned()
                } else {
                    tr_format!("卫戍协议存档已保存，{}", "Stronghold Protocol saved. {}", tr(session.sync_save(&uid)))
                };
                Ok((receipt, sync))
            },
            |a, (receipt, sync), w, c| {
                let mut next = Stronghold::new(&receipt, w, c);
                if let Some(old) = a.players.stronghold.take()
                    && receipt["roundEditor"]["editor"].is_object()
                {
                    next.round = old.round;
                }
                a.players.data = receipt;
                a.players.stronghold = Some(next);
                a.notice(sync, false, c);
            },
            w,
            cx,
        );
    }
}
