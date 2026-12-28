use bytes::Bytes;
use hyper::Response;

use dtnext_shard::{PlayerOperation, ShardReply};

use crate::server::shard_reply;
use crate::state::ServerState;

pub(crate) mod april_fool;
pub(crate) mod gacha;
pub(crate) mod recruit;
pub(crate) mod inventory;
pub(crate) mod mail;
mod ordinary;
pub(crate) mod shop;
pub(crate) mod template_shop;

pub(crate) use ordinary::*;

pub(crate) type PlayerResponse = Response<Bytes>;

pub(crate) struct PlayerContext<'a> {
    pub state: &'a ServerState,
    pub uid: &'a str,
    pub now: i64,
    pub status: u16,
    pub endpoint: &'static str,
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
        $crate::bindings::forward_commands! {
            $domain {
                $($name($req) => $family { $key: $value, $op: $command };)+
            };
        }
    };
}
pub(crate) use scoped_commands;

// 先匹配参数转换和异名命令，再按域默认投递请求本身或同名命令。
macro_rules! forward_commands {
    ($domain:ident $(=> $default:tt)?
        $({ $($custom:ident($arg:tt $(, $method:ident($ctx:tt))?) $(prepare $pre:tt)? => $command:expr;)+ })?;
        $($scope:tt { $($name:ident $(as $rename:ident)?,)+ })*
    ) => {
        macro_rules! forward {
            $($(($custom, $variant:ident, $input:tt) => {
                $crate::bindings::player_commands! {
                    $custom($arg: $crate::bindings::forward_commands!(@input $input) $(, $method($ctx))?)
                        $(prepare $pre)? => $command;
                }
            };)+)?
            $($(($name, $variant:ident, $input:tt) => {
                $crate::bindings::forward_commands!(
                    @select $name $input $scope $variant $(as $rename)?
                );
            };)+)*
            ($other:ident, $variant:ident, $input:tt) => {
                $($crate::bindings::forward_commands!(@select $other $input $default $variant);)?
            };
        }
        dtnext_contract::for_each_post_handler!($domain, forward);
    };
    (@input ($input:ident $fields:tt)) => { dtnext_contract::request::$input };
    (@input (ignored)) => { () };
    (@select $name:ident $input:tt $scope:tt $variant:ident as $rename:ident) => {
        $crate::bindings::forward_commands!(@select $name $input $scope $rename);
    };
    (@select $name:ident $input:tt manual $variant:ident) => {};
    (@select $name:ident ($input:ident $fields:tt) request $variant:ident) => {
        $crate::bindings::player_commands! {
            $name(req: dtnext_contract::request::$input) => req;
        }
    };
    (@select $name:ident (ignored) [$($scope:ident)::+] $variant:ident) => {
        $crate::bindings::player_commands! {
            $name(_: ()) => $($scope)::+::$variant;
        }
    };
    (@select $name:ident ($input:ident { $($field:ident),* })
        [$wrapper:ident { $slot:ident: $family:ident }] $variant:ident
    ) => {
        $crate::bindings::player_commands! {
            $name(_req: dtnext_contract::request::$input) =>
                $wrapper { $slot: $family::$variant { $($field: _req.$field,)* } };
        }
    };
    (@select $name:ident ($input:ident { $($field:ident),* }) [$($scope:ident)::+] $variant:ident) => {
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
    (@action owned_path, $variant:ident, $ctx:ident) => {
        $crate::bindings::json_commands!(@action path, $variant, $ctx).to_owned()
    };
    (@action path, $variant:ident, $ctx:ident) => {
        $ctx.endpoint.path.rsplit('/').next().expect("contract path")
    };
    (@action $action:ident, $variant:ident, $ctx:ident) => { $action::$variant };
    (@operation $ctx:ident, $op:ident, $action:expr, $args:expr) => {
        $ctx.player().execute($op { action: $action, args: $args }).await
    };
    (@call $ctx:ident, $call:ident, $action:expr, $args:expr) => {
        $call(&$ctx, $ctx.now, $action, $args).await
    };
}
pub(crate) use json_commands;

impl PlayerContext<'_> {
    pub(crate) async fn dispatch(
        self,
        operation: impl PlayerOperation<Output = ShardReply>,
    ) -> Option<dtnext_shard::ShardResult> {
        self.state.router.handle_for(self.uid)
            .execute_endpoint(self.uid, self.now, self.endpoint, operation)
            .await.ok()
    }

    pub(crate) async fn execute(
        self,
        operation: impl PlayerOperation<Output = ShardReply>,
    ) -> PlayerResponse {
        let status = self.status;
        shard_reply(self.dispatch(operation).await, status)
    }
}
