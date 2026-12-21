macro_rules! request {
    ([$($name:ident),+ $(,)?], $mode:ident $fields:tt) => {
        $(request!($name, $mode $fields);)+
    };
    ($name:ident, $mode:ident {
        $($field:ident: $reader:ident($primary:literal $(, $alias:literal)*)
            $(=> $check:ident($($arg:expr),*))?),* $(,)?
    }) => {
        #[derive(Debug, Clone, Default, PartialEq)]
        pub struct $name {
            $(pub $field: request!(@type $reader),)*
        }

        impl $name {
            pub const BODY_MODE: $crate::BodyMode = $crate::BodyMode::$mode;

            /// 用契约的主字段名传递解析后的命令。别名只在读取时生效。
            #[cfg(feature = "routes")]
            pub fn into_args(self) -> serde_json::Value {
                serde_json::Value::Object(serde_json::Map::from_iter([
                    $(($primary.to_owned(), serde_json::Value::from(self.$field)),)*
                ]))
            }

            pub fn parse(bytes: &[u8]) -> Result<Self, $crate::BodyError> {
                let _body = &mut $crate::Body::parse(bytes, Self::BODY_MODE)?;
                Ok(Self {
                    $($field: request!(@read _body, $reader, [$primary $(, $alias)*]
                        $(=> $check($($arg),*))?),)*
                })
            }
        }
    };
    (@read $body:ident, $reader:ident, [$first:literal $(, $alias:literal)*] => $check:ident($($arg:expr),*)) => {
        $crate::body::$check($first, $body.$reader(&[$first $(, $alias)*])?, $($arg),*)?
    };
    (@read $body:ident, project_string, $names:expr) => { $body.project_string(&$names) };
    (@read $body:ident, project_i64, $names:expr) => { $body.project_i64(&$names) };
    (@read $body:ident, project_i64_list, $names:expr) => { $body.project_i64_list(&$names) };
    (@read $body:ident, project_i64_items, $names:expr) => { $body.project_i64_items(&$names) };
    (@read $body:ident, project_string_items, $names:expr) => { $body.project_string_items(&$names) };
    (@read $body:ident, $reader:ident, $names:expr) => { $body.$reader(&$names)? };

    (@type string) => { Option<String> };
    (@type required_string) => { String };
    (@type required_nullable_string) => { Option<String> };
    (@type string_or_integer) => { Option<String> };
    (@type required_string_or_integer) => { String };
    (@type string_or_number) => { Option<String> };
    (@type i64) => { Option<i64> };
    (@type required_i64) => { i64 };
    (@type i64_list) => { Option<Vec<i64>> };
    (@type required_i64_list) => { Vec<i64> };
    (@type string_list) => { Option<Vec<String>> };
    (@type required_string_list) => { Vec<String> };
    (@type json) => { serde_json::Value };
    (@type required_json) => { serde_json::Value };
    (@type bool) => { Option<bool> };
    (@type required_bool) => { bool };
    (@type project_string) => { Option<String> };
    (@type project_i64) => { Option<i64> };
    (@type project_i64_list) => { Option<Vec<i64>> };
    (@type project_i64_items) => { Option<Vec<Option<i64>>> };
    (@type project_string_items) => { Option<Vec<Option<String>>> };
}

macro_rules! response {
    ($name:ident { $($arg:ident: $kind:ident $(($wire:literal))?),* $(,)? }) => {
        pub fn $name($($arg: response!(@type $kind)),*) -> Vec<u8> {
            $crate::encode::body(&[$((
                response!(@wire $arg $kind $($wire)?),
                $crate::encode::Part::$kind($arg),
            )),*])
        }
    };
    (@wire $arg:ident $kind:ident $wire:literal) => { $wire };
    (@wire $arg:ident Delta) => { "playerDataDelta" };
    (@wire $arg:ident $kind:ident) => { stringify!($arg) };
    (@type I64) => { i64 };
    (@type Bool) => { bool };
    (@type Json) => { &[u8] };
    (@type OptionalJson) => { Option<&[u8]> };
    (@type Delta) => { &[u8] };
}

pub(crate) use {request, response};
