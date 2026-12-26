use super::*;

impl Desktop {
    pub(super) fn acquire_dialog(&self, schemas: Option<&Path>, cx: &Context<Self>) -> Modal {
        let p = self.theme.palette();
        let mut submit = None;
        let info = &self.client;
        let source = |title: &'static str, path: String, kind| {
            click(
                title,
                row()
                    .justify_between()
                    .gap(px(10.))
                    .p(px(12.))
                    .rounded(px(9.))
                    .bg(p.surface)
                    .child(
                        col()
                            .min_w_0()
                            .gap(px(4.))
                            .child(bold(title, 16., p.text))
                            .child(label(path, 14., p.muted).truncate()),
                    )
                    .child(icon("folder", 21., p.accent)),
                cx,
                move |a, w, c| a.pick(kind, w, c),
            )
        };
        let mut body = dialog_body().child(source(
            "游戏安装目录",
            info["path"]
                .as_str()
                .unwrap_or("选择本机国服 PC 客户端")
                .to_owned(),
            Pick::Client,
        ));
        if let (Some(client), Some(version)) =
            (info["version"].as_str(), info["resourceVersion"].as_str())
        {
            body = body
                .child(label(
                    format!("Windows {client}  ·  {version}"),
                    14.,
                    p.accent,
                ))
                .child(source(
                    "客户端表结构",
                    schemas
                        .map(path_text)
                        .unwrap_or_else(|| "选择包含 gacha_table.json 的目录".into()),
                    Pick::Schemas,
                ));
            if schemas.is_some() {
                body = body
                    .child("从本机游戏文件离线生成资源包，校验通过后自动选用。游戏目录保持不变。");
                submit = Some("获取并使用");
            } else {
                body = body.child(
                    "首次获取需要与客户端版本匹配的表结构。也可以将表结构放入 data/schemas。",
                );
            }
        } else if info["resourceToolsMissing"] == true && self.repo.join("Cargo.toml").is_file() {
            body = body
                .child("缺少 data-package，需要先构建本地服务和工具。")
                .child(click(
                    "build-tools",
                    secondary("box", "构建本地工具", p),
                    cx,
                    |a, w, c| {
                        a.run(
                            "正在离线构建本地服务和工具…",
                            |repo| {
                                job(repo, "maintenance", &["-Kind", "tools"])?;
                                tasks::inspect(repo)
                            },
                            |app, info, _, _| app.client = info,
                            w,
                            c,
                        )
                    },
                ));
        } else {
            body = body.child(
                info["versionMessage"]
                    .as_str()
                    .or_else(|| info["resourceVersionMessage"].as_str())
                    .or_else(|| info["message"].as_str())
                    .unwrap_or("请先选择游戏安装目录。")
                    .to_owned(),
            );
        }

        Modal {
            title: "从本机客户端获取资源包",
            body,
            submit,
        }
    }

    pub(super) fn release_dialog(&self, r: &library::Release, cx: &Context<Self>) -> Modal {
        let p = self.theme.palette();
        let dir = self.library.root.join("releases").join(&r.id);
        let body = dialog_body()
            .child(format!("资源日期    {}", resource_date(&r.version)))
            .child(format!("客户端    {}", r.client))
            .child(click(
                "release-path",
                secondary("folder", "打开版本目录", p),
                cx,
                move |_, _, c| c.open_with_system(Path::new(&path_text(&dir))),
            ));

        Modal::new("版本详情", body).submit("校验资源")
    }

    pub(super) fn stop_dialog(&self, s: &Service, restart: bool, target: Option<&str>) -> Modal {
        let body = dialog_body().child(format!(
            "将断开本地服务 127.0.0.1:{} 的连接并保存进度。",
            s.game
        ));

        let title = "确认操作";
        if !restart {
            return Modal::new(title, body).submit("停止服务");
        }
        let target = target.unwrap_or(&s.release);
        if target == s.release {
            return Modal::new(title, body.child("保持当前资源，不切换其他版本。"))
                .submit("重启服务");
        }
        let date = |id: &str| {
            self.library
                .releases
                .iter()
                .find(|r| r.id == id)
                .map(|r| resource_date(&r.version))
        };
        let body = body.child(match (date(&s.release), date(target)) {
            (Some(old), Some(new)) if old != new => {
                format!("资源 {} → {}；同一存档重启。", old, new)
            }
            _ => "应用所选资源；同一存档重启。".into(),
        });

        Modal::new(title, body).submit("应用资源并重启")
    }
}
