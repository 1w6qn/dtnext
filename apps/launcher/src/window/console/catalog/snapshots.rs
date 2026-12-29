use super::*;
use regex::Regex;
use std::io::Read;

const CAPABILITIES: [(&str, &str); 4] = [
    ("luaPlugins", "Lua 插件"),
    ("touchOverlay", "触屏浮层"),
    ("keyboardShortcuts", "键盘快捷键"),
    ("maaOnlineImport", "MAA 在线导入"),
];

const MAX_SIZE: u64 = 1024 * 1024;

pub(super) struct Preview {
    read_at: String,
    reports: Vec<Report>,
    hints: Vec<SnapshotText>,
}

#[derive(PartialEq, Eq)]
enum Source {
    Info([Option<bool>; 4]),
    Plugins,
    Desktop,
}

struct Report {
    source: Source,
    platform: String,
    version: Option<String>,
    fields: Vec<(&'static str, SnapshotText)>,
}

enum SnapshotText {
    Field(String),
    Duration(u64),
    Comparison(usize, Vec<(&'static str, &'static str)>),
}

impl SnapshotText {
    fn render(&self) -> String {
        match self {
            Self::Field(text) => tr(text).to_owned(),
            Self::Duration(seconds) => uptime(*seconds),
            Self::Comparison(compared, differences) => {
                let summary = if differences.is_empty() {
                    tr("所报支持情况相同").to_owned()
                } else {
                    differences
                        .iter()
                        .map(|(name, os)| {
                            let name = tr(name);
                            tr_format!("{name}仅 {} 报告支持", "{name} supported only on {}", os)
                        })
                        .collect::<Vec<_>>()
                        .join(tr("，"))
                };
                tr_format!(
                    "{compared} 项能力可对照，{summary}。",
                    "Compared {compared} capabilities. {summary}."
                )
            }
        }
    }
}

impl Console {
    fn choose_snapshots(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("选择客户端桥 JSON 快照").into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(result) = request.await else { return };
            let _ = this.update_in(cx, |app, w, cx| {
                let paths = match result {
                    Ok(Some(paths)) if !paths.is_empty() => paths,
                    Err(e) => return app.notice(error_text(&e), true, cx),
                    _ => return,
                };
                app.catalog.snapshots = None;
                app.task(
                    tr("正在读取本地快照…"),
                    move || Preview::read(paths),
                    |app, preview, _, _| app.catalog.snapshots = Some(preview),
                    w,
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn snapshot_panel(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let preview = self.catalog.snapshots.as_ref();
        let mut body = col()
            .gap(px(10.))
            .p(px(17.))
            .text_size(px(14.))
            .text_color(p.muted)
            .child(
                row()
                    .gap(px(8.))
                    .child(command(
                        "import-snapshots",
                        "folder",
                        tr("导入快照"),
                        true,
                        p,
                        cx,
                        Self::choose_snapshots,
                    ))
                    .when(preview.is_some(), |d| {
                        d.child(command(
                            "clear-snapshots",
                            "x",
                            tr("清除"),
                            false,
                            p,
                            cx,
                            |app, _, _| app.catalog.snapshots = None,
                        ))
                    }),
            )
            .child(tr(
                "仅在本机读取 info、plugins 或 client-inspect JSON。最多 4 份，每份不超过 1 MiB。",
            ));
        if let Some(preview) = preview {
            body = body
                .child(tr_format!(
                    "{} 读取 {} 份快照 · 本地时间",
                    "{} local time · Read {} snapshots",
                    preview.read_at,
                    preview.reports.len()
                ))
                .children(
                    preview
                        .hints
                        .iter()
                        .map(|hint| div().text_color(p.accent).child(hint.render())),
                );
            for reports in preview.reports.chunks(if compact { 1 } else { 2 }) {
                body = body.child(
                    row()
                        .gap(px(12.))
                        .items_start()
                        .children(reports.iter().map(|report| {
                            let title = match report.source {
                                Source::Info(_) => tr_format!(
                                    "桥运行状态 · {}",
                                    "Bridge status · {}",
                                    tr(&report.platform)
                                ),
                                Source::Plugins => tr("已加载插件 · plugins").into(),
                                Source::Desktop => tr("桌面检测 · client-inspect").into(),
                            };
                            let rows = report
                                .fields
                                .iter()
                                .map(|(key, value)| (tr(key).to_owned(), value.render()));
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(card(title, p).child(pairs(rows, p)))
                        })),
                );
            }
        }
        card(tr("客户端桥 · 离线快照"), p).child(body)
    }
}

impl Preview {
    fn read(paths: Vec<PathBuf>) -> Result<Self> {
        ensure!(paths.len() <= 4, tr("一次最多选择 4 份快照"));
        let read_at = Local::now();
        let mut reports = Vec::new();
        for path in paths {
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .context(tr("无法打开快照"))?
                .take(MAX_SIZE + 1)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 <= MAX_SIZE, tr("每份快照不能超过 1 MiB"));
            let file: Value =
                serde_json::from_slice(&bytes).context(tr("快照必须为有效的 UTF-8 JSON"))?;
            let data = match file.get("ok") {
                Some(Value::Bool(true)) => &file["data"],
                None => &file,
                _ => anyhow::bail!(tr("请选择成功返回的 JSON 快照")),
            };
            reports.push(Report::parse(data, read_at.timestamp_millis()).context(tr(
                "无法识别快照，请选择 info、plugins 或 client-inspect JSON",
            ))?);
        }
        reports.sort_by_key(|r| match r.source {
            Source::Info(_) => 0,
            Source::Plugins => 1,
            Source::Desktop => 2,
        });
        let hints = compare(&reports)?;
        Ok(Self {
            read_at: read_at.format("%Y-%m-%d %H:%M:%S").to_string(),
            reports,
            hints,
        })
    }
}

fn sample_fields(data: &Value, read_at: i64) -> Vec<(&'static str, SnapshotText)> {
    use SnapshotText::{Duration, Field};
    let ms = &data["sampledAtMs"];
    let Some(sample) = ms
        .as_i64()
        .filter(|n| *n > 0)
        .and_then(DateTime::from_timestamp_millis)
    else {
        return vec![(
            "采样时间",
            Field(
                if ms.is_null() {
                    "未记录，时效未知"
                } else {
                    "时间无效，时效未知"
                }
                .into(),
            ),
        )];
    };
    let age = read_at - sample.timestamp_millis();
    vec![
        (
            "采样时间",
            Field(
                sample
                    .with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string(),
            ),
        ),
        (
            "读取时距采样",
            if age < 0 {
                Field("采样晚于读取，请核对时钟".into())
            } else {
                Duration(age as u64 / 1000)
            },
        ),
    ]
}

impl Report {
    fn parse(data: &Value, read_at: i64) -> Option<Self> {
        use SnapshotText::{Duration, Field};
        let caps = &data["capabilities"];
        let mut fields = sample_fields(data, read_at);
        let mut version = None;
        let mut platform = String::new();
        let source = if let Some(ready) = data["domainReady"].as_bool() {
            let features = CAPABILITIES.map(|(key, _)| caps[key].as_bool());
            let arch = match caps["architecture"].as_str() {
                Some(name @ ("x86" | "x86_64" | "aarch64" | "arm")) => name,
                _ => "未知",
            };
            caps["platform"].as_str()?;
            fields.extend([
                ("架构", Field(arch.into())),
                (
                    "运行域",
                    Field(if ready { "已就绪" } else { "未就绪" }.into()),
                ),
                ("API 数量", Field(data["apiCount"].as_u64()?.to_string())),
                ("累计请求", Field(data["requests"].as_u64()?.to_string())),
                ("运行时间", Duration(data["uptimeMs"].as_u64()? / 1000)),
            ]);
            for ((_, label), feature) in CAPABILITIES.into_iter().zip(features) {
                fields.push((
                    label,
                    Field(
                        match feature {
                            Some(true) => "支持",
                            Some(false) => "不支持",
                            None => "未知",
                        }
                        .into(),
                    ),
                ));
            }
            Source::Info(features)
        } else if let Some(plugins) = data["plugins"].as_array() {
            if data["count"].as_u64()? != plugins.len() as u64 {
                return None;
            }
            let mut builtin = 0;
            for plugin in plugins {
                plugin["name"].as_str()?;
                match plugin["kind"].as_str()? {
                    "builtin" => builtin += 1,
                    "dynamic" => {}
                    _ => return None,
                }
            }
            fields.extend([
                ("已加载", Field(plugins.len().to_string())),
                (
                    "内置 / 动态",
                    Field(format!("{builtin} / {}", plugins.len() - builtin)),
                ),
                (
                    "事件容量",
                    Field(data["eventCapacity"].as_u64()?.to_string()),
                ),
            ]);
            Source::Plugins
        } else {
            if data["found"] != true {
                return None;
            }
            let status = match data["bridgeStatus"].as_str()? {
                "clean" => "原版客户端",
                "registered" => "已校验",
                "unverified" => "校验未通过",
                _ => return None,
            };
            let configured = match data.get("configuredPlugins")? {
                Value::Null => "未读取".to_owned(),
                Value::Array(plugins) if plugins.iter().all(|p| p["id"].is_string()) => {
                    plugins.len().to_string()
                }
                _ => return None,
            };
            let valid = Regex::new(r"^[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5}$").unwrap();
            fields.extend([
                ("桥安装", Field(status.into())),
                (
                    "客户端版本",
                    Field(
                        data["version"]
                            .as_str()
                            .filter(|v| valid.is_match(v))
                            .unwrap_or("未识别")
                            .into(),
                    ),
                ),
                (
                    "客户端进程",
                    Field(
                        if data["running"].as_bool()? {
                            "运行中"
                        } else {
                            "未运行"
                        }
                        .into(),
                    ),
                ),
                ("插件配置项", Field(configured)),
            ]);
            Source::Desktop
        };
        if source != Source::Desktop {
            let os = if source == Source::Plugins {
                data
            } else {
                caps
            };
            platform = match os["platform"].as_str() {
                Some(name @ ("windows" | "android" | "linux" | "macos")) => name,
                _ => "未知",
            }
            .to_owned();
            let valid=Regex::new(r"^[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}(?:-[0-9A-Za-z.-]{1,24})?(?:\+[0-9A-Za-z.-]{1,24})?$").unwrap();
            version = data["bridgeVersion"]
                .as_str()
                .filter(|v| valid.is_match(v))
                .map(str::to_owned);
            fields.insert(0, ("平台", Field(platform.clone())));
            fields.insert(
                1,
                (
                    "桥包版本",
                    Field(version.clone().unwrap_or_else(|| "未知".into())),
                ),
            );
        }
        Some(Self {
            source,
            version,
            platform,
            fields,
        })
    }
}

fn compare(reports: &[Report]) -> Result<Vec<SnapshotText>> {
    use SnapshotText::{Comparison, Field};
    let mut hints = Vec::new();
    for source in [Source::Plugins, Source::Desktop] {
        ensure!(
            reports.iter().filter(|r| r.source == source).count() <= 1,
            tr("plugins 和 client-inspect 各限一份快照")
        );
    }
    let infos: Vec<_> = reports
        .iter()
        .filter_map(|report| match report.source {
            Source::Info(features) => Some((report.platform.as_str(), features)),
            _ => None,
        })
        .collect();
    if infos.len() > 1 {
        let find = |name: &str| {
            infos
                .iter()
                .find(|(os, _)| *os == name)
                .map(|(_, features)| *features)
        };
        let (2, Some(windows), Some(android)) = (infos.len(), find("windows"), find("android"))
        else {
            anyhow::bail!(tr(
                "同时查看两份 info 时，请分别选择 Windows 和 Android 的快照"
            ));
        };
        let mut compared = 0;
        let mut differences = Vec::new();
        for (i, (_, name)) in CAPABILITIES.iter().enumerate() {
            if let (Some(w), Some(a)) = (windows[i], android[i]) {
                compared += 1;
                if w != a {
                    differences.push((*name, if w { "Windows" } else { "Android" }));
                }
            }
        }
        hints.push(if compared == 0 {
            Field("两份 info 缺少可对照的能力声明。".into())
        } else {
            Comparison(compared, differences)
        });
    }
    let bridges: Vec<_> = reports
        .iter()
        .filter(|r| r.source != Source::Desktop)
        .collect();
    if bridges.len() > 1 {
        let versions: Vec<_> = bridges.iter().filter_map(|r| r.version.as_ref()).collect();
        if versions.windows(2).any(|pair| pair[0] != pair[1]) {
            hints.push(Field("桥包版本不一致，请核对各份快照的版本。".into()));
        } else if versions.len() == bridges.len() {
            hints.push(Field(
                "桥包版本号相同，仍无法确认来自同一构建或同一次运行。".into(),
            ));
        }
        if versions.len() < bridges.len() {
            hints.push(Field("有快照缺少有效桥包版本号，无法核对全部版本。".into()));
        }
        if let Some(plugins) = bridges.iter().find(|r| r.source == Source::Plugins)
            && plugins.platform != "未知"
            && infos
                .iter()
                .all(|(os, _)| *os != "未知" && *os != plugins.platform)
        {
            hints.push(Field("plugins 与 info 所报平台不同，请分开解读。".into()));
        }
    }
    if !bridges.is_empty() && bridges.len() < reports.len() {
        hints.push(Field(
            "客户端版本不参与桥包版本对照。配置项数和已加载插件数分别统计。".into(),
        ));
    }
    Ok(hints)
}
