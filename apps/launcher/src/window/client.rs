use super::*;
use crate::native::BridgeStatus;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Client {
    pub(super) found: bool,
    pub(super) message: Option<String>,
    #[serde(default)]
    pub(super) path: String,
    pub(super) version: Option<String>,
    pub(super) version_message: Option<String>,
    pub(super) resource_version: Option<String>,
    pub(super) resource_version_message: Option<String>,
    #[serde(default)]
    pub(super) resource_tools_missing: bool,
    bridge_status: Option<BridgeStatus>,
    bridge_artifact: Option<BridgeArtifact>,
    bridge_recorded_version: Option<String>,
    #[serde(default)]
    pub(super) bridge_version_mismatch: bool,
    #[serde(default)]
    pub(super) can_build_bridge: bool,
    pub(super) configured_plugins: Option<Vec<ConfiguredPlugin>>,
    pub(super) plugin_message: Option<String>,
    pub(super) plugin_tool_issue: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgeArtifact {
    bridge_ready: bool,
    proxy_ready: bool,
    update_available: bool,
}

#[derive(Clone, Copy)]
pub(super) enum BridgeFiles {
    Missing,
    MissingProxy,
    Installable,
    Unverified,
    UpdateAvailable,
    Current,
}

#[derive(Deserialize)]
pub(super) struct ConfiguredPlugin {
    pub(super) label: String,
    enabled: Value,
}

impl ConfiguredPlugin {
    pub(super) fn enabled(&self) -> Option<bool> {
        self.enabled.as_bool()
    }
}

impl Client {
    pub(super) fn inspect(repo: &Path) -> Result<Self> {
        let path = repo.join("run/native-gpui/game-directory.json");
        let dir = if path.try_exists()? {
            backend::read_json(&path, 16384)?["path"]
                .as_str()
                .context(tr("游戏安装目录配置缺少路径"))?
                .to_owned()
        } else {
            String::new()
        };
        Self::inspect_dir(repo, &dir)
    }

    fn inspect_dir(repo: &Path, dir: &str) -> Result<Self> {
        let info = job(repo, "client-inspect", &["-GameDir", dir])?;
        serde_json::from_value(info).context(tr("客户端检测结果无效"))
    }

    pub(super) fn select(repo: &Path, dir: &str) -> Result<Self> {
        let client = Self::inspect_dir(repo, dir)?;
        ensure!(
            client.found,
            "{}",
            tr(client.message.as_deref().unwrap_or("未找到客户端"))
        );
        tasks::save(
            repo,
            "game-directory.json",
            &serde_json::json!({"path": client.path}),
        )?;
        Ok(client)
    }

    pub(super) fn pending(&self) -> bool {
        !self.found && self.message.is_none()
    }

    pub(super) fn installed(&self) -> bool {
        self.bridge_status == Some(BridgeStatus::Registered)
    }

    pub(super) fn bridge_compatibility(&self) -> Option<String> {
        Some(self.bridge_status?.compatibility(
            self.version.as_deref(),
            self.bridge_recorded_version.as_deref(),
        ))
    }

    pub(super) fn can_edit_plugins(&self) -> bool {
        self.installed() && self.plugin_tool_issue.is_none()
    }

    pub(super) fn bridge_files(&self) -> BridgeFiles {
        let Some(files) = self.bridge_artifact.as_ref().filter(|f| f.bridge_ready) else {
            return BridgeFiles::Missing;
        };
        match self.bridge_status {
            Some(BridgeStatus::Clean) if files.proxy_ready => BridgeFiles::Installable,
            Some(BridgeStatus::Clean) => BridgeFiles::MissingProxy,
            Some(BridgeStatus::Registered) if files.update_available => {
                BridgeFiles::UpdateAvailable
            }
            Some(BridgeStatus::Registered) => BridgeFiles::Current,
            _ => BridgeFiles::Unverified,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Plugins {
    running: bool,
    revision: String,
    rows: Vec<Plugin>,
}

#[derive(Deserialize)]
struct Plugin {
    id: String,
    label: String,
    explanation: String,
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    key: String,
    value: Value,
}

#[derive(Clone)]
pub(super) struct PluginChange {
    id: String,
    enabled: bool,
    revision: String,
}

impl Plugins {
    fn request(repo: &Path, dir: &str, change: Option<PluginChange>) -> Result<Self> {
        let backup = path_text(&repo.join("run/native-gpui/plugin-backups"));
        let mut args = vec!["-GameDir", dir];
        if let Some(change) = &change {
            args.extend([
                "-PluginId",
                &change.id,
                "-Key",
                "enabled",
                "-ValueJson",
                if change.enabled { "true" } else { "false" },
                "-Revision",
                &change.revision,
                "-BackupDir",
                &backup,
            ]);
        }
        let info = job(repo, "client-plugins", &args)?;
        serde_json::from_value(info).context(tr("插件配置结果无效"))
    }

    pub(super) fn switches(&self) -> impl Iterator<Item = (&str, bool, Option<PluginChange>)> {
        self.rows.iter().filter_map(move |plugin| {
            let enabled = plugin.fields.iter().find(|field| field.key == "enabled")?;
            let on = enabled.value == true;
            let change = (!self.running && plugin.explanation.is_empty()).then(|| PluginChange {
                id: plugin.id.clone(),
                enabled: !on,
                revision: self.revision.clone(),
            });
            Some((plugin.label.as_str(), on, change))
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Inspection {
    Resources,
    Components,
    BuildBridge { plugins: bool },
    BuildTools,
}

impl Desktop {
    pub(super) fn inspect_client(
        &mut self,
        purpose: Inspection,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, build) = match purpose {
            Inspection::Resources => (tr("正在检测本机资源版本…"), None),
            Inspection::Components => (tr("正在检查本地组件…"), None),
            Inspection::BuildBridge { .. } => {
                (tr("正在离线构建客户端桥和插件配置工具…"), Some("client-bridge"))
            }
            Inspection::BuildTools => (tr("正在离线构建本地服务和工具…"), Some("tools")),
        };
        let dialog = self.dialog.revision;
        self.run(
            title,
            move |repo| {
                if let Some(kind) = build {
                    job(repo, "maintenance", &["-Kind", kind])?;
                }
                Client::inspect(repo)
            },
            move |app, info, w, cx| {
                app.client = info;
                if app.dialog.revision != dialog {
                    return;
                }
                match purpose {
                    Inspection::Resources => app
                        .dialog
                        .show(Dialog::Acquire(app.library.schemas.clone())),
                    Inspection::BuildBridge { plugins: true } if app.client.can_edit_plugins() => {
                        app.plugins(None, w, cx)
                    }
                    Inspection::Components | Inspection::BuildBridge { .. } => {
                        app.dialog.show(Dialog::ClientInfo)
                    }
                    Inspection::BuildTools => {}
                }
            },
            w,
            cx,
        );
    }

    pub(super) fn open_plugins(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.client.plugin_tool_issue.is_some() {
            self.dialog.show(Dialog::PluginSummary);
        } else if self.client.can_edit_plugins() {
            self.plugins(None, w, cx);
        } else {
            self.notice(tr("请先选择游戏目录并核对客户端桥安装状态"), true, cx);
        }
    }

    pub(super) fn plugins(
        &mut self,
        change: Option<PluginChange>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = self.client.path.clone();
        let dialog = self.dialog.revision;
        let saving = change.is_some();
        self.run(
            if saving {
                tr("正在保存插件配置…")
            } else {
                tr("正在读取插件配置…")
            },
            move |repo| {
                let plugins = Plugins::request(repo, &dir, change)?;
                Ok((plugins, Client::inspect(repo)))
            },
            move |app, (plugins, client), _, cx| {
                match client {
                    Ok(client) => app.client = client,
                    Err(error) => {
                        let action = if saving {
                            tr("插件配置已提交，请勿重复提交")
                        } else {
                            tr("已读取插件配置")
                        };
                        app.notice(tr_format!("{action} · 客户端检测失败 · {}", "{action} · Client check failed · {}", error_text(&error)), true, cx);
                    }
                }
                if app.dialog.revision == dialog {
                    app.dialog.show(Dialog::Plugins(plugins));
                }
            },
            w,
            cx,
        );
    }
}
