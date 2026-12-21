#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeKind {
    Plain,
    Delta,
    Init,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Route {
    Get(GetRoute),
    Post(PostRoute),
}

#[derive(Debug)]
pub struct Endpoint {
    pub service: &'static str,
    pub path: &'static str,
    pub method: Method,
    pub request: Option<&'static str>,
    pub response: &'static str,
    pub envelope: EnvelopeKind,
    pub priority: u8,
    pub status: u16,
    pub implemented: bool,
    pub source: &'static str,
    pub route: Option<Route>,
    pub auth: bool,
    pub client_surface: bool,
    pub client_types: bool,
}

impl Endpoint {
    pub fn post_route(&self) -> Option<PostRoute> {
        match self.route {
            Some(Route::Post(post)) => Some(post),
            _ => None,
        }
    }
}

pub fn all() -> &'static [Endpoint] {
    ENDPOINTS
}

pub fn find_by_path(path: &str) -> Option<&'static Endpoint> {
    ENDPOINTS
        .binary_search_by(|e| e.path.cmp(path))
        .ok()
        .map(|i| &ENDPOINTS[i])
}

pub fn find_endpoint(method: Method, path: &str) -> Option<&'static Endpoint> {
    let i = ENDPOINTS.partition_point(|e| (e.path, e.method) < (path, method));
    ENDPOINTS.get(i).filter(|e| e.path == path && e.method == method)
}

pub fn find_by_service(service: &str) -> Option<&'static Endpoint> {
    if service.starts_with('/') {
        ENDPOINTS.iter().find(|e| e.service == service)
    } else {
        ENDPOINTS.iter().find(|e| e.service.strip_prefix('/') == Some(service))
    }
}

pub fn implemented() -> impl Iterator<Item = &'static Endpoint> {
    ENDPOINTS.iter().filter(|e| e.implemented)
}

macro_rules! endpoint {
    (@route Get $variant:ident) => { Some(Route::Get(GetRoute::$variant)) };
    (@route Post $domain:ident::$variant:ident) => {
        Some(Route::Post(PostRoute::$domain(handler::$domain::$variant)))
    };
    (@route $method:ident) => { None };
    ($path:literal, $method:ident $($route:ident)::*, $request:expr, $response:literal,
     $envelope:ident, $priority:literal, $source:literal $(, $key:ident: $value:expr)*) => {{
        let route = endpoint!(@route $method $($route)::*);
        Endpoint {
            $($key: $value,)*
            ..Endpoint {
                service: $path,
                path: $path,
                method: Method::$method,
                request: $request,
                response: $response,
                envelope: EnvelopeKind::$envelope,
                priority: $priority,
                status: 200,
                implemented: route.is_some(),
                source: $source,
                route,
                auth: true,
                client_surface: true,
                client_types: true,
            }
        }
    }};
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
