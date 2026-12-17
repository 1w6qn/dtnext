//! One inventory for bootstrap order, ownership and reload permissions.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Core,
    Module,
    Overlay,
    Entry,
    Session,
    Child,
}

pub(crate) struct Source {
    pub name: &'static str,
    pub path: &'static str,
    pub kind: Kind,
    #[cfg(any(windows, target_os = "android"))]
    pub code: &'static str,
}

impl Source {
    pub fn owner(&self) -> &'static str {
        if let Some(path) = self.path.strip_prefix("lua/builtin/") {
            return path.split_once('/').expect("内置模块路径缺少插件 ID").0;
        }
        if self.path.starts_with("lua/ui/") {
            "ui"
        } else {
            "runtime"
        }
    }

    pub fn reload_policy(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Entry => Some("entry"),
            Kind::Session => Some("session"),
            Kind::Child => Some("group"),
            _ => None,
        }
    }
}

pub(crate) fn entry_replaceable(id: &str) -> bool {
    LUA_SOURCES
        .iter()
        .any(|source| source.name == id && source.kind == Kind::Entry)
}

macro_rules! source {
    ($kind:ident, $name:literal, $path:expr) => {
        Source {
            name: $name,
            path: $path,
            kind: Kind::$kind,
            #[cfg(any(windows, target_os = "android"))]
            code: concat!(
                "local _ENV=assert(DTNEXT_RUNTIME)\n",
                include_str!(concat!("../../", $path))
            ),
        }
    };
}

macro_rules! component {
    ($kind:ident, $name:literal, $path:expr) => {
        Source {
            name: $name,
            path: $path,
            kind: Kind::$kind,
            #[cfg(any(windows, target_os = "android"))]
            code: concat!(
                "local _ENV=assert(DTNEXT_RUNTIME)\nreturn DTNEXT_MANAGER:Register((function()\n",
                include_str!(concat!("../../", $path)),
                "\nend)(), '",
                $name,
                "')",
            ),
        }
    };
    ($kind:ident, $name:literal) => {
        component!($kind, $name, concat!("lua/builtin/", $name, "/main.lua"))
    };
}

pub(crate) const LUA_SOURCES: &[Source] = &[
    source!(Core, "battle-runtime", "lua/runtime/battle/core.lua"),
    source!(Core, "plugin-host", "lua/runtime/plugins/host.lua"),
    source!(Core, "plugin-catalog", "lua/runtime/plugins/catalog.lua"),
    source!(Core, "manager", "lua/runtime/plugins/manager.lua"),
    source!(Core, "plugin-context", "lua/runtime/plugins/context.lua"),
    source!(
        Core,
        "plugin-lifecycle",
        "lua/runtime/plugins/lifecycle.lua"
    ),
    source!(Core, "player-tasks", "lua/runtime/plugins/tasks.lua"),
    source!(
        Module,
        "stronghold-source",
        "lua/builtin/stronghold-helper/lua/stronghold_source.lua"
    ),
    source!(
        Module,
        "stronghold-teammates",
        "lua/builtin/stronghold-helper/lua/stronghold_teammates.lua"
    ),
    source!(
        Module,
        "stronghold-predictor",
        "lua/builtin/stronghold-helper/lua/stronghold_predictor.lua"
    ),
    source!(
        Module,
        "stronghold-dashboard",
        "lua/builtin/stronghold-helper/lua/stronghold_dashboard.lua"
    ),
    source!(Module, "battle-rng-runtime", "lua/runtime/battle/rng.lua"),
    source!(Module, "maa-schema", "lua/builtin/maa/lua/maa_schema.lua"),
    source!(Module, "maa-runner", "lua/builtin/maa/lua/maa_runner.lua"),
    source!(Module, "maa-native", "lua/builtin/maa/lua/maa_native.lua"),
    source!(
        Module,
        "maa-navigation",
        "lua/builtin/maa/lua/maa_navigation.lua"
    ),
    source!(
        Module,
        "maa-campaign",
        "lua/builtin/maa/lua/maa_campaign.lua"
    ),
    source!(Module, "battle-ui", "lua/runtime/battle/ui.lua"),
    source!(
        Module,
        "trainer-runtime",
        "lua/builtin/battle/lua/trainer.lua"
    ),
    source!(
        Module,
        "recruit-calculator",
        "lua/runtime/recruit/calculator.lua"
    ),
    source!(Module, "recruit-source", "lua/runtime/recruit/source.lua"),
    source!(
        Module,
        "blackstream-data",
        "lua/runtime/automation/blackstream_data.lua"
    ),
    component!(Session, "local-service"),
    source!(
        Module,
        "official-save",
        "lua/builtin/local-service/lua/official_save.lua"
    ),
    source!(
        Module,
        "server-switch",
        "lua/builtin/local-service/lua/server_switch.lua"
    ),
    source!(Module, "ui-widgets", "lua/ui/widgets.lua"),
    source!(Module, "ui-pages", "lua/ui/pages.lua"),
    source!(Module, "ui-shortcuts", "lua/ui/shortcuts.lua"),
    source!(Module, "hud-layout", "lua/ui/hud_layout.lua"),
    source!(Module, "inline-hud", "lua/ui/inline_hud.lua"),
    source!(Module, "ui-overview", "lua/ui/overview.lua"),
    source!(
        Module,
        "ui-network",
        "lua/builtin/network-monitor/lua/ui_network.lua"
    ),
    source!(Module, "ui-battle", "lua/builtin/battle/lua/ui_rng.lua"),
    source!(
        Module,
        "ui-combat-stats",
        "lua/builtin/battle/presentation/stats.lua"
    ),
    source!(
        Module,
        "ui-battle-buffs",
        "lua/builtin/battle/lua/ui_battle_buffs.lua"
    ),
    source!(
        Module,
        "ui-battle-timeline",
        "lua/builtin/battle/presentation/timeline.lua"
    ),
    source!(
        Module,
        "ui-battle-video",
        "lua/builtin/battle/presentation/video.lua"
    ),
    source!(Module, "ui-maa", "lua/builtin/maa/lua/ui_maa.lua"),
    source!(
        Module,
        "ui-stronghold",
        "lua/builtin/stronghold-helper/lua/ui_stronghold.lua"
    ),
    source!(Module, "ui-local", "lua/ui/local_panels.lua"),
    source!(Module, "ui-player-tasks", "lua/ui/tasks.lua"),
    source!(Module, "ui-server-console", "lua/ui/server_console.lua"),
    source!(Module, "ui-window", "lua/ui/window.lua"),
    source!(Overlay, "overlay", "lua/ui/overlay.lua"),
    component!(Entry, "unity-log"),
    component!(Child, "enemy-hp", "lua/builtin/battle/lua/enemy_hp.lua"),
    component!(Entry, "friend-login-time"),
    component!(Entry, "frame-rate"),
    component!(
        Child,
        "battle-tools",
        "lua/builtin/battle/lua/battle_tools.lua"
    ),
    component!(
        Child,
        "enemy-inspector",
        "lua/builtin/battle/lua/enemy_inspector.lua"
    ),
    source!(
        Module,
        "combat-feed",
        "lua/builtin/battle/telemetry/feed.lua"
    ),
    component!(
        Child,
        "battle-truth",
        "lua/builtin/battle/telemetry/truth.lua"
    ),
    component!(
        Child,
        "battle-stats",
        "lua/builtin/battle/telemetry/stats.lua"
    ),
    component!(
        Child,
        "battle-buffs",
        "lua/builtin/battle/lua/battle_buffs.lua"
    ),
    component!(Entry, "postprocess"),
    source!(
        Module,
        "trainer-deploy",
        "lua/builtin/battle/lua/trainer_deploy.lua"
    ),
    source!(
        Module,
        "trainer-combat",
        "lua/builtin/battle/lua/trainer_combat.lua"
    ),
    source!(
        Module,
        "trainer-formation",
        "lua/builtin/battle/lua/trainer_formation.lua"
    ),
    component!(
        Child,
        "battle-training",
        "lua/builtin/battle/lua/battle_training.lua"
    ),
    component!(Child, "battle-rng", "lua/builtin/battle/lua/battle_rng.lua"),
    source!(
        Module,
        "battle-frame-preview",
        "lua/builtin/battle/checkpoints/frame_preview.lua"
    ),
    source!(
        Module,
        "battle-video",
        "lua/builtin/battle/capture/video.lua"
    ),
    component!(
        Child,
        "battle-timeline",
        "lua/builtin/battle/checkpoints/timeline.lua"
    ),
    component!(
        Child,
        "battle-camera",
        "lua/builtin/battle/lua/battle_camera.lua"
    ),
    source!(
        Module,
        "battle-tick-policy",
        "lua/builtin/battle/lua/client_solver_policy.lua"
    ),
    source!(
        Module,
        "client-solver-speed",
        "lua/builtin/battle/lua/client_solver_speed.lua"
    ),
    source!(
        Module,
        "client-solver-replay",
        "lua/builtin/battle/replay/operation_replay.lua"
    ),
    source!(
        Module,
        "client-solver-formation",
        "lua/builtin/battle/lua/client_solver_formation.lua"
    ),
    source!(
        Module,
        "client-solver-plan",
        "lua/builtin/battle/lua/client_solver_plan.lua"
    ),
    source!(
        Module,
        "client-solver",
        "lua/builtin/battle/lua/client_solver.lua"
    ),
    source!(Module, "battle-session", "lua/runtime/battle/session.lua"),
    component!(Entry, "battle"),
    component!(Entry, "network-monitor"),
    source!(Module, "maa-fight", "lua/builtin/maa/lua/maa_fight.lua"),
    source!(Module, "maa-copilot", "lua/builtin/maa/lua/maa_copilot.lua"),
    source!(
        Module,
        "maa-recruit-view",
        "lua/builtin/maa/lua/maa_recruit_view.lua"
    ),
    source!(
        Module,
        "maa-recruit-batch",
        "lua/builtin/maa/lua/maa_recruit_batch.lua"
    ),
    source!(Module, "maa-mall", "lua/builtin/maa/lua/maa_mall.lua"),
    source!(
        Module,
        "maa-medicine",
        "lua/builtin/maa/lua/maa_medicine.lua"
    ),
    source!(Module, "maa-credit", "lua/builtin/maa/lua/maa_credit.lua"),
    source!(
        Module,
        "maa-shift-plan",
        "lua/builtin/maa/lua/maa_shift_plan.lua"
    ),
    source!(Module, "maa-shift", "lua/builtin/maa/lua/maa_shift.lua"),
    source!(Module, "maa-infrast", "lua/builtin/maa/lua/maa_infrast.lua"),
    source!(
        Module,
        "maa-progress",
        "lua/builtin/maa/lua/maa_progress.lua"
    ),
    source!(Module, "maa-theme", "lua/builtin/maa/lua/maa_theme.lua"),
    source!(Module, "maa-close", "lua/builtin/maa/lua/maa_close.lua"),
    source!(Module, "maa-rerun", "lua/builtin/maa/lua/maa_rerun.lua"),
    source!(Module, "maa-paradox", "lua/builtin/maa/lua/maa_paradox.lua"),
    component!(Entry, "maa"),
    source!(Module, "automation", "lua/runtime/automation/main.lua"),
    source!(
        Module,
        "stronghold-training",
        "lua/builtin/stronghold-helper/lua/stronghold_training.lua"
    ),
    component!(Entry, "stronghold-helper"),
];
