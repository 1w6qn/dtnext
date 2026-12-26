use super::*;

impl Desktop {
    pub(super) fn client_details(&self) -> Div {
        let mut body = dialog_body();
        for key in [
            "bridgeCompatibility",
            "versionMessage",
            "resourceVersionMessage",
            "pluginMessage",
        ] {
            if let Some(text) = self.client[key].as_str() {
                body = body.child(text.to_owned());
            }
        }
        let artifact = &self.client["bridgeArtifact"];
        body = body.child(if artifact["bridgeReady"] != true {
            "未找到用于比对的本地 DLL，无法检查更新。"
        } else if self.client["bridgeStatus"] == "clean" {
            if artifact["proxyReady"] == true {
                "本地安装文件已就绪。"
            } else {
                "安装文件缺少代理加载器。"
            }
        } else if self.client["bridgeStatus"] != "registered" {
            "请先核对现有安装，再检查更新。"
        } else if artifact["updateAvailable"] == true {
            "本地构建与已安装的 DLL 不同，尚未替换。"
        } else {
            "已安装的 DLL 与本地构建一致。"
        });
        if self.client["pluginToolIssue"].is_null() {
            body = body.child("插件配置工具可用。");
        }

        body
    }

    pub(super) fn plugin_summary(&self) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        if let Some(items) = self.client["configuredPlugins"].as_array() {
            for item in items {
                let state = match item["enabled"].as_bool() {
                    Some(true) => "已启用",
                    Some(false) => "已停用",
                    None => "使用默认值",
                };
                body = body.child(
                    row()
                        .justify_between()
                        .h(px(32.))
                        .flex_shrink_0()
                        .child(
                            label(
                                item["label"].as_str().unwrap_or_default().to_owned(),
                                16.,
                                p.text,
                            )
                            .truncate(),
                        )
                        .child(label(state, 14., p.muted)),
                );
            }
        } else if let Some(error) = self.client["pluginMessage"].as_str() {
            body = body.child(error.to_owned());
        }

        body
    }

    pub(super) fn plugin_editor(&self, info: &Value, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        if let Some(rows) = info["rows"].as_array() {
            for (i, item) in rows.iter().enumerate() {
                let Some(field) = item["fields"]
                    .as_array()
                    .and_then(|fields| fields.iter().find(|f| f["key"] == "enabled"))
                else {
                    continue;
                };
                let on = field["value"] == true;
                let id = item["id"].as_str().unwrap_or_default().to_owned();
                let revision = info["revision"].as_str().unwrap_or_default().to_owned();
                let item_row = row().justify_between().h(px(38.)).child(label(
                    item["label"].as_str().unwrap_or(&id).to_owned(),
                    16.,
                    p.text,
                ));
                body = if item["explanation"] == "" && info["running"] != true {
                    body.child(click(
                        ("plugin", i),
                        item_row.child(toggle(on, p)),
                        cx,
                        move |a, w, c| a.plugins(Some((id.clone(), !on, revision.clone())), w, c),
                    ))
                } else {
                    body.child(item_row.child(label(
                        if on {
                            "已启用 · 只读"
                        } else {
                            "已停用 · 只读"
                        },
                        14.,
                        p.muted,
                    )))
                };
            }
        }

        body
    }

    pub(super) fn component_notice(
        &self,
        mut content: Div,
        submit: &mut Option<&'static str>,
    ) -> Div {
        let p = self.theme.palette();
        let artifact = &self.client["bridgeArtifact"];
        let issue = self.client["pluginToolIssue"].as_str();
        if let Some(message) = issue {
            content = content.child(div().text_color(p.warning).child(message.to_owned()));
        }
        if issue.is_some()
            || artifact["bridgeReady"] != true
            || (self.client["bridgeStatus"] == "clean" && artifact["proxyReady"] != true)
        {
            if self.client["canBuildBridge"] == true {
                content = content.child(
                    div()
                        .text_color(p.muted)
                        .child("构建只生成本地工具和安装文件，不会改动游戏目录。"),
                );
                *submit = Some("构建本地组件");
            } else {
                content = content.child("请从完整桌面包中恢复缺少的组件。");
            }
        }

        content
    }
}
