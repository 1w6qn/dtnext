use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_shard::{PlayerOperation, ShardHandle, ShardReply};

use crate::server::shard_reply;

pub(crate) mod gacha;
pub(crate) mod inventory;
pub(crate) mod mail;
pub(crate) mod recruit;
pub(crate) mod act38side;
pub(crate) mod shop;
mod side_story;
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
    ($family:ident($req:ident) { $key:ident: $value:expr, $op:ident } {
        $($name:ident: $input:ident => $command:expr;)+
    }) => {
        $crate::bindings::player_commands! {
            $($name($req: request::$input) => $family { $key: $value, $op: $command };)+
        }
    };
}
pub(crate) use scoped_commands;

macro_rules! json_commands {
    ($kind:ident $target:ident; $(
        $name:ident($input:ident) => $action:expr, { $($wire:literal: $field:ident),+ $(,)? };
    )+) => {$(
        pub(crate) async fn $name(ctx: PostContext<'_>, req: request::$input) -> PlayerResponse {
            $crate::bindings::json_commands!(@$kind ctx, $target, $action,
                serde_json::json!({ $($wire: req.$field),+ }))
        }
    )+};
    (@operation $ctx:ident, $op:ident, $action:expr, $args:expr) => {
        $ctx.player().execute($op { action: $action, args: $args }).await
    };
    (@call $ctx:ident, $call:ident, $action:expr, $args:expr) => {
        $call(&$ctx, $ctx.clock.server_time_seconds(), $action, $args).await
    };
}
pub(crate) use json_commands;

impl PlayerContext<'_> {
    pub(crate) async fn execute(self, operation: impl PlayerOperation<Output = ShardReply>) -> PlayerResponse {
        let result = self.shard.execute(self.uid, self.now, operation).await;
        shard_reply(result.ok(), self.status)
    }
}
