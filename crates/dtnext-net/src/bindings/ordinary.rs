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

macro_rules! bind_update {
    ($action:ident, $command:ident, $request:ident, { $($input:ident),* },
     $encoder:ident, { $($field:ident: $kind:ident),* }) => {
        pub(crate) async fn $action(
            ctx: crate::server::PostContext<'_>,
            _req: dtnext_contract::request::$request,
        ) -> crate::bindings::PlayerResponse {
            let update = dtnext_shard::PlayerUpdate::new(POLICY, rules::$action, |_out, delta| {
                Ok(dtnext_contract::response::$encoder($(project!(_out, delta, $field: $kind)),*))
            });
            ctx.player().execute(update.bind(rules::$command { $($input: _req.$input,)* })).await
        }
    };
}

macro_rules! bind_domains {
    ($($domain:ident: $op:ident = $number:literal, $missing:literal;)+) => {
        $(pub(crate) mod $domain {
            use dtnext_rules::$domain as rules;
            use dtnext_shard::update_policies::$op as POLICY;

            dtnext_contract::for_each_delta_handler!($domain, bind_update);
        })+
    };
}

dtnext_shard::ordinary_update_domains!(bind_domains);
