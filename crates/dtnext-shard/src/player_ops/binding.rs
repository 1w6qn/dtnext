// 日志过滤与订阅依赖迁移前的 target，合并处理函数时保留原分类。
macro_rules! operation_info {
    (worker, $($fields:tt)+) => {
        tracing::info!(target: concat!(module_path!(), "::worker"), $($fields)+)
    };
    ($module:literal, $($fields:tt)+) => {
        tracing::info!(target: concat!("dtnext_shard::", $module), $($fields)+)
    };
}

// 一种契约请求只能对应一个操作。多个入口共用请求类型或需要转换参数时，单独声明命令字段。
macro_rules! player_operation {
    (|$worker:ident, $uid:ident, $now:ident| $(
        $(#[$doc:meta])* $name:ident $fields:tt $periods:tt => $body:block
    )+) => {
        $(player_operation! {
            $(#[$doc])* $name $fields $periods |$worker, $uid, $now| $body
        })+
    };
    (|$uid:ident, $now:ident| $(
        $(#[$doc:meta])* $name:ident $fields:tt $periods:tt => $method:ident($($arg:expr),* $(,)?);
    )+) => {
        $(player_operation! {
            $(#[$doc])* $name $fields $periods
            |worker, $uid, $now| worker.$method($uid, $now $(, $arg)*)
        })+
    };
    ($(#[$doc:meta])* $name:ident ($req:ident: $input:ident)
        [$periods:ident] |$worker:ident, $uid:ident, $now:ident| $body:expr
    ) => {
        $(#[$doc])*
        pub use dtnext_contract::request::$input as $name;

        player_operation! {
            impl $name [$periods] |$worker, $uid, $now, $req| $body
        }
    };
    (impl $command:ty [$periods:ident] |$worker:ident, $uid:ident, $now:ident, $value:ident|
        $body:expr $(; $extra:item)*
    ) => {
        impl $crate::execution::Operation for $command {
            type Output = $crate::ShardReply;
            const PERIODS: $crate::execution::Periods = $crate::execution::Periods::$periods;

            fn run(
                self,
                $worker: &mut $crate::ShardWorker,
                $uid: &str,
                $now: i64,
            ) -> $crate::ShardResult {
                let $value = self;
                $body
            }

            $($extra)*
        }
    };
    ($(#[$doc:meta])* $name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }
        [$periods:ident $(-> $output:ty)?] |$worker:ident, $uid:ident, $now:ident| $body:expr
    ) => {
        $(#[$doc])*
        pub struct $name {
            $($(#[$attr])* pub $field: $ty,)*
        }

        impl $crate::execution::Operation for $name {
            type Output = player_operation!(@output $($output)?);
            const PERIODS: $crate::execution::Periods = $crate::execution::Periods::$periods;

            fn run(
                self,
                $worker: &mut $crate::ShardWorker,
                $uid: &str,
                $now: i64,
            ) -> $crate::ShardResult<Self::Output> {
                let Self { $($field,)* } = self;
                $body
            }
        }
    };
    (@output) => { $crate::ShardReply };
    (@output $output:ty) => { $output };
}

// 每条规则先接收候选玩家状态。user 只提交分区，event 还提取当次新增通知。
// 回执的圆括号传原生字段，方括号指定需序列化的 JSON 字段。
macro_rules! player_rules {
    (|$now:ident, $player:ident| $(
        $(#[$doc:meta])* $name:ident $fields:tt [$policy:ident $op:ident]
        |$package:tt $(: $missing:literal)?| $result:tt = $($rule:ident)::+ ($($arg:expr),* $(,)?)
        $(map_err($map:path))? $(log($($log:tt)+))? $(reject($condition:expr, $reason:literal))?
        => $response:ident $(($($prefix:expr),+))? $([$json:expr])?;
    )+) => {
        $(player_operation! {
            $(#[$doc])* $name $fields [Ordinary] |worker, uid, $now|
                player_rules!(@commit $policy, worker, uid, $now, $op, |$player, $package| {
                    $(let $package = $package.ok_or_else(|| $crate::ShardError::internal($missing))?;)?
                    $player.player.record_rule(stringify!($($rule)::+));
                    let $result = $($rule)::+(&mut $player.player $(, $arg)*)$(.map_err($map))? ?;
                    $(operation_info!($($log)+);)?
                    $(if $condition {
                        return Err(dtnext_rules::RuleError::bad_request($reason).into());
                    })?
                    player_rules!(@reply $player, $response $(($($prefix),+))? $([$json])?)
                })
        })+
    };
    (@commit user, $worker:ident, $uid:ident, $now:ident, $op:ident, $run:expr) => {
        $worker.commit_user_request_checked($uid, $now, $crate::persist::$op, $run)
    };
    (@commit event, $worker:ident, $uid:ident, $now:ident, $op:ident, $run:expr) => {
        $worker.commit_event_request($uid, $now, $crate::persist::$op, $run)
    };
    (@commit building, $worker:ident, $uid:ident, $now:ident, $op:ident, $run:expr) => {
        $worker.commit_building_request($uid, $now, $crate::persist::$op, $run)
    };
    (@commit timed, $worker:ident, $uid:ident, $now:ident, $op:ident, $run:expr) => {
        $worker.commit_timed_building_request($uid, $now, $crate::persist::$op, $run)
    };
    (@reply $player:ident, $response:ident [$json:expr]) => {
        $player.json_delta_reply(&$json, dtnext_contract::response::$response)
    };
    (@reply $player:ident, $response:ident $(($($prefix:expr),+))?) => {
        Ok($player.delta_reply(|delta| dtnext_contract::response::$response($($($prefix,)+)? delta)))
    };
}

macro_rules! activity_operation {
    ($name:ident $fields:tt [$operation:ident, $missing:literal]
        |$player:ident, $package:ident, $uid:ident, $now:ident| $body:block
    ) => {
        player_operation! {
            $name $fields [Ordinary] |worker, $uid, $now|
                worker.commit_package_request(
                    $uid, $now, $crate::persist::$operation, $missing,
                    |$player, $package| $body,
                )
        }
    };
    (impl $command:ty [$operation:ident, $missing:literal]
        |$player:ident, $package:ident, $uid:ident, $now:ident, $value:ident| $body:block
    ) => {
        player_operation! {
            impl $command [Ordinary] |worker, $uid, $now, $value|
                worker.commit_package_request(
                    $uid, $now, $crate::persist::$operation, $missing,
                    |$player, $package| $body,
                )
        }
    };
}

// 同一枚举的各变体共享周期和投递策略，字段声明同时用于分发解构。
macro_rules! player_commands {
    ($command:ident [$periods:ident] |$worker:ident, $uid:ident, $now:ident|
        $(prepare $prepare:block)?
        { $(
            $(#[$doc:meta])* $variant:ident
            $( { $($field:ident : $ty:ty),+ $(,)? } )?
            $( ( $value:ident : $arg:ty ) )?
            => $method:ident($($param:expr),* $(,)?);
        )+ }
        $($extra:item)*
    ) => {
        pub enum $command {
            $( $(#[$doc])* $variant $( { $($field: $ty,)+ } )? $( ($arg) )?, )+
        }

        player_operation! {
            impl $command [$periods]
            |$worker, $uid, $now, command| {
                $($prepare;)?
                match command {
                    $( Self::$variant $( { $($field,)+ } )? $( ($value) )? =>
                        $worker.$method($uid, $now $(, $param)*), )+
                }
            }
            ; fn command_name(&self) -> &'static str {
                match self {
                    $(Self::$variant $( { $($field: _,)+ } )? $( (player_commands!(@ignore $value)) )? =>
                        concat!(stringify!($command), "::", stringify!($variant)),)+
                }
            }
            $(; $extra)*
        }
    };
    (@ignore $field:ident) => { _ };
}
