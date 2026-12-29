use bytes::Bytes;
use hyper::Response;

use dtnext_shard::{PlayerOperation, ShardReply};

use crate::server::shard_reply;
use crate::state::ServerState;

mod ordinary;
pub(crate) use ordinary::*;

pub(crate) type PlayerResponse = Response<Bytes>;

pub(crate) struct PlayerContext<'a> {
    pub state: &'a ServerState,
    pub uid: &'a str,
    pub now: i64,
    pub status: u16,
}

macro_rules! player_commands {
    ($($name:ident($($args:tt)*) $(prepare $pre:tt)? $(=> $command:expr)?;)+) => {
        $($crate::server::bindings::player_commands!(@handler $name($($args)*) $(prepare $pre)? $(=> $command)?);)+
    };
    (@handler $name:ident($arg:tt: $input:ty) $(prepare { $($pre:tt)* })? => $command:expr) => {
        pub(crate) async fn $name(ctx: PostContext<'_>, $arg: $input) -> PlayerResponse {
            $($($pre)*)?
            ctx.player().execute($command).await
        }
    };
    (@handler $name:ident($req:ident: $input:ty, $method:ident($assist:ident)) => $command:expr) => {
        pub(crate) async fn $name(ctx: PostContext<'_>, $req: $input) -> PlayerResponse {
            ctx.$method(&$req.assist_friend, |$assist| $command).await
        }
    };
    (@handler $name:ident($req:ident: $input:ty, finish_battle($mode:literal)) => $command:expr) => {
        pub(crate) async fn $name(ctx: PostContext<'_>, $req: $input) -> PlayerResponse {
            ctx.finish_battle($mode, $command).await
        }
    };
}
pub(crate) use player_commands;

// 只在命令构造时投影。请求解码、原请求投递和手写适配仍能读取全部协议字段。
macro_rules! mapped_command {
    ($req:ident, $($command:ident)::+, { $($field:ident $(: $via:ident($from:ident $(, $alt:ident)?))?),* }
        $(, $extra:ident: $value:expr)*
    ) => {
        $($command)::+ {
            $($extra: $value,)*
            $($field: $crate::server::bindings::mapped_command!($req, $field $(: $via($from $(, $alt)?))?),)*
        }
    };
    ($req:ident, $field:ident) => { $req.$field };
    ($req:ident, $field:ident: Direct($from:ident $(, $alt:ident)?)) => { $req.$from $(.or($req.$alt))? };
    ($req:ident, $field:ident: OrDefault($from:ident $(, $alt:ident)?)) => {
        $req.$from $(.or($req.$alt))? .unwrap_or_default()
    };
    ($req:ident, $field:ident: Required($from:ident)) => {
        $crate::server::bindings::mapped_command!(@try $req.$from.ok_or(()))
    };
    ($req:ident, $field:ident: Parse($from:ident)) => {
        $crate::server::bindings::mapped_command!(@try Option::<String>::from($req.$from)
            .and_then(|text| text.trim().parse().ok()).ok_or(()))
    };
    ($req:ident, $field:ident: Into($from:ident)) => { $req.$from.into() };
    ($req:ident, $field:ident: NonZero($from:ident)) => {
        Option::<i64>::from($req.$from).unwrap_or_default() != 0
    };
    ($req:ident, $field:ident: NonNull($from:ident)) => {
        (!$req.$from.is_null()).then_some($req.$from)
    };
    ($req:ident, $field:ident: Decode($from:ident)) => {
        $crate::server::bindings::mapped_command!(@try serde_json::from_value($req.$from))
    };
    ($req:ident, $field:ident: DecodeOrDefault($from:ident)) => {
        $crate::server::bindings::mapped_command!(@try serde_json::from_value::<Option<_>>($req.$from))
            .unwrap_or_default()
    };
    ($req:ident, $field:ident: TryInto($from:ident)) => {
        $crate::server::bindings::mapped_command!(@try $req.$from.try_into())
    };
    (@try $result:expr) => {
        match $result {
            Ok(value) => value,
            Err(_) => return $crate::server::bad_request(),
        }
    };
}
pub(crate) use mapped_command;

// 先选择命令及投递方式，再将契约字段投影到命令。助战与结算仍由 PostContext 处理。
macro_rules! forward_commands {
    ($domain:ident $(=> $default:tt)?
        $({ $($custom:ident($arg:tt $(, $method:ident($ctx:tt))?) $(prepare $pre:tt)? => $command:expr;)+ })?;
        $($scope:tt { $($name:ident $(as $rename:ident)? $(via $send:ident($($param:tt)?))?,)+ })*
    ) => {
        macro_rules! forward {
            $($(($custom, $variant:ident, $input:tt) => {
                $crate::server::bindings::player_commands! {
                    $custom($arg: $crate::server::bindings::forward_commands!(@input $input) $(, $method($ctx))?)
                        $(prepare $pre)? => $command;
                }
            };)+)?
            $($(($name, $variant:ident, $input:tt) => {
                $crate::server::bindings::forward_commands!(
                    @select $name $input $scope $variant $(as $rename)? $(via $send($($param)?))?
                );
            };)+)*
            ($other:ident, $variant:ident, $input:tt) => {
                $($crate::server::bindings::forward_commands!(@select $other $input $default $variant);)?
            };
        }
        dtnext_contract::for_each_post_handler!($domain, forward);
    };
    (@input ($input:ident $fields:tt)) => { dtnext_contract::request::$input };
    (@input (ignored)) => { () };
    (@select $name:ident $input:tt $scope:tt $variant:ident as $rename:ident $($send:tt)*) => {
        $crate::server::bindings::forward_commands!(@select $name $input $scope $rename $($send)*);
    };
    (@select $name:ident $input:tt manual $variant:ident) => {};
    (@select $name:ident ($input:ident $fields:tt) request $variant:ident) => {
        $crate::server::bindings::player_commands! {
            $name(req: dtnext_contract::request::$input) => req;
        }
    };
    (@select $name:ident (ignored) [$($scope:ident)::+ $(, $extra:ident = $value:expr)*] $variant:ident) => {
        $crate::server::bindings::player_commands! {
            $name(_: ()) => $($scope)::+::$variant { $($extra: $value,)* };
        }
    };
    (@select $name:ident ($input:ident $fields:tt) $scope:tt $variant:ident via start_battle_with_assist()) => {
        $crate::server::bindings::player_commands! {
            $name(req: dtnext_contract::request::$input, start_battle_with_assist(assist)) =>
                $crate::server::bindings::forward_commands!(@build req $fields $scope $variant,
                    assist_friend: assist.assist_friend,
                    provider_uid: assist.provider_uid,
                    provider_is_friend: assist.provider_is_friend);
        }
    };
    (@select $name:ident ($input:ident $fields:tt) $scope:tt $variant:ident via $method:ident($field:ident)) => {
        $crate::server::bindings::player_commands! {
            $name(req: dtnext_contract::request::$input, $method(assist)) =>
                $crate::server::bindings::forward_commands!(@build req $fields $scope $variant, $field: assist);
        }
    };
    (@select $name:ident ($input:ident $fields:tt) $scope:tt $variant:ident $(via finish_battle($mode:literal))?) => {
        $crate::server::bindings::player_commands! {
            $name(_req: dtnext_contract::request::$input $(, finish_battle($mode))?) =>
                $crate::server::bindings::forward_commands!(@build _req $fields $scope $variant);
        }
    };
    (@build $req:ident { activity_id $(: Direct($source:ident))? $(, $($fields:tt)*)? }
        [$wrapper:ident { activity_id, $slot:ident: $family:ident $(, $extra:ident = $value:expr)* }]
        $variant:ident $(, $resolved:ident: $arg:expr)*
    ) => {
        $wrapper {
            activity_id: $crate::server::bindings::mapped_command!($req, activity_id $(: Direct($source))?),
            $slot: $crate::server::bindings::mapped_command!(
                $req, $family::$variant, { $($($fields)*)? } $(, $extra: $value)* $(, $resolved: $arg)*
            ),
        }
    };
    (@build $req:ident $fields:tt [$wrapper:ident { $slot:ident: $family:ident }] $variant:ident) => {
        $wrapper { $slot: $crate::server::bindings::mapped_command!($req, $family::$variant, $fields) }
    };
    (@build $req:ident $fields:tt [$wrapper:ident { $slot:ident($family:ident) }] $variant:ident) => {
        $wrapper::$slot($crate::server::bindings::mapped_command!($req, $family::$variant, $fields))
    };
    (@build $req:ident { $field:ident $(, $outer:ident)* }
        [$wrapper:ident { $slot:ident: $family:ident() }] $variant:ident
    ) => {
        $wrapper { $slot: $family::$variant($req.$field), $($outer: $req.$outer,)* }
    };
    (@build $req:ident $fields:tt
        [$wrapper:ident { $slot:ident = $family:ident $(, $extra:ident = $value:expr)* }] $variant:ident
    ) => {
        $crate::server::bindings::mapped_command!($req, $wrapper, $fields,
            $slot: $family::$variant $(, $extra: $value)*)
    };
    (@build $req:ident $fields:tt [$($scope:ident)::+ $(, $extra:ident = $value:expr)*]
        $variant:ident $(, $resolved:ident: $arg:expr)*
    ) => {
        $crate::server::bindings::mapped_command!($req, $($scope)::+::$variant, $fields
            $(, $extra: $value)* $(, $resolved: $arg)*)
    };
}
pub(crate) use forward_commands;

// 直接投递的命令沿用契约的动作和字段。手写入口仍可在转发前组队、取助战或补全上下文。
macro_rules! json_commands {
    ($domain:ident => $kind:ident $target:ident($action:ident);
        $(manual [$($manual:ident),+ $(,)?];)?
        $(via $call:ident [$($routed:ident),+ $(,)?];)*
        $(handle $custom:ident($ctx:ident, $req:ident) => $handler:expr;)*
    ) => {
        macro_rules! bind {
            $($(($manual, $variant:ident, $input:tt) => {};)*)?
            $($(($routed, $variant:ident, ($input:ident $fields:tt)) => {
                $crate::server::bindings::json_commands!(@bind $routed $variant $input, call $call($action));
            };)*)*
            $(($custom, $variant:ident, ($input:ident $fields:tt)) => {
                pub(crate) async fn $custom($ctx: PostContext<'_>, $req: dtnext_contract::request::$input) -> PlayerResponse {
                    $handler
                }
            };)*
            ($name:ident, $variant:ident, ($input:ident $fields:tt)) => {
                $crate::server::bindings::json_commands!(@bind $name $variant $input, $kind $target($action));
            };
        }
        dtnext_contract::for_each_post_handler!($domain, bind);
    };
    (@bind $name:ident $variant:ident $input:ident, $kind:ident $target:ident($action:ident)) => {
        pub(crate) async fn $name(ctx: PostContext<'_>, req: dtnext_contract::request::$input) -> PlayerResponse {
            let action = $crate::server::bindings::json_commands!(@action $action, $variant, ctx);
            $crate::server::bindings::json_commands!(@$kind ctx, $target, action, req.into_args())
        }
    };
    (@action owned_path, $variant:ident, $ctx:ident) => {
        $crate::server::bindings::json_commands!(@action path, $variant, $ctx).to_owned()
    };
    (@action path, $variant:ident, $ctx:ident) => {
        $ctx.endpoint.path.rsplit('/').next().expect("contract path")
    };
    (@action $action:ident, $variant:ident, $ctx:ident) => { $action::$variant };
    (@operation $ctx:ident, $op:ident, $action:expr, $args:expr) => {
        $ctx.player().execute($op { action: $action, args: $args }).await
    };
    (@call $ctx:ident, $call:ident, $action:expr, $args:expr) => {
        $call(&$ctx, $action, $args).await
    };
}
pub(crate) use json_commands;

impl PlayerContext<'_> {
    pub(crate) async fn dispatch(
        self,
        operation: impl PlayerOperation<Output = ShardReply>,
    ) -> Option<dtnext_shard::ShardResult> {
        crate::server::send_to_shard(self.state, self.uid, self.now, operation).await
    }

    pub(crate) async fn execute(
        self,
        operation: impl PlayerOperation<Output = ShardReply>,
    ) -> PlayerResponse {
        let status = self.status;
        shard_reply(self.dispatch(operation).await, status)
    }
}
