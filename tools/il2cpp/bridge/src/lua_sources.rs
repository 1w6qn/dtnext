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
    code: Embedded,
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

// 同一模块的分段共享局部变量，编译时按声明顺序合并为一个 Lua 块。
macro_rules! source {
    ($kind:ident, $name:literal, $path:expr $(, $part:literal)* $(,)?) => {
        Source {
            name: $name,
            path: $path,
            kind: Kind::$kind,
            #[cfg(any(windows, target_os = "android"))]
            code: Embedded::Standalone(concat!(
                "local _ENV=assert(DTNEXT_RUNTIME)\n",
                include_str!(concat!("../", $path)),
                $(include_str!(concat!("../", $part)),)*
            )),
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
            code: Embedded::Standalone(concat!(
                "local _ENV=assert(DTNEXT_RUNTIME)\nreturn DTNEXT_MANAGER:Register((function()\n",
                include_str!(concat!("../", $path)),
                "\nend)(), '",
                $name,
                "')",
            )),
        }
    };
    ($kind:ident, $name:literal) => {
        component!($kind, $name, concat!("lua/builtin/", $name, "/main.lua"))
    };
}

#[cfg(any(windows, target_os = "android"))]
enum Embedded {
    Standalone(&'static str),
    Packed { text: &'static str, register: bool },
}

#[cfg(any(windows, target_os = "android"))]
fn packed_section<'a>(text: &'a str, path: &str) -> Option<&'a str> {
    let mut sections = text.split("\n-- dtnext-module ").skip(1).peekable();
    let mut found = None;
    while let Some(section) = sections.next() {
        let (header, body) = section.split_once('\n')?;
        let crlf = header.ends_with('\r');
        if header.strip_suffix('\r').unwrap_or(header) != path {
            continue;
        }
        // On a CRLF checkout split consumes only the LF of the next section
        // separator. Remove that separator's CR, not a newline in the Lua body.
        let body = if crlf && sections.peek().is_some() {
            body.strip_suffix('\r')?
        } else {
            body
        };
        if found.replace(body).is_some() {
            return None;
        }
    }
    found
}

#[cfg(any(windows, target_os = "android"))]
impl Source {
    /// A pack is only a source container. Each logical module is still compiled
    /// in its own scope and run in manifest order, with the original chunk name.
    pub fn code(&self) -> Option<std::borrow::Cow<'static, str>> {
        match self.code {
            Embedded::Standalone(code) => Some(std::borrow::Cow::Borrowed(code)),
            Embedded::Packed { text, register } => {
                let body = packed_section(text, self.path)?;
                let code = if register {
                    format!(
                        "local _ENV=assert(DTNEXT_RUNTIME)\nreturn DTNEXT_MANAGER:Register((function()\n{body}\nend)(), '{}')",
                        self.name
                    )
                } else {
                    format!("local _ENV=assert(DTNEXT_RUNTIME)\n{body}")
                };
                Some(std::borrow::Cow::Owned(code))
            }
        }
    }
}

macro_rules! packed {
    ($kind:ident, $name:literal, $path:literal, $pack:literal, $register:literal) => {
        Source {
            name: $name,
            path: $path,
            kind: Kind::$kind,
            #[cfg(any(windows, target_os = "android"))]
            code: Embedded::Packed {
                text: include_str!(concat!("../", $pack)),
                register: $register,
            },
        }
    };
}

pub(crate) const LUA_SOURCES: &[Source] = &[
    packed!(
        Core,
        "battle-runtime",
        "lua/runtime/battle/core.lua",
        "lua/runtime/battle/state.luapack",
        false
    ),
    packed!(
        Core,
        "plugin-host",
        "lua/runtime/plugins/host.lua",
        "lua/runtime/plugins/lifecycle.luapack",
        false
    ),
    packed!(
        Core,
        "plugin-catalog",
        "lua/runtime/plugins/catalog.lua",
        "lua/runtime/plugins/registry.luapack",
        false
    ),
    packed!(
        Core,
        "manager",
        "lua/runtime/plugins/manager.lua",
        "lua/runtime/plugins/registry.luapack",
        false
    ),
    packed!(
        Core,
        "plugin-context",
        "lua/runtime/plugins/context.lua",
        "lua/runtime/plugins/registry.luapack",
        false
    ),
    packed!(
        Core,
        "plugin-lifecycle",
        "lua/runtime/plugins/lifecycle.lua",
        "lua/runtime/plugins/lifecycle.luapack",
        false
    ),
    source!(Core, "player-tasks", "lua/runtime/plugins/tasks.lua"),
    packed!(
        Module,
        "stronghold-source",
        "lua/builtin/stronghold-helper/lua/stronghold_source.lua",
        "lua/builtin/stronghold-helper/model.luapack",
        false
    ),
    packed!(
        Module,
        "stronghold-teammates",
        "lua/builtin/stronghold-helper/lua/stronghold_teammates.lua",
        "lua/builtin/stronghold-helper/team.luapack",
        false
    ),
    packed!(
        Module,
        "stronghold-predictor",
        "lua/builtin/stronghold-helper/lua/stronghold_predictor.lua",
        "lua/builtin/stronghold-helper/model.luapack",
        false
    ),
    packed!(
        Module,
        "stronghold-dashboard",
        "lua/builtin/stronghold-helper/lua/stronghold_dashboard.lua",
        "lua/builtin/stronghold-helper/presentation.luapack",
        false
    ),
    packed!(
        Module,
        "battle-rng-runtime",
        "lua/runtime/battle/rng.lua",
        "lua/runtime/battle/state.luapack",
        false
    ),
    packed!(
        Module,
        "maa-schema",
        "lua/builtin/maa/lua/maa_schema.lua",
        "lua/builtin/maa/jobs.luapack",
        false
    ),
    packed!(
        Module,
        "maa-runner",
        "lua/builtin/maa/lua/maa_runner.lua",
        "lua/builtin/maa/jobs.luapack",
        false
    ),
    source!(Module, "maa-native", "lua/builtin/maa/lua/maa_native.lua"),
    packed!(
        Module,
        "maa-navigation",
        "lua/builtin/maa/lua/maa_navigation.lua",
        "lua/builtin/maa/navigation.luapack",
        false
    ),
    packed!(
        Module,
        "maa-campaign",
        "lua/builtin/maa/lua/maa_campaign.lua",
        "lua/builtin/maa/campaigns.luapack",
        false
    ),
    source!(Module, "battle-ui", "lua/runtime/battle/ui.lua"),
    packed!(
        Module,
        "trainer-runtime",
        "lua/builtin/battle/lua/trainer.lua",
        "lua/builtin/battle/training.luapack",
        false
    ),
    packed!(
        Module,
        "recruit-calculator",
        "lua/runtime/recruit/calculator.lua",
        "lua/runtime/recruit/calculation.luapack",
        false
    ),
    packed!(
        Module,
        "recruit-source",
        "lua/runtime/recruit/source.lua",
        "lua/runtime/recruit/calculation.luapack",
        false
    ),
    source!(
        Module,
        "blackstream-data",
        "lua/runtime/automation/blackstream_data.lua"
    ),
    component!(Session, "local-service"),
    packed!(
        Module,
        "official-save",
        "lua/builtin/local-service/lua/official_save.lua",
        "lua/builtin/local-service/actions.luapack",
        false
    ),
    packed!(
        Module,
        "server-switch",
        "lua/builtin/local-service/lua/server_switch.lua",
        "lua/builtin/local-service/actions.luapack",
        false
    ),
    packed!(
        Module,
        "ui-widgets",
        "lua/ui/widgets.lua",
        "lua/ui/foundation.luapack",
        false
    ),
    packed!(
        Module,
        "ui-pages",
        "lua/ui/pages.lua",
        "lua/ui/foundation.luapack",
        false
    ),
    packed!(
        Module,
        "ui-shortcuts",
        "lua/ui/shortcuts.lua",
        "lua/ui/home.luapack",
        false
    ),
    packed!(
        Module,
        "hud-layout",
        "lua/ui/hud_layout.lua",
        "lua/ui/hud.luapack",
        false
    ),
    packed!(
        Module,
        "inline-hud",
        "lua/ui/inline_hud.lua",
        "lua/ui/hud.luapack",
        false
    ),
    packed!(
        Module,
        "ui-overview",
        "lua/ui/overview.lua",
        "lua/ui/home.luapack",
        false
    ),
    source!(
        Module,
        "ui-network",
        "lua/builtin/network-monitor/lua/ui_network.lua"
    ),
    packed!(
        Module,
        "ui-battle",
        "lua/builtin/battle/lua/ui_rng.lua",
        "lua/builtin/battle/presentation.luapack",
        false
    ),
    packed!(
        Module,
        "ui-combat-stats",
        "lua/builtin/battle/presentation/stats.lua",
        "lua/builtin/battle/presentation.luapack",
        false
    ),
    packed!(
        Module,
        "ui-battle-buffs",
        "lua/builtin/battle/lua/ui_battle_buffs.lua",
        "lua/builtin/battle/presentation.luapack",
        false
    ),
    packed!(
        Module,
        "ui-battle-timeline",
        "lua/builtin/battle/presentation/timeline.lua",
        "lua/builtin/battle/checkpoints.luapack",
        false
    ),
    packed!(
        Module,
        "ui-battle-video",
        "lua/builtin/battle/presentation/video.lua",
        "lua/builtin/battle/video.luapack",
        false
    ),
    packed!(
        Module,
        "ui-maa",
        "lua/builtin/maa/lua/ui_maa.lua",
        "lua/builtin/maa/presentation.luapack",
        false
    ),
    packed!(
        Module,
        "ui-stronghold",
        "lua/builtin/stronghold-helper/lua/ui_stronghold.lua",
        "lua/builtin/stronghold-helper/presentation.luapack",
        false
    ),
    packed!(
        Module,
        "ui-local",
        "lua/ui/local_panels.lua",
        "lua/ui/panels.luapack",
        false
    ),
    packed!(
        Module,
        "ui-player-tasks",
        "lua/ui/tasks.lua",
        "lua/ui/panels.luapack",
        false
    ),
    source!(Module, "ui-server-console", "lua/ui/server_console.lua"),
    packed!(
        Module,
        "ui-window",
        "lua/ui/window.lua",
        "lua/ui/foundation.luapack",
        false
    ),
    source!(
        Overlay,
        "overlay",
        "lua/ui/overlay.lua",
        "lua/ui/overlay/mount.lua",
        "lua/ui/overlay/editor.lua",
        "lua/ui/overlay/refresh.lua",
        "lua/ui/overlay/input.lua",
    ),
    component!(Entry, "unity-log"),
    packed!(
        Child,
        "enemy-hp",
        "lua/builtin/battle/lua/enemy_hp.lua",
        "lua/builtin/battle/enemies.luapack",
        true
    ),
    component!(Entry, "friend-login-time"),
    component!(Entry, "frame-rate"),
    packed!(
        Child,
        "battle-tools",
        "lua/builtin/battle/lua/battle_tools.lua",
        "lua/builtin/battle/controls.luapack",
        true
    ),
    packed!(
        Child,
        "enemy-inspector",
        "lua/builtin/battle/lua/enemy_inspector.lua",
        "lua/builtin/battle/enemies.luapack",
        true
    ),
    packed!(
        Module,
        "combat-feed",
        "lua/builtin/battle/telemetry/feed.lua",
        "lua/builtin/battle/telemetry.luapack",
        false
    ),
    packed!(
        Child,
        "battle-truth",
        "lua/builtin/battle/telemetry/truth.lua",
        "lua/builtin/battle/telemetry.luapack",
        true
    ),
    packed!(
        Child,
        "battle-stats",
        "lua/builtin/battle/telemetry/stats.lua",
        "lua/builtin/battle/telemetry.luapack",
        true
    ),
    packed!(
        Child,
        "battle-buffs",
        "lua/builtin/battle/lua/battle_buffs.lua",
        "lua/builtin/battle/effects.luapack",
        true
    ),
    component!(Entry, "postprocess"),
    packed!(
        Module,
        "trainer-deploy",
        "lua/builtin/battle/lua/trainer_deploy.lua",
        "lua/builtin/battle/training.luapack",
        false
    ),
    packed!(
        Module,
        "trainer-combat",
        "lua/builtin/battle/lua/trainer_combat.lua",
        "lua/builtin/battle/training.luapack",
        false
    ),
    packed!(
        Module,
        "trainer-formation",
        "lua/builtin/battle/lua/trainer_formation.lua",
        "lua/builtin/battle/training.luapack",
        false
    ),
    packed!(
        Child,
        "battle-training",
        "lua/builtin/battle/lua/battle_training.lua",
        "lua/builtin/battle/training.luapack",
        true
    ),
    packed!(
        Child,
        "battle-rng",
        "lua/builtin/battle/lua/battle_rng.lua",
        "lua/builtin/battle/effects.luapack",
        true
    ),
    packed!(
        Module,
        "battle-frame-preview",
        "lua/builtin/battle/checkpoints/frame_preview.lua",
        "lua/builtin/battle/checkpoints.luapack",
        false
    ),
    packed!(
        Module,
        "battle-video",
        "lua/builtin/battle/capture/video.lua",
        "lua/builtin/battle/video.luapack",
        false
    ),
    packed!(
        Child,
        "battle-timeline",
        "lua/builtin/battle/checkpoints/timeline.lua",
        "lua/builtin/battle/checkpoints.luapack",
        true
    ),
    packed!(
        Child,
        "battle-camera",
        "lua/builtin/battle/lua/battle_camera.lua",
        "lua/builtin/battle/controls.luapack",
        true
    ),
    packed!(
        Module,
        "battle-tick-policy",
        "lua/builtin/battle/lua/client_solver_policy.lua",
        "lua/builtin/battle/planning.luapack",
        false
    ),
    packed!(
        Module,
        "client-solver-speed",
        "lua/builtin/battle/lua/client_solver_speed.lua",
        "lua/builtin/battle/planning.luapack",
        false
    ),
    packed!(
        Module,
        "client-solver-replay",
        "lua/builtin/battle/replay/operation_replay.lua",
        "lua/builtin/battle/planning.luapack",
        false
    ),
    packed!(
        Module,
        "client-solver-formation",
        "lua/builtin/battle/lua/client_solver_formation.lua",
        "lua/builtin/battle/planning.luapack",
        false
    ),
    packed!(
        Module,
        "client-solver-plan",
        "lua/builtin/battle/lua/client_solver_plan.lua",
        "lua/builtin/battle/planning.luapack",
        false
    ),
    packed!(
        Module,
        "client-solver",
        "lua/builtin/battle/lua/client_solver.lua",
        "lua/builtin/battle/planning.luapack",
        false
    ),
    packed!(
        Module,
        "battle-session",
        "lua/runtime/battle/session.lua",
        "lua/runtime/battle/state.luapack",
        false
    ),
    component!(Entry, "battle"),
    component!(Entry, "network-monitor"),
    packed!(
        Module,
        "maa-fight",
        "lua/builtin/maa/lua/maa_fight.lua",
        "lua/builtin/maa/battles.luapack",
        false
    ),
    packed!(
        Module,
        "maa-copilot",
        "lua/builtin/maa/lua/maa_copilot.lua",
        "lua/builtin/maa/battles.luapack",
        false
    ),
    packed!(
        Module,
        "maa-recruit-view",
        "lua/builtin/maa/lua/maa_recruit_view.lua",
        "lua/builtin/maa/recruitment.luapack",
        false
    ),
    packed!(
        Module,
        "maa-recruit-batch",
        "lua/builtin/maa/lua/maa_recruit_batch.lua",
        "lua/builtin/maa/recruitment.luapack",
        false
    ),
    packed!(
        Module,
        "maa-mall",
        "lua/builtin/maa/lua/maa_mall.lua",
        "lua/builtin/maa/supply.luapack",
        false
    ),
    packed!(
        Module,
        "maa-medicine",
        "lua/builtin/maa/lua/maa_medicine.lua",
        "lua/builtin/maa/supply.luapack",
        false
    ),
    packed!(
        Module,
        "maa-credit",
        "lua/builtin/maa/lua/maa_credit.lua",
        "lua/builtin/maa/supply.luapack",
        false
    ),
    packed!(
        Module,
        "maa-shift-plan",
        "lua/builtin/maa/lua/maa_shift_plan.lua",
        "lua/builtin/maa/base.luapack",
        false
    ),
    packed!(
        Module,
        "maa-shift",
        "lua/builtin/maa/lua/maa_shift.lua",
        "lua/builtin/maa/base.luapack",
        false
    ),
    packed!(
        Module,
        "maa-infrast",
        "lua/builtin/maa/lua/maa_infrast.lua",
        "lua/builtin/maa/base.luapack",
        false
    ),
    packed!(
        Module,
        "maa-progress",
        "lua/builtin/maa/lua/maa_progress.lua",
        "lua/builtin/maa/jobs.luapack",
        false
    ),
    packed!(
        Module,
        "maa-theme",
        "lua/builtin/maa/lua/maa_theme.lua",
        "lua/builtin/maa/presentation.luapack",
        false
    ),
    packed!(
        Module,
        "maa-close",
        "lua/builtin/maa/lua/maa_close.lua",
        "lua/builtin/maa/navigation.luapack",
        false
    ),
    packed!(
        Module,
        "maa-rerun",
        "lua/builtin/maa/lua/maa_rerun.lua",
        "lua/builtin/maa/campaigns.luapack",
        false
    ),
    packed!(
        Module,
        "maa-paradox",
        "lua/builtin/maa/lua/maa_paradox.lua",
        "lua/builtin/maa/campaigns.luapack",
        false
    ),
    component!(Entry, "maa"),
    source!(
        Module,
        "automation",
        "lua/runtime/automation/main.lua",
        "lua/runtime/automation/plugins.lua",
        "lua/runtime/automation/battle.lua",
        "lua/runtime/automation/recruit.lua",
        "lua/runtime/automation/daily.lua",
        "lua/runtime/automation/context.lua",
        "lua/runtime/automation/exploration.lua",
        "lua/runtime/automation/maa.lua",
        "lua/runtime/automation/player.lua",
        "lua/runtime/automation/ui.lua",
        "lua/runtime/automation/dispatch.lua",
    ),
    packed!(
        Module,
        "stronghold-training",
        "lua/builtin/stronghold-helper/lua/stronghold_training.lua",
        "lua/builtin/stronghold-helper/team.luapack",
        false
    ),
    component!(Entry, "stronghold-helper"),
];
