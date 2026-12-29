use serde_json::{json, Map, Value};

#[derive(Clone, Copy)]
pub(super) enum Route {
    Automation(&'static str),
    Bridge(&'static str),
    Wait,
    Raw,
}

pub(super) struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
    pub route: Route,
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
}

impl Tool {
    fn new(
        name: &'static str,
        description: &'static str,
        mut schema: Value,
        route: Route,
        read_only: bool,
        destructive: bool,
        idempotent: bool,
    ) -> Self {
        schema["properties"]["timeout_ms"] = json!({"type":"integer","minimum":100,"maximum":60000,"default":15000,"description":"Overall call deadline in milliseconds; does not roll back operations already started."});
        Self {
            name,
            description,
            schema,
            route,
            read_only,
            destructive,
            idempotent,
        }
    }
    // Listing and invocation share the same boundary. A draft is the only
    // externally writable object. Local CLI / player controls are separate.
    fn player_visible(&self) -> bool {
        self.read_only || matches!(self.route, Route::Automation("task_propose"))
    }

    pub(super) fn player_allowed(&self, args: &Value) -> bool {
        if !self.player_visible() {
            return false;
        }
        match self.route {
            Route::Automation("recruit_auto") => preview_only(args),
            Route::Automation("maa_task") => player_maa(args),
            Route::Automation("plugin_action") => {
                args.get("payload").is_none()
                    && matches!(
                        (args["id"].as_str(), args["key"].as_str()),
                        (Some("stronghold-helper"), Some("predict"))
                            | (
                                Some("maa"),
                                Some(
                                    "maaShiftStatus"
                                        | "maaRerunStatus"
                                        | "maaParadoxStatus"
                                        | "maaParadoxInspect"
                                        | "maaCloseStatus"
                                        | "maaThemeStatus"
                                        | "maaRecruitPreview"
                                )
                            )
                    )
            }
            Route::Bridge("network") => {
                matches!(args["action"].as_str(), None | Some("status" | "list" | "detail"))
            }
            Route::Raw => false,
            _ => true,
        }
    }

    pub fn json(&self) -> Value {
        let description = if matches!(self.route, Route::Bridge(_) | Route::Raw) {
            format!("{} Native transport exchanges have a 500 ms I/O bound so cancellation remains responsive. A timeout does not undo a native operation already accepted; never automatically retry a mutating call.", self.description)
        } else {
            self.description.to_owned()
        };
        json!({"name":self.name,"description":description,"inputSchema":self.schema,
            "annotations":{"readOnlyHint":self.read_only,"destructiveHint":self.destructive,"idempotentHint":self.idempotent,"openWorldHint":!self.read_only}})
    }
}

fn preview_only(args: &Value) -> bool {
    args.get("dryRun").is_none_or(|v| v.as_bool() == Some(true))
}

// No broad "status" fallback: some tasks start work when action is absent.
// Only these existing read paths and explicit no-submit previews are public.
fn player_maa(args: &Value) -> bool {
    if !preview_only(args) || args.get("confirm").is_some_and(|v| v.as_bool() != Some(false)) {
        return false;
    }
    matches!(
        (args["task"].as_str(), args["action"].as_str()),
        (Some("Depot" | "OperBox"), None)
            | (Some("Recruit"), None | Some("slots" | "status"))
            | (Some("Paradox"), None | Some("inspect" | "status"))
            | (Some("CloseDown"), None | Some("start" | "status"))
            | (Some("Fight"), Some("report" | "status"))
            | (Some("SwitchTheme"), Some("list" | "status"))
            | (Some("RerunMissions"), Some("status"))
            | (Some("Mall"), Some("list" | "status" | "friends" | "credit_status" | "batch_start"))
            | (Some("Infrast"), Some("inspect" | "status" | "shift_status" | "presets" | "refill" | "use_preset"))
            | (Some("OperProgress"), None | Some("inspect" | "status" | "plan_status" | "level_up" | "evolve" | "upgrade_skill"))
    )
}

fn object(fields: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let properties: Map<String, Value> = fields
        .into_iter()
        .map(|(name, schema)| (name.to_owned(), schema))
        .collect();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
fn string(max: usize) -> Value {
    json!({"type":"string","minLength":1,"maxLength":max,"x-maxBytes":max})
}
fn text(max: usize) -> Value {
    json!({"type":"string","maxLength":max,"x-maxBytes":max})
}
fn integer(min: i64, max: i64) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max})
}
fn boolean() -> Value {
    json!({"type":"boolean"})
}
fn names(values: &[&str]) -> Value {
    json!({"type":"string","enum":values})
}
fn pointer() -> Value {
    json!({"anyOf":[{"type":"integer","minimum":0},{"type":"string","minLength":1,"maxLength":18,"x-pointer":true}],"description":"Object/class address as a hexadecimal string, or an unsigned integer. Prefer strings to avoid precision loss."})
}
fn scalar() -> Value {
    json!({"anyOf":[{"type":"boolean"},{"type":"integer"},{"type":"string","maxLength":524288,"x-maxBytes":524288}]})
}
fn array(item: Value, max: usize) -> Value {
    json!({"type":"array","items":item,"maxItems":max})
}
fn hotkey_key() -> Value {
    names(&crate::plugin::hotkeys::DEFINITIONS.map(|(key, _, _)| key))
}
fn selector() -> Value {
    object(
        vec![
            ("path", string(2048)),
            ("instance_id", integer(i32::MIN.into(), i32::MAX.into())),
            ("name", string(256)),
            ("text", text(4096)),
            ("exact", boolean()),
        ],
        &[],
    )
}
fn ui_fields() -> Vec<(&'static str, Value)> {
    vec![
        ("selector", selector()),
        ("path", string(2048)),
        ("name", string(256)),
        ("text", text(4096)),
        ("exact", boolean()),
        ("include_inactive", boolean()),
        ("limit", integer(1, 200)),
        ("max_nodes", integer(1, 5000)),
        ("max_depth", integer(0, 24)),
        ("root", string(2048)),
    ]
}
fn hit_test_fields() -> Vec<(&'static str, Value)> {
    let mut fields = ui_fields();
    fields.push(("hit_test", json!({"type":"boolean","description":"Raycast the selected rectangle center. Reads report hit.path, hit.receiver and hit.hittable. Clicks require a matching receiver."})));
    fields
}
fn check_fields() -> Vec<(&'static str, Value)> {
    vec![
        (
            "items",
            json!({"type":"array","minItems":1,"maxItems":50,"items":object(vec![
        ("selector",selector()),("exists",boolean()),("active",boolean()),("text",text(4096)),("text_contains",text(4096)),("interactable",boolean()),("hittable",boolean()),("value",json!({}))
    ], &["selector"])}),
        ),
        ("max_nodes", integer(1, 5000)),
        ("max_depth", integer(0, 24)),
        ("root", string(2048)),
    ]
}

pub(super) fn specs() -> Vec<Tool> {
    let mut out = Vec::new();
    out.push(Tool::new(
        "game_capabilities",
        "Read the underlying runtime capabilities. For the smaller set of player-facing actions use task_catalog; tools/list is authoritative for MCP.",
        object(vec![], &[]),
        Route::Automation("capabilities"),
        true,
        false,
        true,
    ));
    let auto: Vec<(&str,&str,Vec<(&str,Value)>,Vec<&str>,bool,bool,bool)> = vec![
        ("task_catalog","Discover curated player actions, manual paths, impact and prerequisites. Does not execute actions.",vec![],vec![],true,false,true),
        ("task_propose","Propose one catalog action for review in the in-game task queue. No execution or remote approval; reuse requestId for the same proposal only.",vec![("capability",string(48)),("requestId",string(64))],vec!["capability","requestId"],false,false,true),
        ("task_receipts","Read human-readable task receipts. Submission and client execution are not final confirmation.",vec![("ticket",integer(1,2147483647))],vec![],true,false,true),
        ("blackstream_map","Read the current Blackstream (rogue_6) map layer, recognize its construction template, and return a marked grid, node distances and route summary. Read-only.",vec![],vec![],true,false,true),
        ("run_state","Read the current roguelike run: theme/mode, HP, shield, gold, population, level, zone/cursor, map counts, inventory/troop counts, grid-zone step, weather, vehicle and construction template. Read-only.",vec![],vec![],true,false,true),
        ("player_state","Read the local player's status, inventory summary, roster, recruitment slots and check-in availability. Read-only.",vec![("limit",integer(0,24))],vec![],true,false,true),
        ("alert_state","Read actionable account alerts: sanity full, check-in available, and recruitment slot counts. Read-only.",vec![],vec![],true,false,true),
        ("game_state","Read structured scene, battle, manager and UI state without screenshots.",vec![],vec![],true,false,true),
        ("plugin_list","Read all managed plugins, configurations, settings and errors.",vec![],vec![],true,false,true),
        ("plugin_set_enabled","Enable or disable an existing plugin through its native manager lifecycle.",vec![("id",string(128)),("enabled",boolean())],vec!["id","enabled"],false,false,true),
        ("plugin_set_option","Persist one plugin option and apply it through the manager. One-shot actions are rejected.",vec![("id",string(128)),("key",string(128)),("value",scalar())],vec!["id","key","value"],false,false,true),
        ("plugin_action","Read a plugin status or preview. Use predict only with stronghold-helper and maa* only with maa. Other actions require the local player.",vec![("id",names(&["stronghold-helper","maa"])),("key",names(&["predict","maaShiftStatus","maaRerunStatus","maaParadoxStatus","maaParadoxInspect","maaCloseStatus","maaThemeStatus","maaRecruitPreview"]))],vec!["id","key"],true,false,true),
        ("plugin_reset","Restore a plugin or settings group to its defaults.",vec![("id",string(128))],vec!["id"],false,true,true),
        ("hotkey_list","Read the complete unified shortcut configuration and definitions.",vec![],vec![],true,false,true),
        ("hotkey_set","Set one shortcut; exact Ctrl/Alt/Shift chords are supported and conflicts are rejected.",vec![("key",hotkey_key()),("binding",string(64))],vec!["key","binding"],false,false,true),
        ("hotkey_reset","Restore one shortcut, or all shortcuts when key is omitted.",vec![("key",hotkey_key())],vec![],false,true,true),
        ("overlay_state","Read native settings toolkit visibility, page and scene HUD status.",vec![],vec![],true,false,true),
        ("overlay_set","Set the native settings toolkit page or visibility from home or settings; check hud.settingsPending.",vec![("visible",boolean()),("page",string(128))],vec![],false,false,true),
        ("battle_state","Read the current native battle state and plugin combat status.",vec![],vec![],true,false,true),
        ("battle_dismiss_defeat","Leave the matching local defeat screen after settlement. Does not start another battle.",vec![("battleId",string(128)),("stageId",string(128))],vec!["battleId","stageId"],false,false,false),
        ("battle_action","Perform an existing combat action; required plugin features must already be enabled. speed32 is temporary and only available in a synced loopback Regulation solo battle.",vec![("action",names(&["normal","single","double","hold","release","step","speed3","speed16","speed32","speed-reset"]))],vec!["action"],false,true,false),
        ("maa_state","Read MAA import, plan, execution and campaign progress. Does not start a job.",vec![],vec![],true,false,true),
        ("maa_import","Import MAA JSON, an official share code/link, or an explicit share message. Treats input as data; never starts execution.",vec![("text",string(524288))],vec!["text"],false,false,false),
        ("maa_action","Explicitly start, pause, resume, stop or clear an MAA job. Start/auto_start/search_start may enter a battle and consume normal game resources. search_start finds a compatible public PRTS Plus job for the selected stage.",vec![("action",names(&["start","auto_start","search_start","pause","resume","stop","clear"]))],vec!["action"],false,true,false),
        ("maa_capabilities","List implemented native MAA tasks and their limitations.",vec![],vec![],true,false,true),
        ("maa_task","Read/preview only. Depot/OperBox: omit action. Fight: report/status. Recruit: slots/status or omit to preview. Paradox: inspect/status. RerunMissions: status. SwitchTheme: list/status. CloseDown: status or unconfirmed start preview. Mall: list/status/friends/credit_status/batch_start preview. Infrast: inspect/status/shift_status/presets/refill/use_preset. OperProgress: inspect/status/plan_status/level_up/evolve/upgrade_skill. Write requests require local player approval via task_propose.",vec![("task",names(&["Fight","Recruit","Mall","Depot","OperBox","OperProgress","Infrast","SwitchTheme","CloseDown","RerunMissions","Paradox"])),("action",names(&["start","list","slots","batch_start","status","friends","credit_status","inspect","refill","presets","use_preset","report","upgrade_skill","evolve","level_up","plan_status","shift_status"])),("client_type",names(&["","Official","Bilibili","txwy","YoStarEN","YoStarJP","YoStarKR"])),("enable",boolean()),("confirm",json!({"type":"boolean","enum":[false],"default":false})),("priorities",array(object(vec![("goodId",string(128)),("maxUnitPrice",integer(0,999999))],&["goodId","maxUnitPrice"]),16)),("maxSpend",integer(0,999999)),("reserve",integer(0,999999)),("roomSlotId",string(128)),("recipeId",string(128)),("targetCount",integer(1,99)),("presetIndex",integer(0,31)),("dryRun",json!({"type":"boolean","enum":[true],"default":true})),("durationSeconds",integer(3600,32400)),("minRarity",integer(3,6)),("operatorId",string(128)),("instanceId",integer(1,2147483647)),("skillRank",integer(2,7)),("targetElite",integer(1,2)),("targetLevel",integer(2,100)),("expectedElite",integer(0,2)),("maxGold",integer(0,999999)),("materialCaps",json!({"type":"object","minProperties":1,"maxProperties":16,"additionalProperties":integer(1,999999)})),("offset",integer(0,4096)),("limit",integer(1,256))],vec!["task"],true,false,true),
        ("stronghold_state","Read a bounded AutoChess scene snapshot and explicitly approximate current-unit attrition forecast. This is not a native simulation or calibrated win probability.",vec![],vec![],true,false,true),
        ("battle_skill_stats","Read per-cast skill-window damage, healing, kills, duration and average/peak rates; newest first.",vec![("offset",integer(0,512)),("limit",integer(1,64))],vec![],true,false,true),
        ("battle_stats","Read the current or last battle damage and healing totals, shares, average and one-battle-second peak DPS/HPS. Partial observations are flagged.",vec![("order",names(&["damage","healing"])),("offset",integer(0,256)),("limit",integer(1,64))],vec![],true,false,true),
        ("rng_state","Read the selected battle RNG stream, prediction rows and edit permissions.",vec![],vec![],true,false,true),
        ("rng_action","Use an existing RNG action; editing still requires the battle to be paused and RNG editing enabled.",vec![("action",names(&["checkpoint","copy","restore","advance","reseed","paste"]))],vec!["action"],false,true,false),
        ("recruit_state","Read structured public-recruitment helper context and current calculations.",vec![],vec![],true,false,true),
        ("recruit_calculate","Calculate recruitment combinations using current native data. tagIds and durationSeconds must be supplied together, or both omitted to use the current recruitment panel. Does not submit recruitment.",vec![("tagIds",array(json!({"anyOf":[{"type":"string","minLength":1,"maxLength":10,"x-tagId":true},{"type":"integer","minimum":1,"maximum":2147483647}]}),5)),("selectedTagIds",array(json!({"anyOf":[{"type":"string","minLength":1,"maxLength":10,"x-tagId":true},{"type":"integer","minimum":1,"maximum":2147483647}]}),3)),("durationSeconds",integer(0,86400))],vec![],true,false,true),
        ("recruit_auto","Preview the current recruitment tag combination without selecting tags or spending permits. For manual steps use task_catalog.",vec![("dryRun",json!({"type":"boolean","enum":[true],"default":true})),("durationSeconds",integer(3600,32400)),("minRarity",integer(3,6))],vec![],true,false,true),
        ("story_skip","Set the running AVG story controller to native QUICK_PLAY, or restore the mode it had before this call. Requires an active story; choices and story progress still follow the game's own rules.",vec![("enabled",boolean())],vec!["enabled"],false,true,true),
        ("story_state","Read whether an AVG story is running and which native auto mode it uses. Does not change playback.",vec![],vec![],true,false,true),
        ("mission_claim","Submit the native auto-confirm request for completed daily, weekly or main missions. Does not navigate the mission UI; reward settlement follows the server's normal response.",vec![("kind",names(&["daily","weekly","main"]))],vec!["kind"],false,true,false),
        ("mail_action","Invoke the native receive-all or remove-all action on an open mail screen. It does not open the mailbox or choose individual mails.",vec![("action",names(&["receive_all","remove_all"]))],vec!["action"],false,true,false),
        ("checkin_claim","Submit the native check-in request while the check-in screen is open. The client method is private; its visibility and behavior may change between client versions.",vec![],vec![],false,false,true),
    ];
    for (name, description, fields, required, read, destructive, idempotent) in auto {
        let mut schema = object(fields, &required);
        if name == "recruit_calculate" {
            schema["dependentRequired"] =
                json!({"tagIds":["durationSeconds"],"durationSeconds":["tagIds"]});
        }
        out.push(Tool::new(
            name,
            description,
            schema,
            Route::Automation(name),
            read,
            destructive,
            idempotent,
        ));
    }
    for (name, description) in [
        ("ui_texts","Read bounded visible native UI text and exact object paths."),
        ("ui_find","Find native UI objects by path, name or text, including inactive objects when requested. Pair a result's instanceId with its path as selector.instance_id and selector.path to target that instance."),
        ("ui_find_text","Find native UI objects by text and return structured component state."),
        ("ui_tree","Read a bounded native UI hierarchy with paths, depth and component state."),
    ] { out.push(Tool::new(name,description,object(hit_test_fields(),&[]),Route::Automation(name),true,false,true)); }
    let mut click_fields = hit_test_fields();
    click_fields.push(("hit_from", selector()));
    out.push(Tool::new("ui_click","Invoke a native Button or Toggle. With hit_test enabled, also support IPointerClickHandler and require the raycast to reach the selected receiver. Optionally set hit_from to a unique selector whose center is used instead of the target center. Ambiguous or disabled targets are rejected.",object(click_fields,&[]),Route::Automation("ui_click"),false,true,false));
    let mut fields = ui_fields();
    fields.push(("value", text(524288)));
    out.push(Tool::new(
        "ui_set_text",
        "Set the unique native input field matching a selector without sending keyboard events.",
        object(fields, &["value"]),
        Route::Automation("ui_set_text"),
        false,
        false,
        true,
    ));
    let mut fields = ui_fields();
    fields.push(("vertical", json!({"type":"number","minimum":0,"maximum":1})));
    fields.push((
        "horizontal",
        json!({"type":"number","minimum":0,"maximum":1}),
    ));
    out.push(Tool::new(
        "ui_scroll",
        "Set the unique native ScrollRect normalized position without screen-coordinate gestures.",
        object(fields, &[]),
        Route::Automation("ui_scroll"),
        false,
        false,
        true,
    ));
    out.push(Tool::new(
        "ui_check",
        "Assert a bounded group of native UI facts and report each failure structurally.",
        object(check_fields(), &["items"]),
        Route::Automation("ui_check"),
        true,
        false,
        true,
    ));
    let mut fields = check_fields();
    fields.push(("interval_ms", integer(50, 1000)));
    out.push(Tool::new("ui_wait","Wait for structured UI assertions outside the Unity thread. A condition timeout returns pass=false,timedOut=true.",object(fields,&["items"]),Route::Wait,true,false,true));

    let mut direct = |name, description, op, fields, required, read, destructive, idempotent| {
        out.push(Tool::new(
            name,
            description,
            object(fields, required),
            Route::Bridge(op),
            read,
            destructive,
            idempotent,
        ));
    };
    direct(
        "bridge_ping",
        "Check whether the injected native bridge is reachable.",
        "ping",
        vec![],
        &[],
        true,
        false,
        true,
    );
    direct(
        "bridge_info",
        "Read IL2CPP bridge runtime information.",
        "info",
        vec![],
        &[],
        true,
        false,
        true,
    );
    direct(
        "bridge_help",
        "Read supported native bridge operations.",
        "help",
        vec![],
        &[],
        true,
        false,
        true,
    );
    direct(
        "il2cpp_find_class",
        "Resolve a native IL2CPP class by namespace and type name.",
        "find_class",
        vec![
            ("namespace", text(256)),
            ("name", string(256)),
            ("image", string(256)),
        ],
        &["name"],
        true,
        false,
        true,
    );
    direct(
        "il2cpp_fields",
        "Enumerate native IL2CPP fields.",
        "fields",
        vec![("class", pointer())],
        &["class"],
        true,
        false,
        true,
    );
    direct(
        "il2cpp_find_field",
        "Resolve one native field.",
        "find_field",
        vec![("class", pointer()), ("field", string(256))],
        &["class", "field"],
        true,
        false,
        true,
    );
    direct(
        "il2cpp_read_field",
        "Read a native instance or static field.",
        "read_field",
        vec![
            ("class", pointer()),
            ("field", string(256)),
            ("object", pointer()),
        ],
        &["class", "field"],
        true,
        false,
        true,
    );
    direct(
        "il2cpp_write_field",
        "Write raw bytes to a native field. Expert operation; may affect the current game state.",
        "write_field",
        vec![
            ("class", pointer()),
            ("field", string(256)),
            ("object", pointer()),
            ("hex", string(131072)),
        ],
        &["class", "field", "hex"],
        false,
        true,
        true,
    );
    direct(
        "il2cpp_find_method",
        "Resolve a native method by name and parameter count.",
        "find_method",
        vec![
            ("class", pointer()),
            ("method", string(256)),
            ("argc", integer(0, 32)),
        ],
        &["class", "method"],
        true,
        false,
        true,
    );
    direct("il2cpp_invoke","Invoke a native method through IL2CPP. Expert operation; callers are responsible for thread-safe method selection.","invoke",vec![("class",pointer()),("method",string(256)),("object",pointer()),("argc",integer(0,32)),("args",array(json!({}),32))],&["class","method"],false,true,false);
    direct(
        "il2cpp_read_string",
        "Read a native System.String.",
        "read_string",
        vec![("object", pointer())],
        &["object"],
        true,
        false,
        true,
    );
    direct(
        "il2cpp_object_new",
        "Allocate a native IL2CPP instance without running its constructor.",
        "object_new",
        vec![("class", pointer())],
        &["class"],
        false,
        false,
        false,
    );
    direct(
        "il2cpp_string_new",
        "Allocate a native System.String.",
        "string_new",
        vec![("text", text(524288))],
        &["text"],
        false,
        false,
        false,
    );
    direct(
        "il2cpp_hook_method",
        "Install a supported native return-string hook.",
        "hook_method",
        vec![
            ("class", pointer()),
            ("method", string(256)),
            ("argc", integer(0, 32)),
            ("text", text(65536)),
            ("call_original", boolean()),
        ],
        &["class", "method", "text"],
        false,
        true,
        false,
    );
    direct(
        "il2cpp_unhook_method",
        "Restore a method changed by the bridge hook facility.",
        "unhook_method",
        vec![
            ("class", pointer()),
            ("method", string(256)),
            ("argc", integer(0, 32)),
        ],
        &["class", "method"],
        false,
        true,
        true,
    );
    direct(
        "il2cpp_hook_capture",
        "Capture a native instance pointer while preserving the original method by default.",
        "hook_capture",
        vec![
            ("class", pointer()),
            ("method", string(256)),
            ("argc", integer(0, 32)),
            ("call_original", boolean()),
        ],
        &["class", "method"],
        false,
        true,
        false,
    );
    direct(
        "il2cpp_captured",
        "Read pointers observed by capture hooks.",
        "captured",
        vec![],
        &[],
        true,
        false,
        true,
    );
    direct(
        "il2cpp_read_object",
        "Read all supported fields of one native instance.",
        "read_object",
        vec![("class", pointer()), ("object", pointer())],
        &["class", "object"],
        true,
        false,
        true,
    );
    direct(
        "bridge_plugins",
        "Read loaded native, Lua and dynamic plugin identities.",
        "plugins",
        vec![],
        &[],
        true,
        false,
        true,
    );
    let events = vec![
        ("limit", integer(1, 1000)),
        ("since", integer(0, i64::MAX)),
        ("plugin", string(128)),
        ("kind", string(128)),
    ];
    direct(
        "game_logs",
        "Read incremental structured plugin events with sequence numbers.",
        "events",
        events.clone(),
        &[],
        true,
        false,
        true,
    );
    direct(
        "bridge_events",
        "Read incremental native plugin events.",
        "events",
        events,
        &[],
        true,
        false,
        true,
    );
    direct(
        "bridge_enemy_hp",
        "Enable the bridge enemy-health plugin.",
        "enemy_hp",
        vec![],
        &[],
        false,
        false,
        true,
    );
    direct(
        "bridge_enemy_hp_uninstall",
        "Disable the bridge enemy-health plugin.",
        "enemy_hp_uninstall",
        vec![],
        &[],
        false,
        false,
        true,
    );
    direct("bridge_lua_eval","Queue a Lua debug chunk on the game thread. Returns queued=true; this is not a completed execution result. Immediate/cross-thread evaluation is unavailable here.","lua_eval",vec![("code",string(524288)),("chunk",string(256))],&["code"],false,true,false);
    direct(
        "bridge_lua_status",
        "Read Lua queue, hook, environment and execution counters.",
        "lua_status",
        vec![],
        &[],
        true,
        false,
        true,
    );
    direct(
        "bridge_lua_uninstall",
        "Uninstall the bridge Lua hooks and cancel pending runtime jobs.",
        "lua_uninstall",
        vec![],
        &[],
        false,
        true,
        true,
    );
    direct(
        "bridge_trace_hooks",
        "List native trace hooks owned by the bridge.",
        "trace_hooks",
        vec![],
        &[],
        true,
        false,
        true,
    );
    direct(
        "bridge_trace_unhook_all",
        "Restore all bridge trace hooks.",
        "trace_unhook_all",
        vec![],
        &[],
        false,
        true,
        true,
    );
    direct(
        "bridge_overlay",
        "Read the native overlay driver status.",
        "overlay",
        vec![],
        &[],
        true,
        false,
        true,
    );
    direct(
        "bridge_overlay_toggle",
        "Toggle inline scene information, or return from the toolkit to native settings (F8).",
        "overlay_toggle",
        vec![],
        &[],
        false,
        false,
        false,
    );
    direct(
        "bridge_overlay_clear",
        "Clear the plugin-terminal log view.",
        "overlay_clear",
        vec![],
        &[],
        false,
        true,
        true,
    );
    direct("network_monitor","Read existing monitor state only; control and export require the local player.","network",vec![
        ("action",names(&["status","list","detail"])),
        ("payload",object(vec![("limit",integer(1,500)),("since",integer(0,i64::MAX)),("seq",integer(1,i64::MAX)),("filter",text(4096))],&[]))
    ],&[],true,false,true);
    let raw = object(
        vec![
            (
                "op",
                names(&[
                    "ping",
                    "help",
                    "info",
                    "find_class",
                    "fields",
                    "find_field",
                    "read_field",
                    "write_field",
                    "find_method",
                    "invoke",
                    "read_string",
                    "object_new",
                    "string_new",
                    "hook_method",
                    "unhook_method",
                    "hook_capture",
                    "captured",
                    "read_object",
                    "plugins",
                    "events",
                    "enemy_hp",
                    "enemy_hp_uninstall",
                    "lua_eval",
                    "lua_status",
                    "lua_uninstall",
                    "trace_hooks",
                    "trace_unhook_all",
                    "overlay",
                    "overlay_toggle",
                    "overlay_clear",
                    "network",
                    "automation",
                ]),
            ),
            ("class", pointer()),
            ("object", pointer()),
            ("field", string(256)),
            ("method", string(256)),
            ("name", text(65536)),
            ("namespace", text(256)),
            ("image", string(256)),
            ("argc", integer(0, 32)),
            ("hex", string(131072)),
            ("args", array(json!({}), 32)),
            ("call_original", boolean()),
            ("limit", integer(0, 1000)),
            ("since", integer(0, i64::MAX)),
            ("kind", string(128)),
            ("code", string(524288)),
            ("chunk", string(256)),
        ],
        &["op"],
    );
    out.push(Tool::new("bridge_request","Send any supported native bridge request as structured JSON. No arbitrary shell or cross-thread Lua execution. Prefer the named tools when available.",object(vec![("request",raw)],&["request"]),Route::Raw,false,true,false));
    out.retain(Tool::player_visible);
    out
}
