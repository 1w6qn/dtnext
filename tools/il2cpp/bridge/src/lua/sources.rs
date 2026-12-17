//! Compile-time Lua source inventory, in bootstrap dependency order.
//! Used by both Windows and Android. Runtime and child modules are not plugins.
pub(super) struct Source {
    pub name: &'static str,
    pub code: &'static str,
    pub is_entry: bool,
}

macro_rules! chunk {
    ($name:literal, $path:literal) => {
        Source {
            name: $name,
            code: include_str!(concat!("../../", $path)),
            is_entry: false,
        }
    };
}

macro_rules! plugin {
    ($id:literal) => {
        Source {
            name: $id,
            code: concat!(
                "return DTNEXT_MANAGER:Register((function()\n",
                include_str!(concat!("../../lua/builtin/", $id, "/main.lua")),
                "\nend)(), '", $id, "')",
            ),
            is_entry: true,
        }
    };
}

pub(super) const LUA_SOURCES: &[Source] = &[
    chunk!("battle-runtime", "lua/runtime/battle/core.lua"),
    chunk!(
        "stronghold-source",
        "lua/builtin/stronghold-helper/lua/stronghold_source.lua"
    ),
    chunk!(
        "stronghold-teammates",
        "lua/builtin/stronghold-helper/lua/stronghold_teammates.lua"
    ),
    chunk!(
        "stronghold-predictor",
        "lua/builtin/stronghold-helper/lua/stronghold_predictor.lua"
    ),
    chunk!(
        "stronghold-dashboard",
        "lua/builtin/stronghold-helper/lua/stronghold_dashboard.lua"
    ),
    chunk!("battle-rng-runtime", "lua/runtime/battle/rng.lua"),
    chunk!("maa-schema", "lua/builtin/maa/lua/maa_schema.lua"),
    chunk!("maa-runner", "lua/builtin/maa/lua/maa_runner.lua"),
    chunk!("maa-native", "lua/builtin/maa/lua/maa_native.lua"),
    chunk!("maa-navigation", "lua/builtin/maa/lua/maa_navigation.lua"),
    chunk!("maa-campaign", "lua/builtin/maa/lua/maa_campaign.lua"),
    chunk!("battle-ui", "lua/runtime/battle/ui.lua"),
    chunk!("trainer-runtime", "lua/builtin/battle/lua/trainer.lua"),
    chunk!("recruit-calculator", "lua/runtime/recruit/calculator.lua"),
    chunk!("recruit-source", "lua/runtime/recruit/source.lua"),
    chunk!("blackstream-data", "lua/runtime/automation/blackstream_data.lua"),
    chunk!("plugin-host", "lua/runtime/plugins/host.lua"),
    chunk!("manager", "lua/runtime/plugins/manager.lua"),
    chunk!("plugin-lifecycle", "lua/runtime/plugins/lifecycle.lua"),
    plugin!("local-service"),
    chunk!(
        "official-save",
        "lua/builtin/local-service/lua/official_save.lua"
    ),
    chunk!(
        "server-switch",
        "lua/builtin/local-service/lua/server_switch.lua"
    ),
    chunk!("ui-widgets", "lua/ui/widgets.lua"),
    chunk!("ui-pages", "lua/ui/pages.lua"),
    chunk!("ui-shortcuts", "lua/ui/shortcuts.lua"),
    chunk!("hud-layout", "lua/ui/hud_layout.lua"),
    chunk!("inline-hud", "lua/ui/inline_hud.lua"),
    chunk!("ui-overview", "lua/ui/overview.lua"),
    chunk!(
        "ui-network",
        "lua/builtin/network-monitor/lua/ui_network.lua"
    ),
    chunk!("ui-battle", "lua/builtin/battle/lua/ui_rng.lua"),
    chunk!("ui-combat-stats", "lua/builtin/battle/presentation/stats.lua"),
    chunk!("ui-battle-buffs", "lua/builtin/battle/lua/ui_battle_buffs.lua"),
    chunk!(
        "ui-battle-timeline",
        "lua/builtin/battle/presentation/timeline.lua"
    ),
    chunk!("ui-battle-video", "lua/builtin/battle/presentation/video.lua"),
    chunk!("ui-maa", "lua/builtin/maa/lua/ui_maa.lua"),
    chunk!(
        "ui-stronghold",
        "lua/builtin/stronghold-helper/lua/ui_stronghold.lua"
    ),
    chunk!("ui-local", "lua/ui/local_panels.lua"),
    chunk!("ui-server-console", "lua/ui/server_console.lua"),
    chunk!("ui-window", "lua/ui/window.lua"),
    chunk!("overlay", "lua/ui/overlay.lua"),
    plugin!("unity-log"),
    chunk!("enemy-hp", "lua/builtin/battle/lua/enemy_hp.lua"),
    plugin!("friend-login-time"),
    plugin!("frame-rate"),
    chunk!("battle-tools", "lua/builtin/battle/lua/battle_tools.lua"),
    chunk!(
        "enemy-inspector",
        "lua/builtin/battle/lua/enemy_inspector.lua"
    ),
    chunk!("combat-feed", "lua/builtin/battle/telemetry/feed.lua"),
    chunk!("battle-truth", "lua/builtin/battle/telemetry/truth.lua"),
    chunk!("battle-stats", "lua/builtin/battle/telemetry/stats.lua"),
    chunk!("battle-buffs", "lua/builtin/battle/lua/battle_buffs.lua"),
    plugin!("postprocess"),
    chunk!(
        "trainer-deploy",
        "lua/builtin/battle/lua/trainer_deploy.lua"
    ),
    chunk!(
        "trainer-combat",
        "lua/builtin/battle/lua/trainer_combat.lua"
    ),
    chunk!(
        "trainer-formation",
        "lua/builtin/battle/lua/trainer_formation.lua"
    ),
    chunk!(
        "battle-training",
        "lua/builtin/battle/lua/battle_training.lua"
    ),
    chunk!("battle-rng", "lua/builtin/battle/lua/battle_rng.lua"),
    chunk!("battle-frame-preview", "lua/builtin/battle/checkpoints/frame_preview.lua"),
    chunk!("battle-video", "lua/builtin/battle/capture/video.lua"),
    chunk!("battle-timeline", "lua/builtin/battle/checkpoints/timeline.lua"),
    chunk!("battle-camera", "lua/builtin/battle/lua/battle_camera.lua"),
    chunk!("battle-tick-policy", "lua/builtin/battle/lua/client_solver_policy.lua"),
    chunk!("client-solver-speed", "lua/builtin/battle/lua/client_solver_speed.lua"),
    chunk!("client-solver-replay", "lua/builtin/battle/replay/operation_replay.lua"),
    chunk!("client-solver-formation", "lua/builtin/battle/lua/client_solver_formation.lua"),
    chunk!("client-solver-plan", "lua/builtin/battle/lua/client_solver_plan.lua"),
    chunk!("client-solver", "lua/builtin/battle/lua/client_solver.lua"),
    chunk!("battle-session", "lua/runtime/battle/session.lua"),
    plugin!("battle"),
    plugin!("network-monitor"),
    chunk!("maa-fight", "lua/builtin/maa/lua/maa_fight.lua"),
    chunk!("maa-copilot", "lua/builtin/maa/lua/maa_copilot.lua"),
    chunk!(
        "maa-recruit-view",
        "lua/builtin/maa/lua/maa_recruit_view.lua"
    ),
    chunk!(
        "maa-recruit-batch",
        "lua/builtin/maa/lua/maa_recruit_batch.lua"
    ),
    chunk!("maa-mall", "lua/builtin/maa/lua/maa_mall.lua"),
    chunk!("maa-medicine", "lua/builtin/maa/lua/maa_medicine.lua"),
    chunk!("maa-credit", "lua/builtin/maa/lua/maa_credit.lua"),
    chunk!("maa-shift-plan", "lua/builtin/maa/lua/maa_shift_plan.lua"),
    chunk!("maa-shift", "lua/builtin/maa/lua/maa_shift.lua"),
    chunk!("maa-infrast", "lua/builtin/maa/lua/maa_infrast.lua"),
    chunk!("maa-progress", "lua/builtin/maa/lua/maa_progress.lua"),
    chunk!("maa-theme", "lua/builtin/maa/lua/maa_theme.lua"),
    chunk!("maa-close", "lua/builtin/maa/lua/maa_close.lua"),
    chunk!("maa-rerun", "lua/builtin/maa/lua/maa_rerun.lua"),
    chunk!("maa-paradox", "lua/builtin/maa/lua/maa_paradox.lua"),
    plugin!("maa"),
    chunk!("automation", "lua/runtime/automation/main.lua"),
    chunk!("stronghold-training", "lua/builtin/stronghold-helper/lua/stronghold_training.lua"),
    plugin!("stronghold-helper"),
];
