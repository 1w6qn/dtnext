macro_rules! request {
    ($name:ident, $mode:ident, $body:ident { $($field:ident: $ty:ty = $read:expr),* $(,)? }) => {
        #[derive(Debug, Clone, Default, PartialEq)]
        pub struct $name {
            $(pub $field: $ty,)*
        }

        impl $name {
            pub const BODY_MODE: $crate::BodyMode = $crate::BodyMode::$mode;

            pub fn parse(bytes: &[u8]) -> Result<Self, $crate::BodyError> {
                let $body = &mut $crate::Body::parse(bytes, Self::BODY_MODE)?;
                Ok(Self { $($field: $read,)* })
            }
        }
    };
}

macro_rules! response {
    ($name:ident { $($arg:ident: $ty:ty => $kind:ident($wire:literal)),* $(,)? }) => {
        pub fn $name($($arg: $ty),*) -> Vec<u8> {
            $crate::encode::body(&[$(($wire, $crate::encode::Part::$kind($arg))),*])
        }
    };
}

pub(crate) use {request, response};
