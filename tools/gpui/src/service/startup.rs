use std::{
    fs::{self, File},
    io::Write,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};

use super::Service;
use crate::{
    backend,
    library::{self, Library, Slot},
    native::os,
    path_text,
};

enum Mode<'a> {
    Play,
    Restart(&'a Service),
    Import,
}

struct Launch<'a> {
    slot: &'a str,
    release: &'a str,
    game: u16,
    manage: u16,
    mode: Mode<'a>,
}

pub fn start(repo: &Path, library: &Library, game: u16, manage: u16) -> Result<Service> {
    let slot = library.selected_slot.as_deref().context("请先选择存档")?;
    let release = library
        .selected_release
        .as_deref()
        .context("请先选择资源版本")?;
    Launch {
        slot,
        release,
        game,
        manage,
        mode: Mode::Play,
    }
    .start(repo, library)
}

impl Service {
    pub fn restart(&self, repo: &Path, library: &Library, target: &str) -> Result<Service> {
        let current = library
            .effective_release(&self.release)
            .context("运行中的资源不在当前库中")?;
        ensure!(
            target == current.id
                || (Some(&self.slot) == library.selected_slot.as_ref()
                    && Some(target) == library.selected_release.as_deref()),
            "资源或存档选择已经变化，请刷新后重新确认"
        );
        Launch {
            slot: &self.slot,
            release: target,
            game: self.game,
            manage: self.manage,
            mode: Mode::Restart(self),
        }
        .start(repo, library)
    }
}

pub(super) fn start_import(
    repo: &Path,
    library: &Library,
    slot: &str,
    release: &str,
) -> Result<Service> {
    // 同时占用两个端口以免分配到同一个，启动时会重新检查。
    let (game, manage) = {
        let game = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let manage = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        (game.local_addr()?.port(), manage.local_addr()?.port())
    };
    Launch {
        slot,
        release,
        game,
        manage,
        mode: Mode::Import,
    }
    .start(repo, library)
}

impl Launch<'_> {
    fn is_import(&self) -> bool {
        matches!(self.mode, Mode::Import)
    }

    fn start(self, repo: &Path, library: &Library) -> Result<Service> {
        let slot = self.validate(repo, library)?;
        let exe = backend::tool_binary(repo, "server")?;
        ensure!(exe.is_file(), "请先构建服务端 {}", path_text(&exe));
        let work = backend::subdirs(
            repo,
            &["run", "native-gpui", "service", "shared", self.slot],
        )?;
        ensure!(
            work == repo.join("run/native-gpui/service/shared").join(self.slot),
            "存档目录被重定向"
        );
        let mut server = backend::command(&exe, &work);
        let account_config = self.configure_account(&mut server, &work, slot)?;
        let reports = backend::subdirs(repo, &["run", "native-gpui", "reports"])?;
        ensure!(
            reports == repo.join("run/native-gpui/reports"),
            "启动记录目录被重定向"
        );
        // 资源和目录预检全部通过，才停止原实例并接管端口。
        if let Mode::Restart(service) = self.mode {
            service.stop()?;
        }
        let run = self.create_run(&reports, &mut server)?;
        let config = self.write_config(&mut server, repo, &run, &library.root, &account_config)?;
        let log = run.join("service.log");
        let output = File::create(&log)?;
        let mut child = server
            .arg("--config")
            .arg(config)
            .args([
                "--resource-release",
                self.release,
                "--launcher-slot",
                self.slot,
            ])
            .stdin(if self.is_import() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(output.try_clone()?)
            .stderr(output)
            .spawn()
            .context("启动本机服务失败")?;
        let service = Service {
            pid: child.id(),
            game: self.game,
            manage: self.manage,
            slot: self.slot.to_owned(),
            release: self.release.to_owned(),
            log,
            work: Some(work),
            _import_parent: child.stdin.take().map(std::sync::Arc::new),
        };
        self.wait_until_ready(child, service)
    }

    fn validate<'a>(&self, repo: &Path, library: &'a Library) -> Result<&'a Slot> {
        let slot = library
            .slots
            .iter()
            .find(|s| s.id == self.slot)
            .context("存档不在当前列表中")?;
        let release = library
            .releases
            .iter()
            .find(|r| r.id == self.release)
            .context("资源版本不在当前资源库中")?;
        ensure!(
            release.superseded_by.is_none(),
            "当前资源发布已有同源原生类型修正版，不能继续启动旧版"
        );
        if matches!(self.mode, Mode::Restart(_)) || release.native_schema_rebuilt {
            library::verify_for_start(&library.root, self.release)?;
        }
        if self.is_import() {
            ensure!(
                slot.template == "normal" && self.slot.starts_with("slot-"),
                "官服新档只能使用独立的普通候选槽"
            );
        } else if let Some(package) = library::trial_package(repo, self.slot)? {
            ensure!(release.package == package, "恢复副本只能使用原内容包启动");
        }
        ensure!(
            self.game >= 1024 && self.manage >= 1024 && self.game != self.manage,
            "请使用两个不同的 1024–65535 端口"
        );
        Ok(slot)
    }

    fn configure_account(&self, server: &mut Command, work: &Path, slot: &Slot) -> Result<String> {
        if self.is_import() {
            ensure!(
                fs::read_dir(work)?.next().is_none(),
                "导入候选目录已存在数据，未覆盖"
            );
            return Ok(String::new());
        }
        let accounts = work.join("accounts");
        let account_db = accounts.join("players/shard-0/state.redb");
        if slot.template == "maxed" && account_db.try_exists()? {
            ensure!(
                account_db.is_file() && os::plain(&account_db),
                "测试账号存档路径异常"
            );
            return Ok(format!(
                "version_test_account_dir = {}\nversion_test_account_shared = true",
                quote_path(&accounts)?
            ));
        }
        if self.slot.starts_with("slot-") {
            server
                .arg("--launcher-template")
                .arg(if slot.template == "maxed" {
                    "maxed"
                } else {
                    "new-player"
                });
        } else {
            ensure!(
                work.join("state/logs/shard-0/state.redb").is_file(),
                "找不到原存档数据库"
            );
        }
        Ok(String::new())
    }

    fn create_run(&self, reports: &Path, server: &mut Command) -> Result<PathBuf> {
        for port in [self.game, self.manage] {
            TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                .with_context(|| format!("本机端口 {port} 不可用"))?;
        }
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let run = reports.join(format!("service-{stamp}-{}", std::process::id()));
        fs::create_dir(&run)?;
        if self.is_import() {
            File::create_new(run.join("provisional-import"))?.sync_all()?;
            server.arg("--launcher-import-parent");
        }
        Ok(run)
    }

    fn write_config(
        &self,
        server: &mut Command,
        repo: &Path,
        run: &Path,
        root: &Path,
        account_config: &str,
    ) -> Result<PathBuf> {
        let config = run.join("server.toml");
        let root = quote_path(root)?;
        if !self.is_import() {
            configure_opener(server, run)?;
        }
        let channel_dir = repo.join("data/resource-cache/rhodes-channel");
        let channel_config = format!("communication_channel_dir = {}", quote_path(&channel_dir)?);
        // 导入实例不占用其他桌面实例的联机端口。
        let import_listeners = if self.is_import() {
            r#"arkhub_listen = "127.0.0.1:0"
autochess_listen = "127.0.0.1:0"
enemy_duel_listen = "127.0.0.1:0"
multiplay_listen = "127.0.0.1:0"
multiplay_v3_listen = "127.0.0.1:0""#
        } else {
            ""
        };
        let (game, manage) = (self.game, self.manage);
        fs::write(
            &config,
            format!(
                r#"listen = "127.0.0.1:{game}"
auth_mode = "single"
server_uid = "1"
shards = 1
log_dir = "state/logs"
config_path = "state/config.redb"
social_path = "state/social.redb"
{account_config}
{channel_config}
{import_listeners}
[storage]
require_shard_storage_on_start = true
[resource_update]
root = {root}
on_start = false
[asset_distribution]
platform = "windows"
region = "cn"
mode = "current"
[manage]
listen = "127.0.0.1:{manage}"
readonly = false
token_file = "state/admin-token"
"#
            ),
        )?;
        Ok(config)
    }

    fn wait_until_ready(&self, mut child: Child, service: Service) -> Result<Service> {
        let started = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                bail!(
                    "服务启动失败（{status}），请查看 {}",
                    path_text(&service.log)
                );
            }
            if os::listening(self.game, service.pid) && os::listening(self.manage, service.pid) {
                if let Err(error) = service.receipt() {
                    if self.is_import() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    return Err(error);
                }
                return Ok(service);
            }
            if started.elapsed() >= Duration::from_secs(300) {
                // 任一端口未就绪，重开窗口后就无法重新发现该实例。
                service
                    .stop()
                    .context("启动超时，未能确认停服，请查看服务日志")?;
                bail!(
                    "启动超时，服务已正常停止，请查看 {}",
                    path_text(&service.log)
                );
            }
            sleep(Duration::from_millis(250));
        }
    }
}

fn quote_path(path: &Path) -> serde_json::Result<String> {
    serde_json::to_string(&path_text(path))
}

fn configure_opener(server: &mut Command, run: &Path) -> Result<()> {
    let opener = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let mut file = tempfile::NamedTempFile::new_in(run)?;
    file.write_all(opener.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(run.join("channel.opener"))
        .map_err(|error| error.error)?;
    server.env("DTNEXT_CHANNEL_OPENER", opener);
    Ok(())
}
