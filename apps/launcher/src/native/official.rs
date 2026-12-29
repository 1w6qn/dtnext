//! A one-shot official login is kept separate from the local server and its admin token.

pub(crate) mod observation;

use anyhow::{Context, Result, bail, ensure};
use dtnext_ops::control::OfficialSource;
use serde_json::Value;
use std::{io::Write, path::Path, process::Stdio, sync::Arc};
use zeroize::Zeroizing;

use super::Session;
use crate::{backend, library::Release};

pub(crate) struct Credentials {
    phone: Zeroizing<String>,
    password: Zeroizing<String>,
}

#[cfg(windows)]
pub(crate) fn prompt(window: &gpui::Window) -> Result<Option<Credentials>> {
    use crate::window::tr;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{Foundation::ERROR_CANCELLED, Security::Credentials::*};
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|_| anyhow::anyhow!("无法获取本机安全凭据窗口的父窗口"))?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        bail!("无法打开 Windows 安全凭据窗口");
    };
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let caption = wide(tr("DoctorateNext · 官服只读导入"));
    let message = wide(tr(
        "请输入您自己的鹰角官服手机号和密码。仅向官方 HTTPS 服务登录并读取一次存档，不保存凭据、不执行游戏操作。登录可能影响其他设备的当前会话。",
    ));
    // A fresh generic credential target for every prompt prevents loading a saved
    // credential or writing one into Credential Manager.
    let target = wide(&format!(
        "DoctorateNext official read {}",
        uuid::Uuid::new_v4()
    ));
    let info = CREDUI_INFOW {
        cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
        hwndParent: handle.hwnd.get() as _,
        pszMessageText: message.as_ptr(),
        pszCaptionText: caption.as_ptr(),
        hbmBanner: std::ptr::null_mut(),
    };
    let mut username = Zeroizing::new(vec![0u16; CREDUI_MAX_USERNAME_LENGTH as usize + 1]);
    let mut password = Zeroizing::new(vec![0u16; 257]);
    let mut save = 0;
    let result = unsafe {
        CredUIPromptForCredentialsW(
            &info,
            target.as_ptr(),
            std::ptr::null(),
            0,
            username.as_mut_ptr(),
            username.len() as u32,
            password.as_mut_ptr(),
            password.len() as u32,
            &mut save,
            CREDUI_FLAGS_GENERIC_CREDENTIALS
                | CREDUI_FLAGS_ALWAYS_SHOW_UI
                | CREDUI_FLAGS_DO_NOT_PERSIST
                | CREDUI_FLAGS_EXCLUDE_CERTIFICATES,
        )
    };
    if result == ERROR_CANCELLED {
        return Ok(None);
    }
    ensure!(result == 0 && save == 0, "未能从 Windows 安全窗口读取凭据");
    let decode = |buffer: &[u16]| {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16(&buffer[..end])
            .map(Zeroizing::new)
            .map_err(|_| anyhow::anyhow!("凭据格式无效"))
    };
    let phone = decode(&username)?;
    let password = decode(&password)?;
    ensure!(
        (6..=20).contains(&phone.trim().len())
            && phone.trim().bytes().all(|b| b.is_ascii_digit())
            && !password.is_empty()
            && password.len() <= 128,
        "请输入正确的手机号及密码"
    );
    Ok(Some(Credentials { phone, password }))
}

#[cfg(not(windows))]
pub(crate) fn prompt(_: &gpui::Window) -> Result<Option<Credentials>> {
    bail!("此平台不提供 Windows 安全凭据窗口，请使用官方客户端登录后导入存档 JSON")
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub data: Arc<Value>,
    pub source: OfficialSource,
}

fn pipeline(
    repo: &Path,
    executable: &str,
    args: &[&str],
    input: impl FnOnce(&mut std::process::ChildStdin) -> Result<()>,
) -> Result<Value> {
    let program = backend::tool_binary(repo, executable)?;
    ensure!(
        program.is_file(),
        "请先构建或更新本地服务与 data-package 工具"
    );
    let mut child = backend::command(&program, repo)
        .args(args)
        .env_remove("DTNEXT_OFFICIAL_PASSWORD")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| anyhow::anyhow!("无法启动本机导入工具"))?;
    let sent = child
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("本机导入工具缺少匿名输入管道"))
        .and_then(|mut stdin| input(&mut stdin));
    let answer = child
        .wait_with_output()
        .map_err(|_| anyhow::anyhow!("未收到本机导入工具回执"))?;
    sent.map_err(|_| anyhow::anyhow!("本机导入工具未能读取请求，请检查版本"))?;
    ensure!(
        answer.status.success(),
        "本机导入工具未完成请求，请检查工具版本或资源"
    );
    ensure!(
        answer.stdout.len() <= 8 * 1024 * 1024,
        "导入快照超过本机存档大小限制"
    );
    dtnext_json::from_slice(&answer.stdout).map_err(|_| anyhow::anyhow!("本机导入工具回执无效"))
}

fn version_field(value: &Value, key: &str, separator: u8) -> String {
    value[key]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 80
                && s.bytes().all(|b| b.is_ascii_digit() || b == separator)
        })
        .unwrap_or("未知")
        .to_owned()
}

pub(crate) fn fetch(repo: &Path, release: &Release, credentials: Credentials) -> Result<Snapshot> {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Request<'a> {
        phone: &'a str,
        password: &'a str,
        client_version: &'a str,
        res_version: &'a str,
    }
    let data = pipeline(
        repo,
        "data-package",
        &["official", "login-snapshot"],
        move |stdin| {
            let req = Request {
                phone: credentials.phone.trim(),
                password: &credentials.password,
                client_version: &release.client,
                res_version: &release.version,
            };
            serde_json::to_writer(&mut *stdin, &req)?;
            stdin.flush()?;
            Ok(())
        },
    )?;
    if data["ok"] != true {
        match data["code"].as_str() {
            Some("input") => bail!("手机号或密码格式无效"),
            Some("version-mismatch") => bail!(tr_format!(
                "官服 Windows 资源为 {} / {}，本机选择为 {} / {}。未提交密码；请先更新并选择匹配资源。",
                "Official Windows versions: {} / {}. Local selection: {} / {}. No password was submitted. Update and select matching resources first.",
                version_field(&data, "clientVersion", b'.'),
                version_field(&data, "resVersion", b'-'),
                release.client,
                release.version
            )),
            Some("version" | "connection") => bail!("无法读取官方版本，请检查网络后重试"),
            Some("authentication") => bail!(
                "官服登录未完成。请检查密码；如需验证码、设备或身份验证，请使用官方客户端完成，之后再手动重试。不会自动绕过验证。"
            ),
            Some("sync") => bail!("官服未返回 UID 一致的有效账号快照；未导入任何本地数据"),
            Some("size") => bail!("官服快照超过现有 8 MiB 导入限制；未导入任何本地数据"),
            _ => bail!("官服登录工具没有返回可用快照"),
        }
    }
    let source: OfficialSource = serde_json::from_value(data["officialSnapshot"].clone())
        .map_err(|_| anyhow::anyhow!("官服快照来源无效"))?;
    let uid = &data["user"]["status"]["uid"];
    ensure!(
        source.valid()
            && source.client_version == release.client
            && source.res_version == release.version
            && (uid.as_str() == Some(source.uid.as_str())
                || uid.as_u64().is_some_and(|id| id.to_string() == source.uid))
            && data["user"]["troop"]["chars"].is_object()
            && data["user"]["dungeon"]["stages"].is_object()
            && data["user"]["inventory"].is_object(),
        "官服账号快照或版本不一致"
    );
    Ok(Snapshot {
        data: Arc::new(data),
        source,
    })
}

impl Snapshot {
    pub(crate) fn check_release(&self, release: &Release) -> Result<()> {
        ensure!(
            release.client == self.source.client_version
                && release.version == self.source.res_version,
            "本机资源版本与本次官服快照不一致，请重新读取"
        );
        Ok(())
    }

    pub(crate) fn verify_receipt(
        &self,
        result: &Value,
        existed: bool,
        applied: bool,
    ) -> Result<()> {
        let source: OfficialSource = serde_json::from_value(result["origin"].clone())
            .map_err(|_| anyhow::anyhow!("导入回执缺少有效来源信息"))?;
        ensure!(
            result["uid"] == "1"
                && result["sourceUid"] == self.source.uid
                && source == self.source
                && result["existed"] == existed
                && result["applied"] == applied,
            "官服导入回执与本次来源或目标不符，请刷新核对"
        );
        if !applied {
            ensure!(
                result["preview"]["after"].is_object()
                    && (if existed {
                        result["preview"]["before"].is_object()
                            && result["guard"].as_str().is_some_and(backend::hex64)
                    } else {
                        result["preview"]["before"].is_null() && result["guard"].is_null()
                    }),
                "未获得有效的存档差异预览"
            );
        }
        Ok(())
    }

    pub(crate) fn preview_new(
        &self,
        repo: &Path,
        library: &crate::library::Library,
        release: &Release,
    ) -> Result<Value> {
        self.check_release(release)?;
        let path = library.root.join("releases").join(&release.id);
        let path = crate::path_text(&path);
        let result = pipeline(
            repo,
            "server",
            &["--preview-player-import", &path],
            |stdin| {
                serde_json::to_writer(stdin, &*self.data)?;
                Ok(())
            },
        )?;
        self.verify_receipt(&result, false, false)?;
        Ok(result)
    }

    pub(crate) fn preview_existing(&self, session: &Session) -> Result<Value> {
        let result = session.post("players/1/import-save?mode=preview", &self.data)?;
        self.verify_receipt(&result, true, false)?;
        Ok(result)
    }

    pub(crate) fn create(&self, session: &Session, expected: &Value) -> Result<()> {
        let preview = session.post("players/1/import-save?mode=preview", &self.data)?;
        self.verify_receipt(&preview, false, false)?;
        ensure!(
            preview["preview"] == expected["preview"],
            "新档内容与预览不同，未写入"
        );
        let result = session.post("players/1/import-save?mode=create", &self.data)?;
        self.verify_receipt(&result, false, true)
    }

    pub(crate) fn replace(&self, session: &Session, expected: &Value) -> Result<()> {
        self.verify_receipt(expected, true, false)?;
        let guard = expected["guard"].as_str().context("缺少预览凭据")?;
        let route = format!("players/1/import-save?mode=replace&guard={guard}");
        let result = session.post(&route, &self.data)?;
        self.verify_receipt(&result, true, true)
    }
}
