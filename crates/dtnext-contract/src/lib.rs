//! 协议契约：端点表由 tools/contract-gen 从 contracts/endpoints.json 生成，
//! 客户端全量 ServiceCode 面由 contracts/service-codes.json 生成到 `generated::surface`，
//! 客户端路径 -> 请求/响应类映射由 contracts/type-map.json 生成到 `generated::types`。
//!
//! 目标（design §6）：请求/响应类型、校验器、编码器都由客户端契约生成；
//! 当前已生成端点表、请求体解析（含值域校验）、路由/handler 注册表、响应体编码器、统一错误响应（含 {msg}
//! 动态模板）、业务 result 码、服务码覆盖表与类型映射表。

pub mod body;
pub mod encode;
pub mod generated;

pub use body::{Body, BodyError, BodyMode};
pub use generated::{
    all, errors, find_by_path, find_by_service, find_endpoint, implemented, request, response,
    results, surface, types, Endpoint, EnvelopeKind, Handler, Method,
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
            BuildingAssignCharRequest, BuildingBatchChangeWorkCharRequest, LoginRequest, BuildingSettleManufactRequest,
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
        let settle = BuildingSettleManufactRequest::parse(b"").unwrap();
        assert_eq!(settle.room_slot_ids, None);
        assert_eq!(settle.supplement, None);
        assert!(BuildingSettleManufactRequest::parse(b"null").is_ok());
        assert!(BuildingSettleManufactRequest::parse(b"not json").is_err());
        let settle = BuildingSettleManufactRequest::parse(
            br#"{"roomSlotIdList":["slot_25"],"supplement":2}"#,
        )
        .unwrap();
        assert_eq!(settle.room_slot_ids, Some(vec!["slot_25".to_string()]));
        assert_eq!(settle.supplement, Some(2));
        assert!(BuildingSettleManufactRequest::parse(br#"{"roomSlotIdList":"slot_25"}"#).is_err());

        // strict-object：从 build_rows 带过来的必填校验。
        assert!(BuildingAssignCharRequest::parse(b"{}").is_err());
        assert!(BuildingAssignCharRequest::parse(br#"{"roomSlotId":"slot_3"}"#).is_err());
        let assign =
            BuildingAssignCharRequest::parse(br#"{"roomSlotId":"slot_3","charInstIdList":[11,-1]}"#)
                .unwrap();
        assert_eq!(assign.room_slot_id, "slot_3");
        assert_eq!(assign.char_inst_ids, vec![11, -1]);

        // optional-object + 别名：空体是官方"自动换班"，字段可缺省。
        let batch = BuildingBatchChangeWorkCharRequest::parse(b"{}").unwrap();
        assert_eq!(batch.room_slot_id, None);
        assert_eq!(batch.char_inst_ids, None);
        let batch =
            BuildingBatchChangeWorkCharRequest::parse(br#"{"slotId":"slot_3","charInstIds":[11,"22"]}"#)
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
            crate::request::BuildingSettleManufactRequest::BODY_MODE,
            BodyMode::NullableObject
        );
        assert_eq!(
            crate::request::BuildingAssignCharRequest::BODY_MODE,
            BodyMode::StrictObject
        );
        assert_eq!(
            crate::request::BuildingBatchChangeWorkCharRequest::BODY_MODE,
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
        assert_eq!(client, 25, "25 endpoints map to client service codes");
        assert_eq!(
            surface::ALL.iter().filter(|code| code.implemented).count(),
            25,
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
                "/building/addPresetQueue",
            "/building/assignChar",
                "/building/batchChangeWorkChar",
                "/building/batchRestChar",
                "/building/buildRoom",
                "/building/buyLabor",
                "/building/changeBGM",
                "/building/changeManufactureSolution",
                "/building/cleanRoomSlot",
                "/building/completeUpgradeRoom",
                "/building/degradeRoom",
            "/building/deletePresetQueue",
            "/building/editPresetQueue",
                "/building/setBuildingAssist",
                "/building/setPrivateDormOwner",
                "/building/settleManufacture",
                "/building/sync",
                "/building/upgradeRoom",
                "/building/useOnePresetQueue",
                "/building/workshopSynthesis",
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
    fn type_map_covers_the_whole_client_surface() {
        assert_eq!(types::MAPPING_COUNT, surface::ALL.len());
        assert_eq!(types::MAPPINGS.len(), surface::ALL.len());
        let mapped: std::collections::BTreeSet<&str> =
            types::MAPPINGS.iter().map(|mapping| mapping.path).collect();
        let surface_paths: std::collections::BTreeSet<&str> =
            surface::ALL.iter().map(|code| code.path).collect();
        assert_eq!(mapped, surface_paths);
        let paths: Vec<&str> = types::MAPPINGS.iter().map(|mapping| mapping.path).collect();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted, "MAPPINGS must stay sorted by path");
    }

    #[test]
    fn implemented_endpoints_use_the_client_contract_types() {
        for endpoint in all() {
            if !endpoint.implemented {
                continue;
            }
            let mapping = types::find(endpoint.path);
            if !endpoint.client_types {
                // server_time / syncPushMessage 的类型由服务端定义，不要求对上客户端类。
                continue;
            }
            let mapping = mapping
                .unwrap_or_else(|| panic!("{} has no client type mapping", endpoint.path));
            assert_eq!(
                mapping.response,
                Some(endpoint.response),
                "{} response must be the client contract class",
                endpoint.path
            );
            assert_eq!(mapping.envelope, endpoint.envelope, "{}", endpoint.path);
        }
        // syncData 是唯一的 init 包络；业务端点都是 delta。
        let sync_data = types::find("/account/syncData").expect("syncData mapping");
        assert_eq!(sync_data.envelope, EnvelopeKind::Init);
        assert_eq!(sync_data.response_base, Some("PlayerInitResponse"));
        let building_sync = types::find("/building/sync").expect("building/sync mapping");
        assert_eq!(building_sync.envelope, EnvelopeKind::Delta);
        assert_eq!(building_sync.response_base, Some("PlayerDeltaResponse"));
        let login = types::find("/account/login").expect("login mapping");
        assert_eq!(login.envelope, EnvelopeKind::Plain);
        assert_eq!(login.response_base, None);
    }

    #[test]
    fn type_map_records_confidence_tiers() {
        const TIERS: [&str; 7] = [
            "exact",
            "domain-stripped",
            "suffix",
            "prefix-exact",
            "prefix-domain-stripped",
            "prefix-suffix",
            "manual-override",
        ];
        for mapping in types::MAPPINGS {
            if mapping.request.is_none() && mapping.response.is_none() {
                continue;
            }
            assert!(
                TIERS.contains(&mapping.confidence),
                "{} has unknown confidence {:?}",
                mapping.path,
                mapping.confidence
            );
        }
        assert_eq!(
            types::find("/building/assignChar").map(|mapping| mapping.confidence),
            Some("exact")
        );
        assert_eq!(
            types::find("/building/settleManufacture").map(|mapping| mapping.confidence),
            Some("prefix-exact"),
            "manufacture ~ manufact needs the prefix tier"
        );
        // 客户端没有 syncPushMessage 的请求/响应类（推送轮询由服务端定义）。
        let push = types::find("/account/syncPushMessage").expect("push mapping");
        assert!(push.request.is_none() && push.response.is_none());
    }

    #[test]
    fn type_map_field_specs_come_from_the_client_classes() {
        let fields = |path: &str| -> Vec<(&'static str, &'static str)> {
            let mapping = types::find(path).unwrap_or_else(|| panic!("{path} mapping"));
            mapping
                .request_fields
                .iter()
                .map(|field| (field.name, field.ty))
                .collect()
        };
        assert_eq!(
            fields("/building/assignChar"),
            vec![("roomSlotId", "string"), ("charInstIdList", "List<int>")]
        );
        assert_eq!(
            fields("/building/settleManufacture"),
            vec![("roomSlotIdList", "List<string>"), ("supplement", "int")]
        );
        assert_eq!(
            fields("/user/useItem"),
            vec![("instId", "int"), ("itemId", "string"), ("cnt", "int")]
        );
        // 官方客户端换班请求没有字段：清单里那两个字段必须显式标 compat。
        assert!(fields("/building/batchChangeWorkChar").is_empty());

        let sync_data = types::find("/account/syncData").expect("syncData mapping");
        assert_eq!(
            sync_data
                .response_fields
                .iter()
                .map(|field| (field.name, field.ty))
                .collect::<Vec<_>>(),
            vec![("user", "JObject"), ("result", "int"), ("ts", "long")]
        );
        let login = types::find("/account/login").expect("login mapping");
        assert!(login
            .request_fields
            .iter()
            .any(|field| field.name == "token" && field.ty == "string"));
        assert_eq!(login.response, Some("LoginResponse"));
    }

    #[test]
    fn manual_type_override_is_marked_in_the_type_map() {
        // 启发式覆盖不到的路径（类名省略了 Solution）必须由手工覆盖补上，
        // 且覆盖记录要能被识别（confidence = manual-override）。
        let mapping = types::find("/building/changeManufactureSolution").expect("override mapping");
        assert_eq!(mapping.confidence, "manual-override");
        assert_eq!(mapping.request, Some("BuildingChangeManufactRequest"));
        assert_eq!(mapping.response, Some("BuildingChangeManufactResponse"));
        assert_eq!(mapping.envelope, EnvelopeKind::Delta);
        assert!(mapping.request_fields.iter().any(|field| field.name == "roomSlotId"));
        assert!(mapping.request_fields.iter().any(|field| field.name == "targetFormulaId"));
        assert!(mapping.request_fields.iter().any(|field| field.name == "solutionCount"));
    }

    #[test]
    fn change_manufacture_solution_endpoint_is_wired() {
        let endpoint = find_endpoint(Method::Post, "/building/changeManufactureSolution")
            .expect("changeManufactureSolution endpoint");
        assert!(endpoint.implemented);
        assert_eq!(endpoint.handler, Some(Handler::ChangeManufactureSolution));
        assert!(endpoint.auth);
        assert_eq!(endpoint.envelope, EnvelopeKind::Delta);
        assert_eq!(endpoint.request, Some("BuildingChangeManufactRequest"));
        assert_eq!(endpoint.response, "BuildingChangeManufactResponse");

        // strict-object + 三个必填字段：缺一个就 400（对齐客户端类字段）。
        let request = crate::request::BuildingChangeManufactRequest::parse(
            br#"{"roomSlotId":"slot_25","targetFormulaId":"1","solutionCount":40}"#,
        )
        .expect("valid body");
        assert_eq!(request.room_slot_id, "slot_25");
        assert_eq!(request.target_formula_id, "1");
        assert_eq!(request.solution_count, 40);
        assert!(crate::request::BuildingChangeManufactRequest::parse(
            br#"{"roomSlotId":"slot_25","targetFormulaId":"1"}"#
        )
        .is_err());
    }

    #[test]
    fn build_room_endpoint_is_wired() {
        let endpoint =
            find_endpoint(Method::Post, "/building/buildRoom").expect("buildRoom endpoint");
        assert!(endpoint.implemented);
        assert_eq!(endpoint.handler, Some(Handler::BuildRoom));
        assert!(endpoint.auth);
        assert_eq!(endpoint.envelope, EnvelopeKind::Delta);
        assert_eq!(endpoint.request, Some("BuildingBuildRoomRequest"));
        assert_eq!(endpoint.response, "BuildingBuildRoomResponse");

        // strict-object + 两个必填字段：缺一个就 400（对齐客户端类字段）。
        let request = crate::request::BuildingBuildRoomRequest::parse(
            br#"{"roomSlotId":"slot_1","roomId":"MANUFACTURE"}"#,
        )
        .expect("valid body");
        assert_eq!(request.room_slot_id, "slot_1");
        assert_eq!(request.room_id, "MANUFACTURE");
        assert!(crate::request::BuildingBuildRoomRequest::parse(
            br#"{"roomSlotId":"slot_1"}"#
        )
        .is_err());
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
    #[test]
    fn complete_upgrade_room_manual_override_is_marked() {
        // 路径 completeUpgradeRoom 与类名 BuildingUpgradeCompleteRoom 词序倒置，启发式不命中。
        let mapping = types::find("/building/completeUpgradeRoom").expect("override mapping");
        assert_eq!(mapping.confidence, "manual-override");
        assert_eq!(mapping.request, Some("BuildingUpgradeCompleteRoomRequest"));
        assert_eq!(mapping.response, Some("BuildingUpgradeCompleteRoomResponse"));
        assert_eq!(mapping.envelope, EnvelopeKind::Delta);
        assert!(mapping.request_fields.iter().any(|field| field.name == "roomSlotId"));
        assert!(mapping.request_fields.iter().any(|field| field.name == "targetLevel"));
    }

    #[test]
    fn room_lifecycle_endpoints_are_wired() {
        let upgrade =
            find_endpoint(Method::Post, "/building/upgradeRoom").expect("upgradeRoom endpoint");
        assert!(upgrade.implemented);
        assert_eq!(upgrade.handler, Some(Handler::UpgradeRoom));
        assert!(upgrade.auth);
        assert_eq!(upgrade.envelope, EnvelopeKind::Delta);
        assert_eq!(upgrade.request, Some("BuildingUpgradeRoomRequest"));
        assert_eq!(upgrade.response, "BuildingUpgradeRoomResponse");
        let request = crate::request::BuildingUpgradeRoomRequest::parse(
            br#"{"roomSlotId":"slot_5","targetLevel":3}"#,
        )
        .expect("valid upgrade body");
        assert_eq!(request.room_slot_id, "slot_5");
        assert_eq!(request.target_level, 3);
        assert!(crate::request::BuildingUpgradeRoomRequest::parse(
            br#"{"roomSlotId":"slot_5"}"#
        )
        .is_err());

        let complete = find_endpoint(Method::Post, "/building/completeUpgradeRoom")
            .expect("completeUpgradeRoom endpoint");
        assert!(complete.implemented);
        assert_eq!(complete.handler, Some(Handler::CompleteUpgradeRoom));
        assert!(complete.auth);
        assert_eq!(complete.envelope, EnvelopeKind::Delta);
        assert_eq!(
            complete.request,
            Some("BuildingUpgradeCompleteRoomRequest"),
            "客户端类名词序倒置，由手工覆盖补上"
        );
        assert_eq!(complete.response, "BuildingUpgradeCompleteRoomResponse");
        // 服务端不读请求体：空体/{} 都可解析，非对象仍拒绝。
        assert!(crate::request::BuildingUpgradeCompleteRoomRequest::parse(b"").is_ok());
        assert!(crate::request::BuildingUpgradeCompleteRoomRequest::parse(b"{}").is_ok());
        assert!(crate::request::BuildingUpgradeCompleteRoomRequest::parse(b"[]").is_err());

        let degrade =
            find_endpoint(Method::Post, "/building/degradeRoom").expect("degradeRoom endpoint");
        assert!(degrade.implemented);
        assert_eq!(degrade.handler, Some(Handler::DegradeRoom));
        assert!(degrade.auth);
        assert_eq!(degrade.envelope, EnvelopeKind::Delta);
        assert_eq!(degrade.request, Some("BuildingDegradeRoomRequest"));
        let request = crate::request::BuildingDegradeRoomRequest::parse(
            br#"{"roomSlotId":"slot_5","targetLevel":1}"#,
        )
        .expect("valid degrade body");
        assert_eq!(request.room_slot_id, "slot_5");
        assert_eq!(request.target_level, Some(1));
        // targetLevel 可省略（服务端只读 roomSlotId）
        let request = crate::request::BuildingDegradeRoomRequest::parse(br#"{"roomSlotId":"slot_5"}"#)
            .expect("degrade body without targetLevel");
        assert_eq!(request.target_level, None);
    }
    #[test]
    fn batch_rest_char_manual_override_is_marked() {
        // 路径 batchRestChar 与类名 BuildingBatchChangeRestChar 中间多了一个 Change。
        let mapping = types::find("/building/batchRestChar").expect("override mapping");
        assert_eq!(mapping.confidence, "manual-override");
        assert_eq!(mapping.request, Some("BuildingBatchChangeRestCharRequest"));
        assert_eq!(mapping.response, Some("BuildingBatchChangeRestCharResponse"));
        assert_eq!(mapping.envelope, EnvelopeKind::Delta);
        assert!(
            mapping.request_fields.is_empty(),
            "官方请求类是空体（客户端把要休息的干员列表放在别处）"
        );
    }

    #[test]
    fn batch_rest_char_endpoint_is_wired() {
        let endpoint =
            find_endpoint(Method::Post, "/building/batchRestChar").expect("batchRestChar endpoint");
        assert!(endpoint.implemented);
        assert_eq!(endpoint.handler, Some(Handler::BatchRestChar));
        assert!(endpoint.auth);
        assert_eq!(endpoint.envelope, EnvelopeKind::Delta);
        assert_eq!(endpoint.request, Some("BuildingBatchChangeRestCharRequest"));
        assert_eq!(endpoint.response, "BuildingBatchChangeRestCharResponse");
        // optional-object：空体 / {} / 只给列表都可解析，非对象与元素类型错误仍拒绝。
        assert_eq!(
            crate::request::BuildingBatchChangeRestCharRequest::parse(b"").unwrap(),
            crate::request::BuildingBatchChangeRestCharRequest::default()
        );
        assert_eq!(
            crate::request::BuildingBatchChangeRestCharRequest::parse(b"{}").unwrap(),
            crate::request::BuildingBatchChangeRestCharRequest::default()
        );
        let request = crate::request::BuildingBatchChangeRestCharRequest::parse(
            br#"{"charInstIdList":[11,22]}"#,
        )
        .expect("valid rest body");
        assert_eq!(request.char_inst_ids, Some(vec![11, 22]));
        let request = crate::request::BuildingBatchChangeRestCharRequest::parse(
            br#"{"charInstIds":[7]}"#,
        )
        .expect("alias charInstIds");
        assert_eq!(request.char_inst_ids, Some(vec![7]));
        assert!(crate::request::BuildingBatchChangeRestCharRequest::parse(b"[]").is_err());
        assert!(
            crate::request::BuildingBatchChangeRestCharRequest::parse(br#"{"charInstIdList":"x"}"#)
                .is_err()
        );
    }

    #[test]
    fn use_one_preset_queue_manual_override_is_marked() {
        // 服务码路径多一个 One（/building/useOnePresetQueue），CS 类名没有（BuildingUsePresetQueue*）。
        let mapping = types::find("/building/useOnePresetQueue").expect("override mapping");
        assert_eq!(mapping.confidence, "manual-override");
        assert_eq!(mapping.request, Some("BuildingUsePresetQueueRequest"));
        assert_eq!(mapping.response, Some("BuildingUsePresetQueueResponse"));
        assert_eq!(mapping.envelope, EnvelopeKind::Delta);
        assert!(mapping.request_fields.iter().any(|field| field.name == "slotId"));
        assert!(mapping.request_fields.iter().any(|field| field.name == "index"));
    }

    #[test]
    fn use_one_preset_queue_endpoint_is_wired() {
        let endpoint = find_endpoint(Method::Post, "/building/useOnePresetQueue")
            .expect("useOnePresetQueue endpoint");
        assert!(endpoint.implemented);
        assert_eq!(endpoint.handler, Some(Handler::UseOnePresetQueue));
        assert!(endpoint.auth);
        assert_eq!(endpoint.envelope, EnvelopeKind::Delta);
        assert_eq!(endpoint.request, Some("BuildingUsePresetQueueRequest"));
        assert_eq!(endpoint.response, "BuildingUsePresetQueueResponse");
        // optional-object：空体（只靠 uid 也合法）/ slotId / roomSlotId 别名都可解析。
        assert_eq!(
            crate::request::BuildingUsePresetQueueRequest::parse(b"").unwrap(),
            crate::request::BuildingUsePresetQueueRequest::default()
        );
        let request = crate::request::BuildingUsePresetQueueRequest::parse(br#"{"slotId":"slot_15"}"#)
            .expect("slotId body");
        assert_eq!(request.slot_id.as_deref(), Some("slot_15"));
        let request =
            crate::request::BuildingUsePresetQueueRequest::parse(br#"{"roomSlotId":"slot_25"}"#)
                .expect("roomSlotId alias");
        assert_eq!(request.slot_id.as_deref(), Some("slot_25"));
        assert!(crate::request::BuildingUsePresetQueueRequest::parse(b"[]").is_err());
    }

    #[test]
    fn preset_queue_crud_endpoints_are_wired() {
        let add_ep = find_endpoint(Method::Post, "/building/addPresetQueue").expect("addPresetQueue");
        assert!(add_ep.implemented);
        assert_eq!(add_ep.handler, Some(Handler::AddPresetQueue));
        assert!(add_ep.auth);
        assert_eq!(add_ep.request, Some("BuildingAddPresetQueueRequest"));
        assert_eq!(add_ep.response, "BuildingAddPresetQueueResponse");

        let delete_ep =
            find_endpoint(Method::Post, "/building/deletePresetQueue").expect("deletePresetQueue");
        assert_eq!(delete_ep.handler, Some(Handler::DeletePresetQueue));
        assert_eq!(delete_ep.request, Some("BuildingDeletePresetQueueRequest"));

        let edit_ep =
            find_endpoint(Method::Post, "/building/editPresetQueue").expect("editPresetQueue");
        assert_eq!(edit_ep.handler, Some(Handler::EditPresetQueue));
        assert_eq!(edit_ep.request, Some("BuildingEditPresetQueueRequest"));

        // 三条都是 optional-object：空体/别名/可选字段都可解析，非对象体拒绝。
        assert_eq!(
            crate::request::BuildingAddPresetQueueRequest::parse(b"").unwrap(),
            crate::request::BuildingAddPresetQueueRequest::default()
        );
        let add_request = crate::request::BuildingAddPresetQueueRequest::parse(
            br#"{"roomSlotId":"slot_15","charInstIdList":[11,22,-1]}"#,
        )
        .expect("add body");
        assert_eq!(add_request.slot_id.as_deref(), Some("slot_15"));
        assert_eq!(add_request.char_inst_ids, Some(vec![11, 22, -1]));
        assert!(crate::request::BuildingAddPresetQueueRequest::parse(b"1").is_err());

        let delete_request = crate::request::BuildingDeletePresetQueueRequest::parse(
            br#"{"slotId":"slot_15","index":1}"#,
        )
        .expect("delete body");
        assert_eq!(delete_request.slot_id.as_deref(), Some("slot_15"));
        assert_eq!(delete_request.index, Some(1));
        assert!(crate::request::BuildingDeletePresetQueueRequest::parse(br#"{"index":"x"}"#).is_err());

        let edit_request = crate::request::BuildingEditPresetQueueRequest::parse(
            br#"{"slotId":"slot_15","index":0,"queue":[7,8,-1]}"#,
        )
        .expect("edit body");
        assert_eq!(edit_request.index, Some(0));
        assert_eq!(edit_request.queue, Some(vec![7, 8, -1]));
        assert!(crate::request::BuildingEditPresetQueueRequest::parse(br#"{"queue":"x"}"#).is_err());
        assert_eq!(
            types::find("/building/addPresetQueue").map(|mapping| mapping.confidence),
            Some("exact")
        );
    }

    #[test]
    fn change_bgm_endpoint_is_wired() {
        let endpoint = find_endpoint(Method::Post, "/building/changeBGM").expect("changeBGM");
        assert!(endpoint.implemented);
        assert_eq!(endpoint.handler, Some(Handler::ChangeBgm));
        assert!(endpoint.auth);
        assert_eq!(endpoint.status, 200);
        assert_eq!(endpoint.envelope, EnvelopeKind::Delta);
        assert_eq!(endpoint.request, Some("BuildingChangeBGMRequest"));
        assert_eq!(endpoint.response, "BuildingChangeBGMResponse");

        let request = crate::request::BuildingChangeBGMRequest::parse(br#"{"musicId":"bgm_bg_default"}"#)
            .expect("musicId body");
        assert_eq!(request.music_id, "bgm_bg_default");
        assert!(crate::request::BuildingChangeBGMRequest::parse(br#"{}"#).is_err());
        assert!(crate::request::BuildingChangeBGMRequest::parse(br#"{"musicId":5}"#).is_err());
        assert!(crate::request::BuildingChangeBGMRequest::parse(b"not json").is_err());
        assert_eq!(
            types::find("/building/changeBGM").map(|mapping| mapping.confidence),
            Some("exact"),
            "类名字母大小写不敏感匹配，不需要手工覆盖"
        );
    }

    #[test]
    fn set_building_assist_manual_override_is_marked() {
        let mapping = types::find("/building/setBuildingAssist").expect("assist mapping");
        assert_eq!(mapping.confidence, "manual-override");
        assert_eq!(mapping.request, Some("BuildingSetAssistRequest"));
        assert_eq!(mapping.response, Some("BuildingSetAssistResponse"));
        assert_eq!(mapping.response_base, Some("PlayerDeltaResponse"));
        assert_eq!(mapping.envelope, EnvelopeKind::Delta);
        let fields: Vec<(&str, &str)> = mapping
            .request_fields
            .iter()
            .map(|field| (field.name, field.ty))
            .collect();
        assert_eq!(fields, vec![("type", "int"), ("charInstId", "int")]);
        // 证据（类名省略 Building 前置词、启发式不命中）记录在 contracts/type-overrides.json 的 evidence 字段：
        // 生成物只保留结论，避免把中文证据打进二进制。
        assert_eq!(
            types::find("/building/setBuildingAssist").map(|mapping| mapping.request),
            Some(Some("BuildingSetAssistRequest"))
        );
    }

    #[test]
    fn set_building_assist_endpoint_is_wired() {
        let endpoint =
            find_endpoint(Method::Post, "/building/setBuildingAssist").expect("setBuildingAssist");
        assert!(endpoint.implemented);
        assert_eq!(endpoint.handler, Some(Handler::SetBuildingAssist));
        assert!(endpoint.auth);
        assert_eq!(endpoint.status, 200);
        assert_eq!(endpoint.envelope, EnvelopeKind::Delta);

        let request = crate::request::BuildingSetAssistRequest::parse(br#"{"type":0,"charInstId":47}"#)
            .expect("assist body");
        assert_eq!(request.slot_type, 0);
        assert_eq!(request.char_inst_id, 47);
        // -1 是"清空该位"的合法标记，必须在类型层放行。
        let clear = crate::request::BuildingSetAssistRequest::parse(br#"{"type":1,"charInstId":-1}"#)
            .expect("clear body");
        assert_eq!(clear.char_inst_id, -1);
        assert!(crate::request::BuildingSetAssistRequest::parse(br#"{"type":0}"#).is_err());
        assert!(crate::request::BuildingSetAssistRequest::parse(br#"{"charInstId":47}"#).is_err());
        assert!(crate::request::BuildingSetAssistRequest::parse(br#"{"type":"x","charInstId":47}"#).is_err());
    }

    #[test]
    fn workshop_synthesis_endpoint_is_wired() {
        let endpoint = find_endpoint(Method::Post, "/building/workshopSynthesis")
            .expect("workshopSynthesis endpoint");
        assert!(endpoint.implemented);
        assert_eq!(endpoint.handler, Some(Handler::WorkshopSynthesis));
        assert!(endpoint.auth);
        assert_eq!(endpoint.envelope, EnvelopeKind::Delta);
        assert_eq!(endpoint.status, 200);
        assert_eq!(endpoint.request, Some("BuildingWorkshopSynthesisRequest"));
        assert_eq!(endpoint.response, "BuildingWorkshopSynthesisResponse");
        let mapping = types::find("/building/workshopSynthesis").expect("type mapping");
        assert_eq!(mapping.confidence, "exact");
        assert!(mapping
            .request_fields
            .iter()
            .any(|field| field.name == "formulaId"));
        assert!(mapping
            .request_fields
            .iter()
            .any(|field| field.name == "times"));
        let request = crate::request::BuildingWorkshopSynthesisRequest::parse(
            br#"{"formulaId":"1","times":3}"#,
        )
        .expect("valid synthesis body");
        assert_eq!(request.formula_id, "1");
        assert_eq!(request.times, 3);
        // 两个字段都必填：空体/缺字段/类型错误一律 400。
        assert!(
            crate::request::BuildingWorkshopSynthesisRequest::parse(br#"{"formulaId":"1"}"#)
                .is_err()
        );
        assert!(
            crate::request::BuildingWorkshopSynthesisRequest::parse(br#"{"times":3}"#).is_err()
        );
        assert!(crate::request::BuildingWorkshopSynthesisRequest::parse(
            br#"{"formulaId":"1","times":"x"}"#
        )
        .is_err());
        // 响应：results 是调用方给的 JSON 片段（no-op 时 null），delta 是 playerDataDelta。
        let body = crate::response::workshop_synthesis_body(b"null", crate::encode::EMPTY_DELTA);
        assert_eq!(
            body,
            br#"{"results":null,"playerDataDelta":{"modified":{},"deleted":{}}}"#.to_vec()
        );
    }

    #[test]
    fn success_status_comes_from_the_manifest() {
        let accepted: Vec<&str> = implemented()
            .filter(|endpoint| endpoint.status == 202)
            .map(|endpoint| endpoint.path)
            .collect();
        assert_eq!(
            accepted,
            vec![
                "/building/batchChangeWorkChar",
                "/building/completeUpgradeRoom",
                "/building/useOnePresetQueue",
            ]
        );
        for endpoint in implemented() {
            assert!(
                matches!(endpoint.status, 200 | 202),
                "{} declares unsupported status {}",
                endpoint.path,
                endpoint.status
            );
        }
        // planned 端点保留默认 200（还没有实现，状态码没意义）。
        assert!(all()
            .iter()
            .filter(|endpoint| !endpoint.implemented)
            .all(|endpoint| endpoint.status == 200));
    }

    #[test]
    fn error_definitions_match_the_legacy_bodies() {
        assert_eq!(errors::ALL.len(), 9);
        let bad = errors::find("BAD_REQUEST").expect("bad request");
        assert_eq!(bad.status, 400);
        assert_eq!(
            errors::body_bytes(*bad),
            "{\"status\":1,\"msg\":\"请求体格式错误\",\"code\":\"BAD_REQUEST\"}".as_bytes()
        );
        let missing = errors::find("MISSING_SECRET").expect("missing secret");
        assert_eq!(missing.status, 401);
        assert_eq!(
            errors::body_bytes(*missing),
            "{\"status\":401,\"msg\":\"未登录（缺少 secret）\"}".as_bytes()
        );
        let unavailable = errors::find("SHARD_UNAVAILABLE").expect("shard unavailable");
        assert_eq!(unavailable.status, 503);
        assert_eq!(
            errors::body_bytes(*unavailable),
            "{\"status\":503,\"msg\":\"shard unavailable\"}".as_bytes()
        );
        // 错误码唯一、状态码都是 4xx/5xx、body（模板填一个样例后）是 JSON 对象。
        let mut codes: Vec<&str> = errors::ALL.iter().map(|def| def.code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), errors::ALL.len());
        for def in errors::ALL {
            assert!((400..=599).contains(&def.status));
            let sample = def.body.replace("{msg}", "x");
            let parsed: serde_json::Value = serde_json::from_str(&sample).expect("json body");
            assert!(parsed.is_object());
        }
        // 业务错误：状态码 400、body 带稳定 code（不带具体的音乐 id / 干员实例 id）。
        let bgm = errors::find("BGM_UNKNOWN").expect("bgm unknown");
        assert_eq!(bgm.status, 400);
        assert_eq!(
            errors::body_bytes(*bgm),
            "{\"status\":1,\"msg\":\"未知背景音乐\",\"code\":\"BGM_UNKNOWN\"}".as_bytes()
        );
        let inst = errors::find("CHAR_INST_NOT_FOUND").expect("char inst not found");
        assert_eq!(inst.status, 400);
        assert_eq!(
            errors::body_bytes(*inst),
            "{\"status\":1,\"msg\":\"未知干员实例\",\"code\":\"CHAR_INST_NOT_FOUND\"}".as_bytes()
        );
        assert!(errors::find("NOPE").is_none());
    }

    /// 动态错误模板：填文案后的字节必须与旧实现（serde_json 输出）逐字节一致。
    #[test]
    fn dynamic_error_templates_match_the_legacy_bodies() {
        assert_eq!(errors::RULE_BAD_REQUEST.wire_code, "BAD_REQUEST");
        assert_eq!(
            errors::body_with_msg(errors::RULE_BAD_REQUEST, "物品不足"),
            "{\"status\":1,\"msg\":\"物品不足\",\"code\":\"BAD_REQUEST\"}".as_bytes()
        );
        assert_eq!(
            errors::body_with_msg(errors::RULE_INTERNAL_ERROR, "boom"),
            "{\"status\":1,\"msg\":\"boom\",\"code\":\"INTERNAL_ERROR\"}".as_bytes()
        );
        assert_eq!(
            errors::body_with_msg(errors::INTERNAL_SERVER_ERROR, "状态损坏"),
            "{\"status\":500,\"msg\":\"状态损坏\"}".as_bytes()
        );
        assert_eq!(
            errors::body_with_msg(errors::SHARD_ERROR, "内容包未加载"),
            "{\"status\":503,\"msg\":\"内容包未加载\"}".as_bytes()
        );
        // 静态定义忽略 msg，仍是逐字节稳定的 body。
        assert_eq!(
            errors::body_with_msg(errors::BAD_REQUEST, "ignored"),
            errors::body_bytes(errors::BAD_REQUEST)
        );
        // 引号/反斜杠按 JSON 规则转义，不破坏响应体。
        let escaped = errors::body_with_msg(errors::RULE_BAD_REQUEST, "say \"hi\" \\ ok");
        let parsed: serde_json::Value = serde_json::from_slice(&escaped).expect("json body");
        assert_eq!(parsed["msg"], "say \"hi\" \\ ok");
    }

    /// 业务 result 码：HTTP 200 + `{"result":N}`，body 必须与旧实现逐字节一致。
    #[test]
    fn business_results_match_the_legacy_bodies() {
        assert_eq!(results::ALL.len(), 1);
        let invalid = results::LOGIN_INVALID_TOKEN;
        assert_eq!(invalid.result, 3);
        assert_eq!(results::body_bytes(invalid), "{\"result\":3}".as_bytes());
        assert!(results::find("LOGIN_INVALID_TOKEN").is_some());
        assert!(results::find("NOPE").is_none());
        for def in results::ALL {
            let parsed: serde_json::Value = serde_json::from_slice(results::body_bytes(*def))
                .expect("result body is json");
            assert_eq!(parsed["result"].as_i64(), Some(def.result));
        }
    }

    /// 响应字段抽取必须覆盖带初始化器的字段（Cpp2Il 反编译形如 `public long ts = -1L;`）。
    #[test]
    fn response_field_extraction_includes_initializers() {
        let sync = types::find("/building/sync").expect("building/sync mapping");
        let sync_fields: Vec<&str> = sync.response_fields.iter().map(|field| field.name).collect();
        assert!(
            sync_fields.contains(&"ts"),
            "BuildingSyncResponse.ts has an initializer and must be extracted: {sync_fields:?}"
        );
        assert!(sync_fields.contains(&"playerDataDelta"));

        let change =
            types::find("/building/changeManufactureSolution").expect("changeManufacture mapping");
        let change_fields: Vec<&str> =
            change.response_fields.iter().map(|field| field.name).collect();
        assert!(
            change_fields.contains(&"change"),
            "BuildingChangeManufactResponse.change must be extracted: {change_fields:?}"
        );
    }

    /// 每个已实现的 delta 端点，客户端响应类都必须声明 playerDataDelta（手工覆盖也算）。
    #[test]
    fn implemented_delta_endpoints_declare_player_data_delta() {
        let mut checked = 0usize;
        for endpoint in implemented() {
            if endpoint.envelope != EnvelopeKind::Delta {
                continue;
            }
            let Some(mapping) = types::find(endpoint.path) else {
                continue;
            };
            if mapping.response_fields.is_empty() {
                continue;
            }
            checked += 1;
            assert!(
                mapping
                    .response_fields
                    .iter()
                    .any(|field| field.name == "playerDataDelta"),
                "{}: client response class does not declare playerDataDelta",
                endpoint.path
            );
        }
        assert!(checked >= 15, "expected most delta endpoints to be checked, got {checked}");
    }

    /// 值域约束由 manifest 生成到 parse 里：违反 → 与类型错误同层的 400。
    #[test]
    fn value_checks_run_inside_generated_parsers() {
        use crate::request::{
            BuildingChangeBGMRequest, BuildingChangeManufactRequest, BuildingSettleManufactRequest,
            BuildingUpgradeRoomRequest, UseItemRequest,
        };

        // useItem：cnt 必须 >= 1（参考实现对 0/负数是非法输入）。
        let zero = UseItemRequest::parse(br#"{"itemId":"30011","instId":1,"cnt":0}"#);
        assert!(
            matches!(zero, Err(crate::body::BodyError::OutOfRange("cnt"))),
            "cnt=0 must fail the range check, got {zero:?}"
        );
        let one = UseItemRequest::parse(br#"{"itemId":"30011","instId":1,"cnt":1}"#).unwrap();
        assert_eq!(one.count, Some(1));
        // 缺省仍然合法（由规则层给默认值）。
        let missing = UseItemRequest::parse(br#"{"itemId":"30011","instId":1}"#).unwrap();
        assert_eq!(missing.count, None);

        // changeBGM：musicId 非空且不超过 128 字符。
        for body in [
            &br#"{"musicId":""}"#[..],
            br#"{"musicId":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
        ] {
            let parsed = BuildingChangeBGMRequest::parse(body);
            assert!(
                matches!(parsed, Err(crate::body::BodyError::BadLength("musicId"))),
                "{} must fail the length check, got {parsed:?}",
                String::from_utf8_lossy(body)
            );
        }
        let music = "bgm_".to_string() + &"x".repeat(124);
        let ok = format!(r#"{{"musicId":"{music}"}}"#);
        assert_eq!(
            BuildingChangeBGMRequest::parse(ok.as_bytes())
                .expect("128 chars is allowed")
                .music_id
                .chars()
                .count(),
            128
        );

        // 参考实现会 clamp 而不是报错的字段：负数必须照旧放行（不在传输入口拦截）。
        assert_eq!(
            BuildingChangeManufactRequest::parse(
                br#"{"roomSlotId":"slot_25","targetFormulaId":"1","solutionCount":-1}"#
            )
            .expect("negative solutionCount is clamped downstream")
            .solution_count,
            -1
        );
        assert_eq!(
            BuildingUpgradeRoomRequest::parse(br#"{"roomSlotId":"slot_25","targetLevel":-3}"#)
                .expect("negative targetLevel is clamped downstream")
                .target_level,
            -3
        );
        assert_eq!(
            BuildingSettleManufactRequest::parse(br#"{"roomSlotIdList":[],"supplement":-1}"#)
                .expect("negative supplement is ignored downstream")
                .supplement,
            Some(-1)
        );
    }
    /// 生成的响应体编码器必须逐字节复刻旧实现的信封（字段顺序来自契约 manifest）。
    #[test]
    fn generated_response_bodies_match_the_legacy_wire_bytes() {
        use crate::encode::EMPTY_DELTA;
        assert_eq!(response::RESPONSE_COUNT, 23);

        let empty_delta = r#"{"playerDataDelta":{"modified":{},"deleted":{}}}"#;
        assert_eq!(response::assign_char_body(EMPTY_DELTA), empty_delta.as_bytes());
        assert_eq!(
            response::batch_change_work_char_body(EMPTY_DELTA),
            empty_delta.as_bytes()
        );
        assert_eq!(
            response::build_room_body(EMPTY_DELTA),
            empty_delta.as_bytes()
        );
        assert_eq!(
            response::buy_labor_body(EMPTY_DELTA),
            empty_delta.as_bytes()
        );
        assert_eq!(
            response::set_private_dorm_owner_body(EMPTY_DELTA),
            empty_delta.as_bytes()
        );
        assert_eq!(
            response::clean_room_slot_body(EMPTY_DELTA),
            empty_delta.as_bytes()
        );
        assert_eq!(
            response::building_sync_body(1_760_000_000, EMPTY_DELTA),
            br#"{"ts":1760000000,"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
        assert_eq!(
            response::sync_status_body(1_760_000_000, b"{}", EMPTY_DELTA),
            br#"{"ts":1760000000,"result":{},"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
        assert_eq!(
            response::sync_push_message_body(1_760_000_000, 1_760_000_060, EMPTY_DELTA),
            br#"{"now":1760000000,"next":1760000060,"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
        assert_eq!(
            response::settle_manufacture_body(2, EMPTY_DELTA),
            br#"{"supplement":2,"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
        assert_eq!(
            response::use_item_body(b"[]", EMPTY_DELTA),
            br#"{"items":[],"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
        assert_eq!(
            response::change_manufacture_solution_body(false, EMPTY_DELTA),
            br#"{"change":false,"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
        assert_eq!(
            response::workshop_synthesis_body(b"null", EMPTY_DELTA),
            br#"{"results":null,"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
        assert_eq!(
            response::workshop_synthesis_body(b"{\"id\":\"3131\",\"count\":3}", EMPTY_DELTA),
            br#"{"results":{"id":"3131","count":3},"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );

        // 非空 delta 必须原样嵌入（不重复包裹/不加引号）。
        let delta = br#""modified":{"building":{"roomSlots":{}}},"deleted":{}"#;
        let body = response::assign_char_body(delta);
        let parsed: serde_json::Value = serde_json::from_slice(&body).expect("valid json");
        assert!(parsed["playerDataDelta"]["modified"]["building"]["roomSlots"].is_object());
    }
}
