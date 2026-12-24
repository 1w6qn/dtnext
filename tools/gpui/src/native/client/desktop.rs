mod bridge {
    use super::{Args, backend, fs, os, path_text, same_path, windows};
    use anyhow::{Context, Result, bail, ensure};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::{
        io::Read,
        path::{Path, PathBuf},
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };

    const RECORD: &str = "tools/il2cpp/bridge/loader/install.state.json";
    const FILES: [(&str, &str); 3] = [
        ("d3dcompiler_47.dll", "proxySha256"),
        ("d3dcompiler_47_orig.dll", "originalSha256"),
        ("il2cpp_bridge.dll", "bridgeSha256"),
    ];

    pub(super) fn install(args: &Args) -> PathBuf {
        args.get("InstallStatePath")
            .map(PathBuf::from)
            .unwrap_or_else(|| args.repo().join(RECORD))
    }

    pub(super) fn record(path: &Path) -> Value {
        if !os::plain(path) || !path.is_file() {
            return Value::Null;
        }
        backend::read_json(path, 64 << 10).unwrap_or_default()
    }

    fn sha(path: &Path) -> Result<String> {
        let mut hash = Sha256::new();
        std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
        Ok(format!("{:x}", hash.finalize()))
    }

    pub(in crate::native) fn bridge_status(repo: &Path, game: &Path) -> &'static str {
        bridge_status_at(&repo.join(RECORD), game)
    }

    pub(in crate::native) fn bridge_status_at(install: &Path, game: &Path) -> &'static str {
        status(game, &record(install))
    }

    pub(super) fn status(game: &Path, doc: &Value) -> &'static str {
        for name in FILES.iter().map(|p| p.0).chain(["dtnext-plugins.json"]) {
            let path = game.join(name);
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() && os::plain(&path) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => return "unverified",
            }
        }
        if !game.join(FILES[1].0).exists()
            && !game.join(FILES[2].0).exists()
            && !game.join("dtnext-plugins.json").exists()
            && windows::signed_by(&game.join(FILES[0].0), "Microsoft Corporation")
        {
            return "clean";
        }
        if !doc["gameDir"]
            .as_str()
            .is_some_and(|s| same_path(Path::new(s), game))
        {
            return "unverified";
        }
        for (name, field) in FILES {
            let Some(expected) = doc[field].as_str() else {
                return "unverified";
            };
            if expected.len() != 64
                || !sha(&game.join(name)).is_ok_and(|h| h.eq_ignore_ascii_case(expected))
            {
                return "unverified";
            }
        }
        "registered"
    }

    pub(super) fn artifact(repo: &Path, status: &str, doc: &Value) -> Value {
        let bridge_dll = backend::tool_binary(repo, "bridge-dll").ok();
        let update_available = bridge_dll
            .as_ref()
            .filter(|path| path.is_file() && os::plain(path))
            .and_then(|path| {
                if status != "registered" {
                    return fs::File::open(path).ok().map(|_| false);
                }
                let installed = doc["bridgeSha256"].as_str()?;
                Some(!sha(path).ok()?.eq_ignore_ascii_case(installed))
            });
        let proxy = dtnext_client_bridge::default_proxy_path(repo);
        let proxy_ready = fs::symlink_metadata(&proxy).is_ok_and(|meta| {
            meta.is_file() && meta.len() > 0 && meta.len() <= 128 << 20 && os::plain(&proxy)
        });
        json!({
            "bridgeDll": bridge_dll.as_deref().map(path_text),
            "bridgeReady": update_available.is_some(),
            "proxyDll": path_text(&proxy),
            "proxyReady": proxy_ready,
            "updateAvailable": update_available.unwrap_or(false),
        })
    }

    pub(super) fn apply(args: &Args) -> Result<Value> {
        let action = args.req("Action")?;
        let game = super::directory(args.req("GameDir")?).context("请选择可验证的游戏目录。")?;
        let repo = args.repo();
        let bridge_dll = match args.get("BridgeDll").filter(|value| !value.is_empty()) {
            Some(path) => backend::local(path)?,
            None => backend::tool_binary(repo, "bridge-dll")?,
        };
        ensure!(
            bridge_dll.is_file() && os::plain(&bridge_dll),
            "缺少客户端桥 DLL，请在客户端检测结果中构建本地组件，或修复桌面包。"
        );
        let state = install(args);
        let outcome = match action {
            "install" => {
                let proxy_dll = match args.get("ProxyDll").filter(|value| !value.is_empty()) {
                    Some(path) => backend::local(path)?,
                    None => dtnext_client_bridge::default_proxy_path(repo),
                };
                ensure!(
                    proxy_dll.is_file() && os::plain(&proxy_dll),
                    "缺少代理加载器，请在客户端检测结果中构建本地组件，或修复桌面包。"
                );
                dtnext_client_bridge::install(&game, &bridge_dll, &proxy_dll, &state)?
            }
            "update" => dtnext_client_bridge::update(&game, &bridge_dll, &state)?,
            _ => bail!("未知的客户端桥操作"),
        };
        let mut value = serde_json::to_value(&outcome)?;
        value["status"] = json!("registered");
        Ok(value)
    }

    // 仅离线能力检查允许结束超时工具。实时查询可能已经到达桥，不重发。
    pub(super) fn output(cli: &Path, args: &[&str], offline: bool) -> Result<Vec<u8>> {
        let mut child = backend::command(cli, cli.parent().context("桥工具目录无效")?)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut pipe = child.stdout.take().context("无法读取桥工具输出")?;
        let limit = if offline { 512 << 10 } else { 16 << 20 };
        let reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            (&mut pipe).take(limit + 1).read_to_end(&mut bytes)?;
            std::io::copy(&mut pipe, &mut std::io::sink())?;
            Ok::<_, std::io::Error>(bytes)
        });
        let start = Instant::now();
        let timeout = Duration::from_secs(if offline { 3 } else { 2 });
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() >= timeout {
                if offline {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                bail!("桥工具未及时返回。");
            }
            thread::sleep(Duration::from_millis(15));
        };
        let bytes = reader
            .join()
            .map_err(|_| anyhow::anyhow!("桥工具输出异常"))??;
        ensure!(
            status.success() && bytes.len() as u64 <= limit,
            "桥工具检查失败。"
        );
        Ok(bytes)
    }

    fn probe(cli: &Path, purpose: &str) -> Result<Value> {
        let help = String::from_utf8(output(cli, &["--help"], true)?)?;
        let has = |cmd| {
            help.lines().any(|s| {
                s.starts_with(char::is_whitespace) && s.split_whitespace().next() == Some(cmd)
            })
        };
        ensure!(
            has("plugin-config")
                && match purpose {
                    "solver" => has("client-solver"),
                    "runtime" => has("lua-eval"),
                    "official-observation" => has("safe-network"),
                    "plugins" => true,
                    _ => false,
                },
            "桥工具未提供所需命令"
        );
        let schema: Value = dtnext_json::from_slice(&output(cli, &["plugin-config"], true)?)?;
        ensure!(
            schema["version"] == 1
                && schema["plugins"]["local-service"]["historyResources"]["type"] == "bool",
            "桥工具配置版本不受支持"
        );
        if purpose == "plugins" {
            ensure!(
                schema["battleChildren"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty()
                        && rows.iter().all(|row| ["id", "enabledKey"]
                            .iter()
                            .all(|&k| row[k].as_str().is_some_and(|s| !s.is_empty())))),
                "桥工具缺少战斗插件说明"
            );
        }
        Ok(schema)
    }

    pub(in crate::native) fn resolve(
        repo: &Path,
        game: &Path,
        purpose: &str,
    ) -> Result<(PathBuf, Value)> {
        let doc = (purpose != "plugins").then(|| record(&repo.join(RECORD)));
        if let Some(doc) = &doc {
            ensure!(
                status(game, doc) == "registered",
                "所选客户端桥未通过安装记录校验，未发送请求。"
            );
        }
        let bins = backend::tool_binary(repo, "bridge-cli")
            .ok()
            .into_iter()
            .chain([repo.join("target/client-service-build/debug/il2cpp-bridge.exe")]);
        let mut probe_error = None;
        for path in bins {
            if !path.is_file()
                || !os::plain(&path)
                || !path.canonicalize().is_ok_and(|p| p.starts_with(repo))
            {
                continue;
            }
            if let Some(doc) = &doc {
                let dll = path.with_file_name("il2cpp_bridge.dll");
                let expected = doc["bridgeSha256"].as_str().context("缺少已安装桥的摘要")?;
                if !dll.is_file()
                    || !os::plain(&dll)
                    || !sha(&dll).is_ok_and(|h| h.eq_ignore_ascii_case(expected))
                {
                    continue;
                }
            }
            match probe(&path, purpose) {
                Ok(schema) => return Ok((path, schema)),
                Err(error) => probe_error = Some(error),
            }
        }
        if purpose == "plugins" {
            if let Some(error) = probe_error {
                return Err(error.context("插件配置工具不可用"));
            }
            bail!("缺少插件配置工具 il2cpp-bridge.exe。");
        }
        bail!("没有找到与已安装 DLL 配套且支持本功能的桥工具，请一并更新客户端桥与命令行工具。")
    }
}

mod windows {
    use std::{
        os::windows::ffi::OsStrExt,
        path::{Path, PathBuf},
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Security::{Cryptography::*, WinTrust::*},
        Storage::FileSystem::GetDriveTypeW,
        System::Registry::*,
    };

    pub(super) fn signed_by(path: &Path, publisher: &str) -> bool {
        let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: name.as_ptr(),
            ..Default::default()
        };
        let mut data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
            dwStateAction: WTD_STATEACTION_VERIFY,
            ..Default::default()
        };
        let mut policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        // 从本次校验返回的签名链读取发布者，避免误取同一文件中未经验证的其他签名。
        unsafe {
            let result = WinVerifyTrust(null_mut(), &mut policy, (&raw mut data).cast());
            let valid = result == 0
                && (|| {
                    let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
                    if provider.is_null() {
                        return false;
                    }
                    let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
                    if signer.is_null() {
                        return false;
                    }
                    let Some(cert) = WTHelperGetProvCertFromChain(signer, 0).as_ref() else {
                        return false;
                    };
                    if cert.pCert.is_null() {
                        return false;
                    }
                    [szOID_ORGANIZATION_NAME, szOID_COMMON_NAME]
                        .iter()
                        .any(|&oid| {
                            let mut buf = [0u16; 512];
                            let n = CertGetNameStringW(
                                cert.pCert,
                                CERT_NAME_ATTR_TYPE,
                                0,
                                oid.cast(),
                                buf.as_mut_ptr(),
                                buf.len() as u32,
                            ) as usize;
                            if !(2..buf.len()).contains(&n) {
                                return false;
                            }
                            let subject =
                                String::from_utf16_lossy(&buf[..n - 1]).to_ascii_lowercase();
                            subject
                                .strip_prefix(&publisher.to_ascii_lowercase())
                                .is_some_and(|rest| {
                                    !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                                })
                        })
                })();
            data.dwStateAction = WTD_STATEACTION_CLOSE;
            WinVerifyTrust(null_mut(), &mut policy, (&raw mut data).cast());
            valid
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn property(key: HKEY, subkey: &[u16], field: &str) -> String {
        let mut buf = [0u16; 4096];
        let mut bytes = size_of_val(&buf) as u32;
        let status = unsafe {
            RegGetValueW(
                key,
                subkey.as_ptr(),
                wide(field).as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != 0 {
            return String::new();
        }
        String::from_utf16_lossy(buf.split(|&c| c == 0).next().unwrap_or_default())
    }

    pub(super) fn registered() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let icon =
            regex::Regex::new(r#"(?i)^\s*(?:"([^"]+\.exe)"|([^"]+?\.exe))(?:\s*,\s*-?\d+)?\s*$"#)
                .unwrap();
        for (root, flags) in [
            (HKEY_CURRENT_USER, 0),
            (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
            (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        ] {
            let subkey = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
            let mut key = null_mut();
            if unsafe { RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_READ | flags, &mut key) } != 0 {
                continue;
            }
            for i in 0.. {
                let mut child = [0u16; 256];
                let mut len = child.len() as u32;
                if unsafe {
                    RegEnumKeyExW(
                        key,
                        i,
                        child.as_mut_ptr(),
                        &mut len,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                } != 0
                {
                    break;
                }
                let name = property(key, &child, "DisplayName").to_ascii_lowercase();
                if !["hypergryph", "鹰角", "明日方舟", "arknights"]
                    .iter()
                    .any(|s| name.contains(*s))
                {
                    continue;
                }
                let install = property(key, &child, "InstallLocation");
                if !install.is_empty() {
                    paths.push(PathBuf::from(install));
                }
                let display = property(key, &child, "DisplayIcon");
                if let Some(c) = icon.captures(&display)
                    && let Some(exe) = c.get(1).or_else(|| c.get(2))
                    && let Some(dir) = Path::new(exe.as_str().trim()).parent()
                {
                    paths.push(dir.to_owned());
                }
            }
            unsafe {
                RegCloseKey(key);
            }
        }
        paths
    }

    pub(super) fn common() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for letter in 'C'..='Z' {
            let drive = format!("{letter}:\\");
            if unsafe { GetDriveTypeW(wide(&drive).as_ptr()) } != 3 {
                continue;
            } // DRIVE_FIXED
            for parent in ["", "Game", "Games", "Program Files", "Program Files (x86)"] {
                for name in ["Hypergryph Launcher", "Arknights"] {
                    paths.push(Path::new(&drive).join(parent).join(name));
                }
            }
        }
        paths
    }
}
