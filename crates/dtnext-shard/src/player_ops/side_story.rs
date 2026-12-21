mod commands;
pub use commands::*;

player_operation! {
    impl Act12SideCommand [Ordinary]
    |worker, uid, now, command| worker.act12side_command(uid, now, command)
}

player_operation! { |uid, now|
    Act24Side { activity_id: String, command: Act24SideCommand } [Ordinary] =>
        act24side_command(&activity_id, command);
    Act13Side { activity_id: String, action: Act13SideAction } [Ordinary] =>
        act13side_command(&activity_id, action);
    Act17Side { group_id: String, command: Act17SideCommand } [Ordinary] => act17side_command(&group_id, command);
    Act21Side { group_id: String, command: Act21SideCommand } [Ordinary] => act21side_command(&group_id, command);
    Act25Side { edition: String, command: Act25SideCommand } [Ordinary] => act25side_command(&edition, command);
    Act45Side { activity_id: String, action: Act45SideAction } [Ordinary] =>
        act45side_command(&activity_id, action);
    Act29Side { act_id: String, command: Act29SideCommand } [Ordinary] => act29side_command(&act_id, command);
}

player_operation! {
    Act20SideExhibitionProfile { activity_id: String }
    [Skip] |worker, uid, now| worker.act20side_exhibition_profile(uid, &activity_id, now)
}

player_operation! {
    impl Act20SideCommand [Ordinary]
    |worker, uid, now, command| worker.act20side_command(uid, now, command)
}

player_operation! { |uid, now|
    Act35Side { activity_id: String, command: Act35SideCommand } [Ordinary] =>
        act35side_command(&activity_id, command);
    Act36SideClaim { activity_id: String } [Ordinary] => act36side_claim(&activity_id);
}

player_operation! {
    impl FireworkWorkshopCommand [Ordinary]
    |worker, uid, now, command| worker.firework_workshop_command(uid, now, command)
}

player_operation! { |uid, now|
    Act42Side { activity_id: String, command: Act42SideCommand } [Ordinary] =>
        act42side_command(&activity_id, command);
    Act44Side { activity_id: String, command: Act44SideCommand } [Ordinary] =>
        act44side_command(&activity_id, command);
    Act27Side { activity_id: String, command: Act27SideCommand } [Ordinary] =>
        act27side_command(&activity_id, command);
    Act54Side { activity_id: String, command: Act54SideCommand } [Ordinary] =>
        act54side_command(&activity_id, command);
}

player_operation! {
    impl Act46SideCommand [Ordinary]
    |worker, uid, now, command| worker.act46side_command(uid, now, command)
}

player_operation! { |uid, now|
    Act55SideSettleGame { activity_id: String, newspaper_id: String, cards: Vec<String> } [Ordinary] =>
        settle_newspaper(&activity_id, &newspaper_id, &cards);
}
