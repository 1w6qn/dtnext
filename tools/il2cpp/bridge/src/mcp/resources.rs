use super::jobs::{call_automation, CallContext};
use super::*;

pub(super) const RESOURCE_URIS: [&str; 4] = [
    "dtnext://capabilities",
    "dtnext://state",
    "dtnext://plugins",
    "dtnext://hotkeys",
];

pub(super) fn resource_catalog() -> Value {
    json!({"resources":[
        {"uri":RESOURCE_URIS[0],"name":"capabilities","description":"Typed MCP tool catalog and protocol limits","mimeType":"application/json"},
        {"uri":RESOURCE_URIS[1],"name":"game-state","description":"Current structured game state","mimeType":"application/json"},
        {"uri":RESOURCE_URIS[2],"name":"plugins","description":"Managed plugin configuration and health","mimeType":"application/json"},
        {"uri":RESOURCE_URIS[3],"name":"hotkeys","description":"Unified plugin shortcut definitions and values","mimeType":"application/json"}
    ]})
}

pub(super) fn read_resource(
    uri: &str,
    transport: &dyn Transport,
    cancelled: Arc<AtomicBool>,
) -> Result<Value> {
    let value = if uri == RESOURCE_URIS[0] {
        json!({"protocolVersions":PROTOCOLS,"limits":{"inputBytes":MAX_INPUT_BYTES,"resultBytes":MAX_RESULT_BYTES,"concurrentCalls":MAX_ACTIVE},"tools":tool_catalog()["tools"]})
    } else {
        let command = match uri {
            "dtnext://state" => "game_state",
            "dtnext://plugins" => "plugin_list",
            "dtnext://hotkeys" => "hotkey_list",
            _ => bail!("Unknown resource"),
        };
        call_automation(
            command,
            json!({}),
            transport,
            &CallContext::new(Duration::from_secs(15), cancelled),
        )?
    };
    let text = serde_json::to_string(&value)?;
    if text.len() > MAX_RESULT_BYTES {
        bail!("Resource exceeds 1 MiB; narrow the underlying query");
    }
    Ok(json!({"contents":[{"uri":uri,"mimeType":"application/json","text":text}]}))
}
