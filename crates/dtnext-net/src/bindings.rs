use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_shard::{PlayerOperation, ShardHandle, ShardReply};

use crate::server::shard_reply;

pub(crate) mod gacha;
pub(crate) mod recruit;
pub(crate) mod inventory;
pub(crate) mod mail;
pub(crate) mod act38side;
mod side_story;
pub(crate) mod shop;
pub(crate) mod template_shop;

pub(crate) use side_story::{
    act25side, act27side, act29side, act35side, act42side, act44side, act45side, act54side,
};

pub(crate) type PlayerResponse = Response<Full<Bytes>>;

pub(crate) struct PlayerContext<'a> {
    pub shard: &'a ShardHandle,
    pub uid: &'a str,
    pub now: i64,
    pub status: u16,
}

macro_rules! player_commands {
    ($($name:ident($($args:tt)*) $(prepare $pre:tt)? $(=> $command:expr)?;)+) => {
        $($crate::bindings::player_commands!(@handler $name($($args)*) $(prepare $pre)? $(=> $command)?);)+
    };
    (@handler $name:ident($input:ty => $($op:ident)::+ { $($field:ident),+ })) => {
        $crate::bindings::player_commands!(@handler $name(req: $input) =>
            $($op)::+ { $($field: req.$field),+ });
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

macro_rules! scoped_commands {
    // The request type comes from the wire contract; this table only adapts it to an operation.
    (contract $domain:ident => $family:ident($req:ident) { $key:ident: $value:expr, $op:ident } {
        $($name:ident => $command:expr;)+
    }) => {
        macro_rules! scoped_route {
            $(($name, $variant:ident, ($input:ident $fields:tt)) => {
                $crate::bindings::player_commands! {
                    $name($req: dtnext_contract::request::$input) =>
                        $family { $key: $value, $op: $command };
                }
            };)+
            ($other:ident, $variant:ident, $input:tt) => {};
        }
        dtnext_contract::for_each_post_handler!($domain, scoped_route);
    };
    ($family:ident($req:ident) { $key:ident: $value:expr, $op:ident } {
        $($name:ident: $input:ident => $command:expr;)+
    }) => {
        $crate::bindings::player_commands! {
            $($name($req: request::$input) => $family { $key: $value, $op: $command };)+
        }
    };
}
pub(crate) use scoped_commands;

// request 组的请求本身就是分片操作，其余按契约字段构造对应命令。
macro_rules! forward_commands {
    ($domain:ident; $($scope:tt { $($name:ident $(as $rename:ident)?,)+ })+) => {
        macro_rules! forward {
            $($(($name, $variant:ident, ($input:ident $fields:tt)) => {
                $crate::bindings::forward_commands!(
                    @select $name $input $fields $scope $variant $(as $rename)?
                );
            };)+)+
            ($other:ident, $variant:ident, $input:tt) => {};
        }
        dtnext_contract::for_each_post_handler!($domain, forward);
    };
    (@select $name:ident $input:ident $fields:tt request $variant:ident) => {
        $crate::bindings::player_commands! {
            $name(req: dtnext_contract::request::$input) => req;
        }
    };
    (@select $name:ident $input:ident $fields:tt $scope:tt $variant:ident as $rename:ident) => {
        $crate::bindings::forward_commands!(@select $name $input $fields $scope $rename);
    };
    (@select $name:ident $input:ident { $($field:ident),* } [$($scope:ident)::+] $variant:ident) => {
        $crate::bindings::player_commands! {
            $name(_req: dtnext_contract::request::$input) => $($scope)::+::$variant { $($field: _req.$field,)* };
        }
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
                $crate::bindings::json_commands!(@bind $routed $variant $input, call $call($action));
            };)*)*
            $(($custom, $variant:ident, ($input:ident $fields:tt)) => {
                pub(crate) async fn $custom($ctx: PostContext<'_>, $req: dtnext_contract::request::$input) -> PlayerResponse {
                    $handler
                }
            };)*
            ($name:ident, $variant:ident, ($input:ident $fields:tt)) => {
                $crate::bindings::json_commands!(@bind $name $variant $input, $kind $target($action));
            };
        }
        dtnext_contract::for_each_post_handler!($domain, bind);
    };
    (@bind $name:ident $variant:ident $input:ident, $kind:ident $target:ident($action:ident)) => {
        pub(crate) async fn $name(ctx: PostContext<'_>, req: dtnext_contract::request::$input) -> PlayerResponse {
            let action = $crate::bindings::json_commands!(@action $action, $variant, ctx);
            $crate::bindings::json_commands!(@$kind ctx, $target, action, req.into_args())
        }
    };
    (@action path, $variant:ident, $ctx:ident) => {
        $ctx.endpoint.path.rsplit('/').next().expect("contract path")
    };
    (@action $action:ident, $variant:ident, $ctx:ident) => { $action::$variant };
    (@operation $ctx:ident, $op:ident, $action:expr, $args:expr) => {
        $ctx.player().execute($op { action: $action, args: $args }).await
    };
    (@call $ctx:ident, $call:ident, $action:expr, $args:expr) => {
        $call(&$ctx, $ctx.clock.server_time_seconds(), $action, $args).await
    };
}
pub(crate) use json_commands;

impl PlayerContext<'_> {
    pub(crate) async fn execute(
        self,
        operation: impl PlayerOperation<Output = ShardReply>,
    ) -> PlayerResponse {
        let result = self.shard.execute(self.uid, self.now, operation).await;
        shard_reply(result.ok(), self.status)
    }
}
