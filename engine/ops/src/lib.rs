pub mod backup;
pub mod save_edit;
pub mod save_overview;
pub mod building;
pub mod squad;
pub mod building_room;
pub mod stronghold;
pub mod capture;
pub mod read_timing;
pub mod control;
pub mod official_observation;
pub mod gold;
pub mod mail;
pub mod earned_progress;

// mod 指向分片 control 下的处理模块。借用参数标出入队时的拥有类型。
// 最后一项在入队前区分只读预览与实际提交，业务结果由所属分片决定。
#[macro_export]
macro_rules! player_edits {
    ($emit:ident $($extra:tt)*) => {
        $emit! {
            mod save_edit;
            fn edit_save(now: i64, key: &str => String, edit: Option<$crate::save_edit::Edit>, request_id: &str => String)
                -> $crate::save_edit::EditResult => EditSave, control_edit_save,
                edit.as_ref().is_some_and(|edit| edit.apply);
            mod gold;
            fn operator_gold(edit: $crate::gold::GoldEdit, request_id: &str => String)
                -> $crate::gold::GoldResult => OperatorGold, control_operator_gold, edit.expected.is_some();
            mod squad;
            fn edit_squad(now: i64, squad_id: i64, edit: $crate::squad::EditSquad)
                -> $crate::squad::EditResult => EditSquad, control_edit_squad, true;
            mod building_room;
            fn edit_building_room(now: i64, edit: $crate::building_room::EditRoom)
                -> $crate::building_room::EditResult => EditBuildingRoom, control_edit_building_room, true;
            mod building;
            fn building_fast_forward(now: i64, edit: $crate::building::FastForward)
                -> $crate::building::FastForwardResult => BuildingFastForward, control_building_fast_forward,
                edit.expected_serial.is_some();
            mod backup;
            fn operator_backup(now: i64, operation: $crate::backup::BackupOperation, request_id: &str => String)
                -> $crate::backup::BackupResult => OperatorBackup, control_operator_backup,
                !matches!(&operation, $crate::backup::BackupOperation::List
                    | $crate::backup::BackupOperation::Write($crate::backup::BackupAction::Preview { .. }));
            fn operator_mail(now: i64, operation: $crate::mail::MailOperation, request_id: &str => String)
                -> $crate::mail::MailResult => OperatorMail, control_operator_mail,
                !matches!(&operation, $crate::mail::MailOperation::List { .. }
                    | $crate::mail::MailOperation::Templates | $crate::mail::MailOperation::Preview(_));
            $($extra)*
        }
    };
}
