use super::*;

impl Desktop {
    pub(super) fn client_details(&self) -> Div {
        let mut body = dialog_body();
        if let Some(message) = self.client.bridge_compatibility() {
            body = body.child(message);
        }
        for text in [
            &self.client.version_message,
            &self.client.resource_version_message,
            &self.client.plugin_message,
        ]
        .into_iter()
        .flatten()
        {
            body = body.child(tr(text).to_owned());
        }
        body = body.child(match self.client.bridge_files() {
            BridgeFiles::Missing => tr("未找到用于比对的本地 DLL，无法检查更新。"),
            BridgeFiles::MissingProxy => tr("安装文件缺少代理加载器。"),
            BridgeFiles::Installable => tr("本地安装文件已就绪。"),
            BridgeFiles::Unverified => tr("请先核对现有安装，再检查更新。"),
            BridgeFiles::UpdateAvailable => tr("本地构建与已安装的 DLL 不同，尚未替换。"),
            BridgeFiles::Current => tr("已安装的 DLL 与本地构建一致。"),
        });
        if self.client.plugin_tool_issue.is_none() {
            body = body.child(tr("插件配置工具可用。"));
        }

        body
    }

    pub(super) fn plugin_summary(&self) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        if let Some(items) = &self.client.configured_plugins {
            for item in items {
                let state = match item.enabled() {
                    Some(true) => tr("已启用"),
                    Some(false) => tr("已停用"),
                    None => tr("使用默认值"),
                };
                body = body.child(
                    row()
                        .justify_between()
                        .h(px(32.))
                        .flex_shrink_0()
                        .child(label(item.label.clone(), 16., p.text).truncate())
                        .child(label(state, 14., p.muted)),
                );
            }
        } else if let Some(error) = self.client.plugin_message.as_deref() {
            body = body.child(tr(error).to_owned());
        }

        body
    }

    pub(super) fn plugin_editor(&self, info: &Plugins, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        for (i, (name, on, change)) in info.switches().enumerate() {
            let item =
                row()
                    .justify_between()
                    .h(px(38.))
                    .child(label(name.to_owned(), 16., p.text));
            body = if let Some(change) = change {
                body.child(click(
                    ("plugin", i),
                    item.child(toggle(on, p)),
                    cx,
                    move |a, w, c| a.plugins(Some(change.clone()), w, c),
                ))
            } else {
                let state = if on {
                    tr("已启用 · 只读")
                } else {
                    tr("已停用 · 只读")
                };
                body.child(item.child(label(state, 14., p.muted)))
            };
        }
        body
    }

    pub(super) fn component_notice(
        &self,
        mut content: Div,
        submit: &mut Option<&'static str>,
    ) -> Div {
        let p = self.theme.palette();
        if let Some(message) = &self.client.plugin_tool_issue {
            content = content.child(div().text_color(p.warning).child(tr(message).to_owned()));
        }
        if self.client.plugin_tool_issue.is_some()
            || matches!(
                self.client.bridge_files(),
                BridgeFiles::Missing | BridgeFiles::MissingProxy
            )
        {
            if self.client.can_build_bridge {
                content = content.child(
                    div()
                        .text_color(p.muted)
                        .child(tr("构建只生成本地工具和安装文件，不会改动游戏目录。")),
                );
                *submit = Some(tr("构建本地组件"));
            } else {
                content = content.child(tr("请从完整桌面包中恢复缺少的组件。"));
            }
        }

        content
    }
}
