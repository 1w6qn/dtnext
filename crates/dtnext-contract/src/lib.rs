//! 协议契约：端点表由 tools/contract-gen 从 contracts/endpoints.json 生成，
//! 客户端全量 ServiceCode 面由 contracts/service-codes.json 生成到 `generated::surface`。
//!
//! 目标（design §6）：请求/响应类型、校验器、编码器都由客户端契约生成；
//! 当前已生成端点表、请求体解析、路由/handler 注册表与服务码覆盖表。

pub mod body;
pub mod generated;

pub use body::{Body, BodyError, BodyMode};
pub use generated::{
    all, find_by_path, find_by_service, find_endpoint, implemented, request, surface, Endpoint,
    EnvelopeKind, Handler, Method,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_time_routes_present() {
        let general = find_by_path("/general/v1/server_time").expect("general server_time");
        assert_eq!(general.method, Method::Get);
        assert!(general.implemented);
        assert_eq!(general.response, "ServerTimeResponse");

        let auth = find_by_path("/auth/general/v1/server_time").expect("auth server_time");
        assert_eq!(auth.method, Method::Get);
        assert!(auth.implemented);
    }

    #[test]
    fn service_lookup_normalizes_leading_slash() {
        assert!(find_by_service("account/login").is_some());
        assert!(find_by_service("/account/login").is_some());
        assert!(find_by_service("account/does-not-exist").is_none());
    }

    #[test]
    fn endpoints_sorted_by_path() {
        let paths: Vec<&str> = all().iter().map(|e| e.path).collect();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted);
    }

    #[test]
    fn generated_request_parsers_follow_the_manifest() {
        use crate::request::{
            AssignCharRequest, BatchChangeWorkCharRequest, LoginRequest, SettleManufactureRequest,
            UseItemRequest,
        };

        // lenient：垃圾 body 不报错，字段全缺省。
        assert_eq!(LoginRequest::parse(b"not json").unwrap().token, None);
        assert_eq!(
            LoginRequest::parse(br#"{"token":"alice"}"#).unwrap().token.as_deref(),
            Some("alice")
        );

        // strict-object + 必填字段 + 数字/数字字符串兼容。
        let use_item =
            UseItemRequest::parse(br#"{"itemId":"30011","instId":5,"cnt":"3"}"#).unwrap();
        assert_eq!(use_item.item_id, "30011");
        assert_eq!(use_item.inst_id.as_deref(), Some("5"));
        assert_eq!(use_item.count, Some(3));
        assert!(UseItemRequest::parse(b"{}").is_err());
        assert!(UseItemRequest::parse(br#"{"itemId":30011}"#).is_err());

        // nullable-object：空体/null 都用默认值，非法 JSON 报错。
        let settle = SettleManufactureRequest::parse(b"").unwrap();
        assert_eq!(settle.room_slot_ids, None);
        assert_eq!(settle.supplement, None);
        assert!(SettleManufactureRequest::parse(b"null").is_ok());
        assert!(SettleManufactureRequest::parse(b"not json").is_err());
        let settle = SettleManufactureRequest::parse(
            br#"{"roomSlotIdList":["slot_25"],"supplement":2}"#,
        )
        .unwrap();
        assert_eq!(settle.room_slot_ids, Some(vec!["slot_25".to_string()]));
        assert_eq!(settle.supplement, Some(2));
        assert!(SettleManufactureRequest::parse(br#"{"roomSlotIdList":"slot_25"}"#).is_err());

        // strict-object：从 build_rows 带过来的必填校验。
        assert!(AssignCharRequest::parse(b"{}").is_err());
        assert!(AssignCharRequest::parse(br#"{"roomSlotId":"slot_3"}"#).is_err());
        let assign =
            AssignCharRequest::parse(br#"{"roomSlotId":"slot_3","charInstIdList":[11,-1]}"#)
                .unwrap();
        assert_eq!(assign.room_slot_id, "slot_3");
        assert_eq!(assign.char_inst_ids, vec![11, -1]);

        // optional-object + 别名：空体是官方"自动换班"，字段可缺省。
        let batch = BatchChangeWorkCharRequest::parse(b"{}").unwrap();
        assert_eq!(batch.room_slot_id, None);
        assert_eq!(batch.char_inst_ids, None);
        let batch =
            BatchChangeWorkCharRequest::parse(br#"{"slotId":"slot_3","charInstIds":[11,"22"]}"#)
                .unwrap();
        assert_eq!(batch.room_slot_id.as_deref(), Some("slot_3"));
        assert_eq!(batch.char_inst_ids, Some(vec![11, 22]));
    }

    #[test]
    fn generated_body_modes_are_declared_per_request_type() {
        use crate::body::BodyMode;
        assert_eq!(crate::request::LoginRequest::BODY_MODE, BodyMode::Lenient);
        assert_eq!(crate::request::UseItemRequest::BODY_MODE, BodyMode::StrictObject);
        assert_eq!(
            crate::request::SettleManufactureRequest::BODY_MODE,
            BodyMode::NullableObject
        );
        assert_eq!(
            crate::request::AssignCharRequest::BODY_MODE,
            BodyMode::StrictObject
        );
        assert_eq!(
            crate::request::BatchChangeWorkCharRequest::BODY_MODE,
            BodyMode::OptionalObject
        );
    }

    #[test]
    fn every_implemented_endpoint_has_a_unique_handler() {
        let mut seen: std::collections::BTreeSet<Handler> = std::collections::BTreeSet::new();
        for endpoint in all() {
            if endpoint.implemented {
                let handler = endpoint
                    .handler
                    .unwrap_or_else(|| panic!("implemented endpoint {} has no handler", endpoint.path));
                assert!(
                    seen.insert(handler),
                    "duplicate handler {:?} at {}",
                    handler,
                    endpoint.path
                );
            } else {
                assert!(
                    endpoint.handler.is_none(),
                    "planned endpoint {} must not declare a handler",
                    endpoint.path
                );
            }
        }
        assert_eq!(seen.len(), implemented().count());
    }

    #[test]
    fn surface_lists_the_whole_client_service_code_space() {
        assert_eq!(surface::CODE_COUNT, 348);
        assert_eq!(surface::ALL.len(), 348);
        let unique: std::collections::BTreeSet<&str> =
            surface::ALL.iter().map(|code| code.path).collect();
        assert_eq!(unique.len(), 347, "347 unique paths; one alias pair is expected");
        // 归一化：全部带前导斜杠、无尾随空格（原始字面量里的畸形已在清单里修掉）。
        for code in surface::ALL {
            assert!(code.path.starts_with('/'), "{} is not normalized", code.code);
            assert_eq!(code.path.trim(), code.path, "{} has stray whitespace", code.code);
        }
    }

    #[test]
    fn every_client_surface_endpoint_is_a_known_service_code() {
        let mut client = 0;
        for endpoint in all() {
            if endpoint.client_surface {
                client += 1;
                let code = surface::find(endpoint.path).unwrap_or_else(|| {
                    panic!("{} is not a client service code", endpoint.path)
                });
                assert_eq!(code.implemented, endpoint.implemented, "{}", endpoint.path);
            } else {
                assert!(
                    surface::find(endpoint.path).is_none(),
                    "{} is generic, so it must not be a client service code",
                    endpoint.path
                );
            }
        }
        assert_eq!(client, 9, "9 endpoints map to client service codes");
        assert_eq!(
            surface::ALL.iter().filter(|code| code.implemented).count(),
            9,
            "every covered service code corresponds to an implemented endpoint"
        );
    }

    #[test]
    fn surface_coverage_matches_the_building_slices() {
        let building: Vec<_> = surface::ALL
            .iter()
            .filter(|code| surface::domain(code.path) == "building")
            .collect();
        assert_eq!(building.len(), 64, "client exposes 64 building service codes");
        let done: Vec<&str> = building
            .iter()
            .filter(|code| code.implemented)
            .map(|code| code.path)
            .collect();
        assert_eq!(
            done,
            vec![
                "/building/assignChar",
                "/building/batchChangeWorkChar",
                "/building/settleManufacture",
                "/building/sync",
            ]
        );
    }

    #[test]
    fn surface_match_kinds_are_documented() {
        use crate::surface::MatchKind;
        let count = |kind: MatchKind| surface::ALL.iter().filter(|c| c.kind == kind).count();
        assert_eq!(count(MatchKind::Exact), 193);
        assert_eq!(count(MatchKind::Segment), 134);
        assert_eq!(count(MatchKind::Loose), 15);
        assert_eq!(count(MatchKind::Missing), 6);
        assert_eq!(surface::domain("/building/sync"), "building");
        assert_eq!(surface::domain("/sync"), "sync");
        assert_eq!(surface::find("/account/login").map(|code| code.code), Some("LOGIN"));
        assert_eq!(
            surface::find("/building/visitBuilding").map(|code| code.code),
            Some("BUILDING_VISIT_BUILDING"),
            "alias pair keeps the first row after sorting"
        );
    }

    #[test]
    fn routing_lookup_uses_method_and_path() {
        let general = find_endpoint(Method::Get, "/general/v1/server_time").expect("GET server_time");
        assert_eq!(general.handler, Some(Handler::ServerTime));
        assert!(!general.auth);
        assert!(find_endpoint(Method::Post, "/general/v1/server_time").is_none());

        let login = find_endpoint(Method::Post, "/account/login").expect("POST login");
        assert_eq!(login.handler, Some(Handler::Login));
        assert!(!login.auth);

        let sync = find_endpoint(Method::Post, "/building/sync").expect("POST building/sync");
        assert_eq!(sync.handler, Some(Handler::BuildingSync));
        assert!(sync.auth);

        assert!(find_endpoint(Method::Post, "/account/does-not-exist").is_none());
        assert!(find_endpoint(Method::Get, "/account/login").is_none());
    }
}
