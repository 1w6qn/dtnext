use super::jobs::{call_automation, CallContext, JobFailure, native_request};
use super::protocol::bounded_error;
use super::*;

/// Execute one bounded command on the local client's main thread. The
/// transport receipt acknowledges the command, not the battle result.
pub fn client_solver_command(pipe: &str, params: Value) -> Result<Value> {
    let transport = PipeTransport(pipe.to_owned());
    let cancelled = Arc::new(AtomicBool::new(false));
    let context = CallContext::new(Duration::from_secs(10), cancelled);
    call_automation("client_solver_probe", params, &transport, &context)
}

pub(super) fn run_tool(
    tool: &Tool,
    mut arguments: Value,
    transport: &dyn Transport,
    cancelled: Arc<AtomicBool>,
) -> Result<Value> {
    if !tool.player_allowed(&arguments) {
        bail!("此入口仅允许读取或预览。请通过 task_catalog → task_propose 生成草案，由玩家在本机工具箱确认。");
    }
    let timeout = arguments["timeout_ms"].as_u64().unwrap_or(15000);
    arguments
        .as_object_mut()
        .context("Tool arguments must be an object")?
        .remove("timeout_ms");
    let context = CallContext::new(Duration::from_millis(timeout), cancelled);
    match tool.route {
        Route::Automation(command) => call_automation(command, arguments, transport, &context),
        Route::Wait => {
            let interval = arguments["interval_ms"].as_u64().unwrap_or(100);
            arguments.as_object_mut().unwrap().remove("interval_ms");
            let mut checks = 0u64;
            loop {
                let remaining = context.remaining();
                if remaining.is_zero() {
                    return Ok(json!({"pass":false,"timedOut":true,"checks":checks,"items":[]}));
                }
                let one_check = CallContext {
                    deadline: context.deadline,
                    cancelled: context.cancelled.clone(),
                };
                let queried = call_automation("ui_check", arguments.clone(), transport, &one_check);
                let mut value = match queried {
                    Ok(value) => value,
                    Err(err)
                        if context.remaining().is_zero()
                            && !context.cancelled.load(Ordering::Acquire) =>
                    {
                        return Ok(
                            json!({"pass":false,"timedOut":true,"checks":checks,"error":err.to_string(),"items":[]}),
                        );
                    }
                    Err(err) => return Err(err),
                };
                checks += 1;
                if value["pass"] == true {
                    value["timedOut"] = false.into();
                    value["checks"] = checks.into();
                    return Ok(value);
                }
                if context.remaining() <= Duration::from_millis(interval) {
                    let _ = context.pause(context.remaining());
                    context
                        .cancelled
                        .load(Ordering::Acquire)
                        .then(|| anyhow!("Request cancelled"))
                        .map_or(Ok(()), Err)?;
                    value["timedOut"] = true.into();
                    value["checks"] = checks.into();
                    return Ok(value);
                }
                context.pause(Duration::from_millis(interval))?;
            }
        }
        Route::Raw => native_request(transport, arguments["request"].clone(), &context),
        Route::Bridge(op) => {
            let mut request = arguments;
            request["op"] = op.into();
            match op {
                "string_new" | "hook_method" => {
                    let text = request
                        .as_object_mut()
                        .unwrap()
                        .remove("text")
                        .unwrap_or(Value::Null);
                    request["name"] = text;
                }
                "events" => {
                    if let Some(plugin) = request.as_object_mut().unwrap().remove("plugin") {
                        request["name"] = plugin;
                    }
                }
                "network" => {
                    let action = request
                        .as_object_mut()
                        .unwrap()
                        .remove("action")
                        .unwrap_or_else(|| "status".into());
                    let payload = request
                        .as_object_mut()
                        .unwrap()
                        .remove("payload")
                        .unwrap_or_else(|| json!({}));
                    request["name"] = action;
                    request["args"] = json!([payload]);
                }
                "invoke" => {
                    if request.get("argc").is_none() {
                        request["argc"] = request["args"].as_array().map_or(0, Vec::len).into();
                    }
                }
                _ => {}
            }
            native_request(transport, request, &context)
        }
    }
}

pub(super) fn tool_response(outcome: Result<Value>) -> Value {
    match outcome {
        Ok(value) => {
            let encoded = match serde_json::to_string(&value) {
                Ok(encoded) => encoded,
                Err(err) => return tool_response(Err(err.into())),
            };
            if encoded.len() > MAX_RESULT_BYTES {
                return tool_response(Err(anyhow!("Tool result exceeds 1 MiB; narrow the query rather than relying on truncated state")));
            }
            let structured = if value.is_object() {
                value
            } else {
                json!({"value":value})
            };
            json!({"content":[{"type":"text","text":encoded}],"structuredContent":structured,"isError":false})
        }
        Err(err) => {
            let message = bounded_error(&format!("{err:#}"));
            let mut structured = json!({"error":message});
            if let Some(job) = err.downcast_ref::<JobFailure>() {
                structured["job"] = job.0.clone();
            }
            json!({"content":[{"type":"text","text":message}],"structuredContent":structured,"isError":true})
        }
    }
}
