// 命令和结果保留领域类型。字段改名或新增时，编译器在契约与规则的交界处报错。
macro_rules! project {
    ($out:ident, $delta:ident, $field:ident: Delta) => { $delta };
    ($out:ident, $delta:ident, $field:ident: Json) => { &serde_json::to_vec(&$out.$field)? };
    ($out:ident, $delta:ident, $field:ident: OptionalJson) => {
        $out.$field.as_ref().map(serde_json::to_vec).transpose()?.as_deref()
    };
    ($out:ident, $delta:ident, $field:ident: I64) => { $out.$field };
    ($out:ident, $delta:ident, $field:ident: Bool) => { $out.$field };
}

// 只列需要额外上下文、协议转换或强制下发的动作。普通动作直接按契约字段构造。
macro_rules! update {
    (arkodc, ark_odc_battle_start) => { dtnext_shard::PlayerUpdate::with_uid };
    (fifth_anniv, explore_init) => { dtnext_shard::PlayerUpdate::seeded };
    (fifth_anniv, explore_event) => { dtnext_shard::PlayerUpdate::seeded };
    (fifth_anniv, explore_pass) => { dtnext_shard::PlayerUpdate::seeded };
    (act3d0, gacha) => { dtnext_shard::PlayerUpdate::seeded };
    (act12d6, create_game) => { dtnext_shard::PlayerUpdate::battle };
    (act12d6, battle_start) => { dtnext_shard::PlayerUpdate::battle };
    (act20side, claim_packs) => { dtnext_shard::PlayerUpdate::seeded };
    (act20side, competition_start) => { dtnext_shard::PlayerUpdate::seeded };
    (act20side, retro_competition_start) => { dtnext_shard::PlayerUpdate::seeded };
    (act24side, alchemy) => { dtnext_shard::PlayerUpdate::training };
    (act35side, $action:ident) => { dtnext_shard::PlayerUpdate::with_uid };
    (act46side, settle_game) => { dtnext_shard::PlayerUpdate::new };
    (act46side, $action:ident) => { dtnext_shard::PlayerUpdate::with_uid };
    (act54side, $action:ident) => { dtnext_shard::PlayerUpdate::seeded };
    ($domain:ident, $action:ident) => { dtnext_shard::PlayerUpdate::new };
}

macro_rules! delta_policy {
    (act42side, get_daily_trusted_item, $update:ident) => {
        $update.force_path(|out, _| Some(vec!["activity", "TYPE_ACT42SIDE", &out.activity_id, "trustedItem"]))
    };
    (act44side, $action:ident, $update:ident) => {
        $update.force_path(|out, changed| {
            (!changed).then(|| vec!["activity", "TYPE_ACT44SIDE", out.activity_id.as_str()])
        })
    };
    ($domain:ident, $action:ident, $update:ident) => { $update };
}

macro_rules! command {
    (arkodc, ark_odc_battle_finish, $req:ident, $default:expr) => { crate::server::activities::arkodc::ark_odc_battle_finish($req) };
    (arkodc, ark_odc_save_position, $req:ident, $default:expr) => { crate::server::activities::arkodc::ark_odc_save_position($req) };
    (act12d6, move_to, $req:ident, $default:expr) => { crate::server::activities::act12d6::move_to($req) };
    (act12d6, battle_start, $req:ident, $default:expr) => { crate::server::activities::act12d6::battle_start($req) };
    (act13side, daily_mission_random, $req:ident, $default:expr) => { crate::server::activities::act13side::daily_mission_random($req) };
    ($domain:ident, $action:ident, $req:ident, $default:expr) => { Some($default) };
    (@field $req:ident, $field:ident) => { $req.$field };
    (@field $req:ident, $field:ident: Direct($from:ident)) => { $req.$from };
    (@field $req:ident, $field:ident: Decode($from:ident)) => { serde_json::from_value($req.$from).ok()? };
    (@field $req:ident, $field:ident: TryInto($from:ident)) => { $req.$from.try_into().ok()? };
}

// 已保存回执缺字段时沿用响应编码失败的错误语义。
macro_rules! outcome {
    (act12d6, finish_game, $out:ident) => { $out? };
    (act12d6, battle_end, $out:ident) => { $out? };
    (act20side, competition_finish, $out:ident) => { $out? };
    (act20side, retro_competition_finish, $out:ident) => { $out? };
    ($domain:ident, $action:ident, $out:ident) => { $out };
}

macro_rules! bind_update {
    ($domain:ident, $action:ident, $command:ident, $request:ident,
     { $($input:ident $(: $via:ident($from:ident))?),* },
     $encoder:ident, { $($field:ident: $kind:ident),* }) => {
        pub(crate) async fn $action(
            ctx: crate::server::PostContext<'_>,
            req: dtnext_contract::request::$request,
        ) -> crate::bindings::PlayerResponse {
            fn command(_req: dtnext_contract::request::$request) -> Option<rules::$command> {
                command!($domain, $action, _req, rules::$command {
                    $($input: command!(@field _req, $input $(: $via($from))?),)*
                })
            }
            let Some(command) = command(req) else {
                return crate::server::bad_request();
            };
            let update = update!($domain, $action)(POLICY, rules::$action, |_out, delta| {
                let _out = outcome!($domain, $action, _out);
                Ok(dtnext_contract::response::$encoder($(project!(_out, delta, $field: $kind)),*))
            });
            ctx.player().execute(delta_policy!($domain, $action, update).bind(command)).await
        }
    };
}

macro_rules! bind_domains {
    ($($domain:ident: $op:ident = $number:tt, $missing:literal $(except [$($skip:ident),*])?;)+) => {
        $(pub(crate) mod $domain {
            use dtnext_rules::$domain as rules;
            use dtnext_shard::update_policies::$op as POLICY;

            macro_rules! emit {
                $($(
                    ($skip, manual) => { pub(crate) use crate::server::activities::$domain::$skip; };
                    ($skip, $cmd:ident, $req:ident, $input:tt, $enc:ident, $out:tt) => { emit!($skip, manual); };
                )*)?
                ($action:ident, $cmd:ident, $req:ident, $input:tt, $enc:ident, $out:tt) => {
                    bind_update!($domain, $action, $cmd, $req, $input, $enc, $out);
                };
            }
            dtnext_contract::for_each_delta_handler!($domain, emit);
        })+
    };
}

dtnext_shard::ordinary_update_domains!(bind_domains);
