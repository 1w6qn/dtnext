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
    (act24side, alchemy, $req:ident, $default:expr) => { crate::server::activities::act24side::alchemy($req) };
    (act46side, move_to, $req:ident, $default:expr) => { crate::server::activities::act46side::move_to($req) };
    (act46side, mining, $req:ident, $default:expr) => { crate::server::activities::act46side::mining($req) };
    (act17side, deep_sea_branch, $req:ident, $default:expr) => {
        serde_json::from_value($req.branches).ok().map(|branches| rules::DeepSeaBranch {
            group_id: $req.group_id, branches,
        })
    };
    (act17side, deep_sea_choice, $req:ident, $default:expr) => {
        usize::try_from($req.choice_idx).ok().map(|choice_idx| rules::DeepSeaChoice {
            group_id: $req.group_id, place_id: $req.place_id, node_id: $req.node_id, choice_idx,
        })
    };
    (act38side, complete_puzzle, $req:ident, $default:expr) => {
        serde_json::from_value($req.solution_list).ok().map(|solution| rules::CompletePuzzle {
            activity_id: $req.activity_id, puzzle_id: $req.puzzle_id, solution,
        })
    };
    (act38side, use_hint, $req:ident, $default:expr) => {
        serde_json::from_value($req.solution_list).ok().map(|solution| rules::UseHint {
            activity_id: $req.activity_id, puzzle_id: $req.puzzle_id, solution,
        })
    };
    (firework_workshop, firework_change_animal, $req:ident, $default:expr) => {
        Some(rules::FireworkChangeAnimal { animal: $req.animal })
    };
    (firework_workshop, firework_save_plate_slots, $req:ident, $default:expr) => {
        serde_json::from_value($req.slots).ok().map(|slots| rules::FireworkSavePlateSlots { slots })
    };
    ($domain:ident, $action:ident, $req:ident, $default:expr) => { Some($default) };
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
    ($domain:ident, $action:ident, $command:ident, $request:ident, { $($input:ident),* },
     $encoder:ident, { $($field:ident: $kind:ident),* }) => {
        pub(crate) async fn $action(
            ctx: crate::server::PostContext<'_>,
            _req: dtnext_contract::request::$request,
        ) -> crate::bindings::PlayerResponse {
            let Some(command) = command!($domain, $action, _req, rules::$command { $($input: _req.$input,)* })
            else {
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
