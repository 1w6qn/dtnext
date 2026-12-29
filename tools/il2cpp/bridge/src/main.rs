mod cli;

use cli::{Cli, ClientSolverAction, Command, NetworkCommand, SafeNetworkCommand};

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use il2cpp_bridge::pipe::exchange_json;
#[cfg(target_os = "android")]
use il2cpp_bridge::pipe::DEFAULT_ANDROID_ENDPOINT as DEFAULT_PIPE;
#[cfg(not(target_os = "android"))]
use il2cpp_bridge::DEFAULT_PIPE;

const DEFAULT_GAME_DLL: &str = r"D:\Game\Hypergryph Launcher\games\Arknights\GameAssembly.dll";

#[cfg(windows)]
fn host_command(
    pipe: &str,
    dll: &std::path::Path,
    via_dll: Option<&std::path::Path>,
) -> Result<()> {
    use std::io::Write;

    use il2cpp_bridge::windows::WinHost;
    use il2cpp_bridge::Bridge;

    let host = WinHost::load_and_init(dll)?;
    // 独立宿主没有 Unity 引擎：叠加层（UGUI）与引擎相关的 hook 要跳过，
    // 用环境变量告诉内置插件当前是 standalone 模式。
    std::env::set_var("DTNEXT_STANDALONE", "1");
    // 先 init 再起插件：unity-log 要用 il2cpp API 去 hook `Application.CallLogCallback`。
    let plugins = il2cpp_bridge::plugin::start_default();
    let info = il2cpp_bridge::Host::info(&host);

    if let Some(dylib) = via_dll {
        // 注入载体路径：宿主已经把 GameAssembly 加载好并 init 过，现在把桥 DLL
        // 装进来，让它的 DllMain 自己起线程 attach + serve。这是真实注入时会走的
        // 同一段代码，只是宿主换成了我们的独立进程。
        std::env::set_var("DTNEXT_IL2CPP_PIPE", pipe);
        WinHost::load_bridge_dll(dylib)?;
        println!(
            "独立 IL2CPP 宿主已就绪（经 DLL 注入：{}）：GameAssembly @ {:#x}，{} 个 API，{} 个插件，管道 {pipe}\nCtrl+C 结束",
            dylib.display(),
            info.game_assembly_base,
            info.api_count,
            plugins.plugin_list().len()
        );
        let _ = std::io::stdout().flush();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    println!(
        "独立 IL2CPP 宿主已就绪：GameAssembly @ {:#x}，{} 个 API，{} 个插件，管道 {pipe}\nCtrl+C 结束",
        info.game_assembly_base,
        info.api_count,
        plugins.plugin_list().len()
    );
    let _ = std::io::stdout().flush();
    il2cpp_bridge::pipe::serve(Bridge::new(host), pipe, u64::MAX)
}

#[cfg(not(windows))]
fn host_command(
    _pipe: &str,
    _dll: &std::path::Path,
    _via_dll: Option<&std::path::Path>,
) -> Result<()> {
    bail!("独立宿主只在 Windows 上实现")
}

fn parse_ptr(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let result = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16)
    } else {
        text.parse::<u64>()
    };
    result.map_err(|_| format!("不是合法指针：{text}"))
}

fn main_inner() -> Result<()> {
    let cli = Cli::parse();
    if let Command::PluginRepo { action } = cli.command {
        return il2cpp_bridge::plugin::repository::run(action);
    }
    if let Command::Mcp { list_tools } = &cli.command {
        if *list_tools {
            println!(
                "{}",
                serde_json::to_string_pretty(&il2cpp_bridge::mcp::tool_catalog())?
            );
            return Ok(());
        }
        return il2cpp_bridge::mcp::serve_stdio(&cli.pipe);
    }
    if let Command::Host { dll, via_dll } = &cli.command {
        return host_command(&cli.pipe, dll, via_dll.as_deref());
    }
    if let Command::SafeNetwork {
        expected_pid,
        action,
    } = &cli.command
    {
        if !cfg!(windows) || cli.pipe != DEFAULT_PIPE || *expected_pid == 0 {
            bail!("safe observation requires the checked Windows local pipe")
        }
        let (name, args) = match action {
            SafeNetworkCommand::Status => ("safe-status", json!({})),
            SafeNetworkCommand::Start => ("safe-start", json!({})),
            SafeNetworkCommand::List {
                session,
                since,
                limit,
            } => (
                "safe-list",
                json!({"session":session,"since":since,"limit":limit}),
            ),
            SafeNetworkCommand::Stop { session, since } => {
                ("safe-stop", json!({"session":session,"since":since}))
            }
        };
        let req = json!({"op":"safe_network","name":name,"args":[args]});
        let response = il2cpp_bridge::pipe::exchange_safe_pid(&req.to_string(), *expected_pid)?;
        let value: Value = serde_json::from_str(&response)
            .map_err(|_| anyhow::anyhow!("invalid safe observation response"))?;
        if value["ok"] != true {
            bail!("safe observation unavailable, producer inactive or lease expired")
        }
        let mut page: dtnext_ops::official_observation::SafePage =
            serde_json::from_value(value["data"].clone()).map_err(|_| {
                anyhow::anyhow!("bridge lacks compatible safe observation capability")
            })?;
        if page.capability != dtnext_ops::official_observation::CAPABILITY {
            bail!("safe observation capability mismatch")
        }
        page.rows = page
            .rows
            .into_iter()
            .filter(|row| row.source == dtnext_ops::official_observation::Source::LiveOfficial)
            .filter_map(|row| row.checked())
            .collect();
        page.adapters
            .retain(|adapter| dtnext_ops::official_observation::supported_adapter(adapter));
        println!("{}", serde_json::to_string(&page)?);
        return Ok(());
    }
    if let Command::ClientSolver {
        action,
        expected_pid,
    } = &cli.command
    {
        let mut params = match action {
            ClientSolverAction::Plan {
                step,
                plan_id,
                attempt_id,
                team,
                speed,
                ticks,
                skip_story,
            } => {
                use sha2::{Digest, Sha256};
                use std::io::Read;
                if expected_pid.is_none()
                    || [plan_id, attempt_id]
                        .iter()
                        .any(|id| id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()))
                {
                    bail!("执行方案需要指定 PID、方案摘要和尝试标识");
                }
                let mut request =
                    json!({"action":step,"team":team,"planId":plan_id,"attemptId":attempt_id});
                if matches!(step.as_str(), "apply" | "check" | "arm") {
                    let mut raw = Vec::new();
                    std::io::stdin().take(262145).read_to_end(&mut raw)?;
                    if raw.len() > 262144 || format!("{:x}", Sha256::digest(&raw)) != *plan_id {
                        bail!("方案超过 256 KiB 或摘要不匹配");
                    }
                    let mut plan: Value = serde_json::from_slice(&raw)?;
                    if plan["format"] != "dtnext-practice-v1"
                        || !matches!(plan["difficulty"].as_u64(), Some(1 | 2))
                    {
                        bail!("只接受普通或突袭单人演习的封存方案");
                    }
                    plan["planId"] = json!(plan_id);
                    request["plan"] = plan;
                    request["ticks"] = json!(ticks);
                    request["speed"] = json!(speed.parse::<u8>()?);
                    request["skipStory"] = json!(skip_story);
                }
                request
            }
            ClientSolverAction::Start {
                stage,
                difficulty,
                ticks,
                skip_story,
                speed,
            } => {
                if stage.trim().is_empty()
                    || stage.len() > 128
                    || stage.chars().any(char::is_control)
                {
                    bail!("需要 1–128 字节的准确关卡 ID");
                }
                json!({"action":"start","stage":stage,"difficulty":difficulty,"ticks":ticks,"skipStory":skip_story,"speed":speed.parse::<u8>()?})
            }
            ClientSolverAction::Verify => json!({"action":"verify"}),
            ClientSolverAction::Status => json!({"action":"status"}),
            ClientSolverAction::Stop => json!({"action":"stop"}),
        };
        if let Some(pid) = expected_pid {
            params["expectedPid"] = json!(pid);
        }
        let result = il2cpp_bridge::mcp::client_solver_command(&cli.pipe, params)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    use il2cpp_bridge::plugin::{catalog, lua_package::Bundle};
    match &cli.command {
        Command::PluginConfig { defaults, check } => {
            let value = match check {
                Some(path) => il2cpp_bridge::plugin::config::check_file(path)?,
                None if *defaults => il2cpp_bridge::plugin::config::defaults(),
                None => il2cpp_bridge::plugin::config::describe_schema(),
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            return Ok(());
        }
        Command::PluginCheck { package } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&Bundle::load(package)?.info()?)?
            );
            return Ok(());
        }
        Command::PluginKeygen {
            private_key,
            public_key,
        } => return catalog::keygen(private_key, public_key),
        Command::PluginSign {
            input,
            private_key,
            output,
        } => return catalog::sign(input, private_key, output),
        _ => {}
    }
    let mut request = json!({ "id": 1u64 });
    let op = match &cli.command {
        Command::Ping => "ping",
        Command::Info => "info",
        Command::FindClass {
            namespace,
            name,
            image,
        } => {
            request["namespace"] = json!(namespace);
            request["name"] = json!(name);
            if let Some(image) = image {
                request["image"] = json!(image);
            }
            "find_class"
        }
        Command::Fields { class } => {
            request["class"] = json!(format!("{class:#x}"));
            "fields"
        }
        Command::FindField { class, field } => {
            request["class"] = json!(format!("{class:#x}"));
            request["field"] = json!(field);
            "find_field"
        }
        Command::ReadField {
            class,
            field,
            object,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["field"] = json!(field);
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            "read_field"
        }
        Command::WriteField {
            class,
            field,
            object,
            hex,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["field"] = json!(field);
            request["hex"] = json!(hex);
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            "write_field"
        }
        Command::FindMethod {
            class,
            method,
            argc,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            "find_method"
        }
        Command::Invoke {
            class,
            method,
            argc,
            object,
            args,
            args_json,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            let values: Vec<Value> = if let Some(text) = args_json {
                let parsed: Value = dtnext_json::from_str(text)
                    .map_err(|err| anyhow::anyhow!("--args JSON 解析失败：{err}"))?;
                parsed
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("--args 必须是 JSON 数组"))?
                    .clone()
            } else {
                args.iter()
                    .map(|text| {
                        dtnext_json::from_str(text)
                            .map_err(|err| anyhow::anyhow!("--arg {text} 不是合法 JSON：{err}"))
                    })
                    .collect::<Result<Vec<_>>>()?
            };
            request["args"] = json!(values);
            "invoke"
        }
        Command::ReadString { object } => {
            request["object"] = json!(format!("{object:#x}"));
            "read_string"
        }
        Command::ObjectNew { class } => {
            request["class"] = json!(format!("{class:#x}"));
            "object_new"
        }
        Command::StringNew { text } => {
            request["name"] = json!(text);
            "string_new"
        }
        Command::HookMethod {
            class,
            method,
            argc,
            text,
            call_original,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            request["name"] = json!(text);
            request["call_original"] = json!(call_original);
            "hook_method"
        }
        Command::UnhookMethod {
            class,
            method,
            argc,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            "unhook_method"
        }
        Command::HookCapture {
            class,
            method,
            argc,
            skip_original,
        } => {
            request["class"] = json!(format!("{class:#x}"));
            request["method"] = json!(method);
            request["argc"] = json!(argc);
            request["call_original"] = json!(!skip_original);
            "hook_capture"
        }
        Command::Captured => "captured",
        Command::ReadObject { class, object } => {
            request["class"] = json!(format!("{class:#x}"));
            request["object"] = json!(format!("{object:#x}"));
            "read_object"
        }
        Command::EnemyHp => "enemy_hp",
        Command::EnemyHpUninstall => "enemy_hp_uninstall",
        Command::LuaEval {
            code,
            file,
            chunk,
            now,
            object,
        } => {
            let code = match (file, code) {
                (Some(path), _) => std::fs::read_to_string(&path)
                    .map_err(|err| anyhow::anyhow!("读 Lua 文件失败 {}：{err}", path.display()))?,
                (None, Some(code)) => code.clone(),
                (None, None) => bail!("lua-eval 需要 --code 或 --file"),
            };
            request["code"] = json!(code);
            if let Some(chunk) = chunk {
                request["chunk"] = json!(chunk);
            }
            if *now {
                request["now"] = json!(true);
            }
            if let Some(object) = object {
                request["object"] = json!(format!("{object:#x}"));
            }
            "lua_eval"
        }
        Command::LuaStatus => "lua_status",
        Command::LuaUninstall => "lua_uninstall",
        Command::Overlay => "overlay",
        Command::OverlayToggle => "overlay_toggle",
        Command::OverlayClear => "overlay_clear",
        Command::TraceHooks => "trace_hooks",
        Command::TraceUnhookAll => "trace_unhook_all",
        Command::Plugins => "plugins",
        Command::PluginReload {
            id,
            entry: Some(path),
            ..
        } => {
            // Keep source edits on the existing explicit, local Lua channel.
            request["code"] = json!(il2cpp_bridge::plugin::lua_package::builtin_entry(id, path)?);
            request["chunk"] = json!(format!("reload-entry:{id}"));
            "lua_eval"
        }
        Command::PluginReload {
            id,
            package,
            installed,
            ..
        } => {
            request["name"] = json!(id);
            if let Some(path) = package {
                let bundle = Bundle::load(path)?;
                bundle.check_id(id)?;
                request["args"] = json!([bundle]);
            } else if let Some(store) = installed {
                let bundle = il2cpp_bridge::plugin::repository::installed_bundle(store, id)?;
                request["args"] = json!([bundle]);
            }
            "plugin_reload"
        }
        Command::PluginUnload { id } => {
            request["name"] = json!(id);
            "plugin_unload"
        }
        Command::PluginSync { server, public_key } => {
            let (payload, pin) = catalog::fetch(server, public_key)?;
            request["args"] = json!([pin]);
            request["code"] = json!(payload);
            "plugin_sync"
        }
        Command::PluginRepo { .. }
        | Command::PluginConfig { .. }
        | Command::PluginCheck { .. }
        | Command::PluginKeygen { .. }
        | Command::PluginSign { .. } => unreachable!("offline plugin CLI"),
        Command::Network { action } => {
            let (name, payload) = match action {
                NetworkCommand::Start => ("start", json!({})),
                NetworkCommand::Stop => ("stop", json!({})),
                NetworkCommand::Status => ("status", json!({})),
                NetworkCommand::List {
                    limit,
                    since,
                    filter,
                } => ("list", json!({"limit":limit,"since":since,"filter":filter})),
                NetworkCommand::Detail { seq, preview_bytes } => {
                    ("detail", json!({"seq":seq,"previewBytes":preview_bytes}))
                }
                NetworkCommand::Clear => ("clear", json!({})),
                NetworkCommand::Export {
                    format,
                    directory,
                    output,
                } => (
                    "export",
                    json!({"format":format,"directory":directory,"path":output}),
                ),
            };
            request["name"] = json!(name);
            request["args"] = json!([payload]);
            "network"
        }
        Command::Events {
            limit,
            since,
            plugin,
            kind,
        } => {
            if let Some(limit) = limit {
                request["limit"] = json!(limit);
            }
            if let Some(since) = since {
                request["since"] = json!(since);
            }
            if let Some(plugin) = plugin {
                request["name"] = json!(plugin);
            }
            if let Some(kind) = kind {
                request["kind"] = json!(kind);
            }
            "events"
        }
        Command::Host { .. }
        | Command::Mcp { .. }
        | Command::ClientSolver { .. }
        | Command::SafeNetwork { .. } => {
            unreachable!("Host / MCP / 客户端求解在上面提前处理")
        }
        Command::Raw { json } => {
            let mut value: Value = dtnext_json::from_str(json)
                .map_err(|err| anyhow::anyhow!("请求不是合法 JSON：{err}"))?;
            if value.get("op").is_none() {
                bail!("请求缺少 op");
            }
            if value.get("id").is_none() {
                value["id"] = json!(1);
            }
            request = value;
            "raw"
        }
    };
    if op != "raw" {
        request["op"] = json!(op);
    }

    let line = serde_json::to_string(&request)?;
    let response = exchange_json(&cli.pipe, &line)?;
    let ok = response.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let output = if cli.quiet {
        response.get("data").cloned().unwrap_or(Value::Null)
    } else {
        response.clone()
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    if !ok {
        let message = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("未知错误");
        bail!("{message}");
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("il2cpp-bridge", main_inner)
}
