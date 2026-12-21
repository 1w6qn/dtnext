// 同形操作直接绑定到领域处理函数，字段由调用方在所属模块构造。
macro_rules! player_operation {
    (|$uid:ident, $now:ident| $(
        $(#[$doc:meta])* $name:ident $fields:tt $periods:tt => $method:ident($($arg:expr),* $(,)?);
    )+) => {
        $(player_operation! {
            $(#[$doc])* $name $fields $periods
            |worker, $uid, $now| worker.$method($uid, $now $(, $arg)*)
        })+
    };
    (impl $command:ty [$periods:ident] |$worker:ident, $uid:ident, $now:ident, $value:ident| $body:expr) => {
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
