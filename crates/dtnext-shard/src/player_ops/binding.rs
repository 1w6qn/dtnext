// 日志过滤与订阅依赖迁移前的 target，合并处理函数时保留原分类。
macro_rules! operation_info {
    (worker, $($fields:tt)+) => {
        tracing::info!(target: concat!(module_path!(), "::worker"), $($fields)+)
    };
    ($module:literal, $($fields:tt)+) => {
        tracing::info!(target: concat!("dtnext_shard::", $module), $($fields)+)
    };
}

// 同形操作直接绑定到领域处理函数，字段由调用方在所属模块构造。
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
            $(; $extra)*
        }
    };
}
