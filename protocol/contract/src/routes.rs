#[derive(Debug)]
pub struct Endpoint<R> {
    pub path: &'static str,
    pub status: u16,
    pub auth: bool,
    pub route: R,
}

fn lookup<R: 'static>(table: &'static [Endpoint<R>], path: &str) -> Option<&'static Endpoint<R>> {
    table.binary_search_by_key(&path, |entry| entry.path).ok().map(|index| &table[index])
}

pub fn find_get(path: &str) -> Option<&'static Endpoint<GetRoute>> {
    lookup(GET, path)
}

pub fn find_post(path: &str) -> Option<&'static Endpoint<PostRoute>> {
    lookup(POST, path)
}

macro_rules! get_routes {
    ($($variant:ident => $domain:ident::$action:ident($($parser:ident)?),)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum GetRoute {
            $($variant,)*
        }

        #[macro_export]
        macro_rules! define_get_dispatch {
            ($bindings:ident, $ctx:ident, $reply:ty, $bad:path) => {
                pub(super) async fn dispatch_get(route: $crate::GetRoute, ctx: $ctx<'_>, query: &str) -> $reply {
                    match route {
                        $($crate::GetRoute::$variant => $bindings::$domain::$action(ctx $(,
                            match $crate::query::$parser::parse(query) {
                                Some(req) => req,
                                None => return $bad(),
                            }
                        )?).await,)*
                    }
                }
            };
        }
    };
}

macro_rules! post_routes {
    ($($kind:ident $domain:ident $dispatch:ident {
        $($variant:ident => $action:ident $input:tt,)*
    })*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum PostRoute {
            $($kind(handler::$kind),)*
        }

        pub mod handler {
            $(
                #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
                pub enum $kind {
                    $($variant,)*
                }
            )*
        }

        #[macro_export]
        macro_rules! for_each_post_handler {
            $(($domain, $emit:ident) => {
                $($emit!($action, $variant, $input);)*
            };)*
        }

        #[macro_export]
        macro_rules! define_post_dispatch {
            ($bindings:ident, $ctx:ident, $bytes:ty, $reply:ty, $bad:path) => {
                pub(super) async fn dispatch(route: $crate::PostRoute, ctx: $ctx<'_>, body: $bytes) -> $reply {
                    match route {
                        $($crate::PostRoute::$kind(action) => $dispatch(action, ctx, body).await,)*
                    }
                }

                $(
                    async fn $dispatch(action: $crate::handler::$kind, ctx: $ctx<'_>, body: $bytes) -> $reply {
                        match action {
                            $($crate::handler::$kind::$variant => $bindings::$domain::$action(
                                ctx, $crate::define_post_dispatch!(@decode body, $bad, $input)
                            ).await,)*
                        }
                    }
                )*
            };
            (@decode $data:ident, $error:path, (ignored)) => { () };
            (@decode $data:ident, $error:path, (raw)) => { $data };
            (@decode $data:ident, $error:path, (fallible $parser:ident)) => {
                $crate::request::$parser::parse(&$data)
            };
            (@decode $data:ident, $error:path, ($parser:ident $fields:tt)) => {
                match $crate::request::$parser::parse(&$data) {
                    Ok(req) => req,
                    Err(_) => return $error(),
                }
            };
        }
    };
}
