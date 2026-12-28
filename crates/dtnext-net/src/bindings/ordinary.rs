// 命令和结果保留领域类型。字段改名或新增时，编译器在契约与规则的交界处报错。
macro_rules! bind_update {
    ($domain:ident::$action:ident, $($policy:ident)::+) => {
        mod $action {
            use dtnext_rules::$domain as rules;
            use $($policy)::+ as POLICY;

            macro_rules! select {
                ($action, $cmd:ident, $req:ident, $input:tt, $enc:ident, $out:tt, $binding:tt) => {
                    $crate::bindings::bind_update!($domain, $action, $cmd, $req, $input, $enc, $out, $binding);
                };
                ($other:ident, manual) => {};
                ($other:ident, $cmd:ident, $req:ident, $input:tt, $enc:ident, $out:tt, $binding:tt) => {};
            }
            dtnext_contract::for_each_delta_handler!($domain, select);
        }
        pub(crate) use self::$action::$action;
    };
    (@project $out:ident, $delta:ident, $field:ident: Delta) => { $delta };
    (@project $out:ident, $delta:ident, $field:ident: Json) => { &serde_json::to_vec(&$out.$field)? };
    (@project $out:ident, $delta:ident, $field:ident: OptionalJson) => {
        $out.$field.as_ref().map(serde_json::to_vec).transpose()?.as_deref()
    };
    (@project $out:ident, $delta:ident, $field:ident: I64) => { $out.$field };
    (@project $out:ident, $delta:ident, $field:ident: Bool) => { $out.$field };
    ($domain:ident, $action:ident, $command:ident, $request:ident, $fields:tt,
     $encoder:ident, { $($field:ident: $kind:ident),* },
     [$constructor:ident $mapping:ident ($($receipt:tt)?)
        $(force $activity:literal $unchanged:literal $($leaf:literal)?)?]) => {
        pub(crate) async fn $action(
            ctx: crate::server::PostContext<'_>,
            _req: dtnext_contract::request::$request,
        ) -> crate::bindings::PlayerResponse {
            let command = $crate::bindings::bind_update!(@$mapping _req, $domain, $action, $command, $fields);
            let update = dtnext_shard::PlayerUpdate::$constructor(
                POLICY,
                concat!(stringify!($domain), "::", stringify!($action)),
                rules::$action,
                |outcome, delta| {
                    let _out = outcome $($receipt)?;
                    Ok(dtnext_contract::response::$encoder(
                        $($crate::bindings::bind_update!(@project _out, delta, $field: $kind)),*
                    ))
                },
            );
            $(let update = update.force_path(|out, changed| {
                (!$unchanged || !changed).then(|| vec!["activity", $activity, out.activity_id.as_str() $(, $leaf)?])
            });)?
            ctx.player().execute(update.bind(command)).await
        }
    };
    (@mapped $req:ident, $domain:ident, $action:ident, $command:ident, $fields:tt) => {
        crate::bindings::mapped_command!($req, rules::$command, $fields)
    };
    (@adapter $req:ident, $domain:ident, $action:ident, $command:ident, $fields:tt) => {
        match crate::server::activities::$domain::$action($req) {
            Some(command) => command,
            None => return crate::server::bad_request(),
        }
    };
}
pub(crate) use bind_update;

macro_rules! bind_domains {
    ($($domain:ident: $op:ident = $number:tt, $missing:literal $(except [$($skip:ident),*])?;)+) => {
        $(pub(crate) mod $domain {
            use dtnext_rules::$domain as rules;
            use dtnext_shard::update_policies::$op as POLICY;

            macro_rules! emit {
                $($(
                    ($skip, manual) => { pub(crate) use crate::server::activities::$domain::$skip; };
                    ($skip, $cmd:ident, $req:ident, $input:tt, $enc:ident, $out:tt, $policy:tt) => { emit!($skip, manual); };
                )*)?
                ($action:ident, $cmd:ident, $req:ident, $input:tt, $enc:ident, $out:tt, $policy:tt) => {
                    bind_update!($domain, $action, $cmd, $req, $input, $enc, $out, $policy);
                };
            }
            dtnext_contract::for_each_delta_handler!($domain, emit);
        })+
    };
}

dtnext_shard::ordinary_update_domains!(bind_domains);
