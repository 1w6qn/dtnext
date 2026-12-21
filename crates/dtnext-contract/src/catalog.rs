macro_rules! catalog {
    ($codes:literal, $mappings:literal;
     $($path:literal
        [$($code:literal, $kind:ident, $refs:literal, $implemented:literal)?]
        [$($request:expr, $response:expr, $base:expr, $envelope:ident, $confidence:literal,
           [$($input:literal: $input_ty:literal),*], [$($output:literal: $output_ty:literal),*])?];
     )*) => {
        pub mod surface {
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub enum MatchKind {
                Exact,
                Segment,
                Loose,
                Missing,
            }

            #[derive(Debug)]
            pub struct ServiceCode {
                pub code: &'static str,
                pub path: &'static str,
                pub kind: MatchKind,
                pub refs: u32,
                pub implemented: bool,
            }

            pub const CODE_COUNT: usize = $codes;
            pub static ALL: &[ServiceCode] = &[
                $($(ServiceCode {
                    code: $code,
                    path: $path,
                    kind: MatchKind::$kind,
                    refs: $refs,
                    implemented: $implemented,
                },)?)*
            ];

            /// 同一路径有多个服务码时返回第一项。
            pub fn find(path: &str) -> Option<&'static ServiceCode> {
                ALL.iter().find(|code| code.path == path)
            }

            pub fn domain(path: &str) -> &str {
                path.trim_start_matches('/').split('/').next().unwrap_or("")
            }
        }

        pub mod types {
            use crate::EnvelopeKind;

            #[derive(Debug)]
            pub struct FieldSpec {
                pub name: &'static str,
                pub ty: &'static str,
            }

            #[derive(Debug)]
            pub struct TypeMapping {
                pub path: &'static str,
                pub request: Option<&'static str>,
                pub response: Option<&'static str>,
                pub response_base: Option<&'static str>,
                pub envelope: EnvelopeKind,
                pub confidence: &'static str,
                pub request_fields: &'static [FieldSpec],
                pub response_fields: &'static [FieldSpec],
            }

            pub const MAPPING_COUNT: usize = $mappings;
            pub static MAPPINGS: &[TypeMapping] = &[
                $($(TypeMapping {
                    path: $path,
                    request: $request,
                    response: $response,
                    response_base: $base,
                    envelope: EnvelopeKind::$envelope,
                    confidence: $confidence,
                    request_fields: &[$(FieldSpec { name: $input, ty: $input_ty }),*],
                    response_fields: &[$(FieldSpec { name: $output, ty: $output_ty }),*],
                },)?)*
            ];

            pub fn find(path: &str) -> Option<&'static TypeMapping> {
                MAPPINGS.iter().find(|mapping| mapping.path == path)
            }
        }
    };
}
