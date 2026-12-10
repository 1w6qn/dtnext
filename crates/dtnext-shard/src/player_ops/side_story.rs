mod commands;
pub use commands::*;

player_operation! {
    impl Act12SideCommand [Ordinary]
    |worker, uid, now, command| worker.act12side_command(uid, now, command)
}

player_operation! {
    Act24Side { activity_id: String, command: Act24SideCommand }
    [Ordinary] |worker, uid, now| worker.act24side_command(uid, now, &activity_id, command)
}

player_operation! {
    Act13Side { activity_id: String, action: Act13SideAction }
    [Ordinary] |worker, uid, now| worker.act13side_command(uid, now, &activity_id, action)
}

player_operation! {
    Act17Side { group_id: String, command: Act17SideCommand }
    [Ordinary] |worker, uid, now| worker.act17side_command(uid, now, &group_id, command)
}

player_operation! {
    Act21Side { group_id: String, command: Act21SideCommand }
    [Ordinary] |worker, uid, now| worker.act21side_command(uid, now, &group_id, command)
}

player_operation! {
    Act25Side { edition: String, command: Act25SideCommand }
    [Ordinary] |worker, uid, now| worker.act25side_command(uid, now, &edition, command)
}

player_operation! {
    Act45Side { activity_id: String, action: Act45SideAction }
    [Ordinary] |worker, uid, now| worker.act45side_command(uid, now, &activity_id, action)
}

player_operation! {
    Act29Side { act_id: String, command: Act29SideCommand }
    [Ordinary] |worker, uid, now| worker.act29side_command(uid, now, &act_id, command)
}

player_operation! {
    Act20SideExhibitionProfile { activity_id: String }
    [Skip] |worker, uid, now| worker.act20side_exhibition_profile(uid, &activity_id, now)
}

player_operation! {
    impl Act20SideCommand [Ordinary]
    |worker, uid, now, command| worker.act20side_command(uid, now, command)
}

player_operation! {
    Act35Side { activity_id: String, command: Act35SideCommand }
    [Ordinary] |worker, uid, now| worker.act35side_command(uid, now, &activity_id, command)
}

player_operation! {
    Act36SideClaim { activity_id: String }
    [Ordinary] |worker, uid, now| worker.act36side_claim(uid, now, &activity_id)
}

player_operation! {
    impl FireworkWorkshopCommand [Ordinary]
    |worker, uid, now, command| worker.firework_workshop_command(uid, now, command)
}

player_operation! {
    Act42Side { activity_id: String, command: Act42SideCommand }
    [Ordinary] |worker, uid, now| worker.act42side_command(uid, now, &activity_id, command)
}

player_operation! {
    Act44Side { activity_id: String, command: Act44SideCommand }
    [Ordinary] |worker, uid, now| worker.act44side_command(uid, now, &activity_id, command)
}

player_operation! {
    Act27Side { activity_id: String, command: Act27SideCommand }
    [Ordinary] |worker, uid, now| worker.act27side_command(uid, now, &activity_id, command)
}

player_operation! {
    Act54Side { activity_id: String, command: Act54SideCommand }
    [Ordinary] |worker, uid, now| worker.act54side_command(uid, now, &activity_id, command)
}

player_operation! {
    impl Act46SideCommand [Ordinary]
    |worker, uid, now, command| worker.act46side_command(uid, now, command)
}

player_operation! {
    Act55SideSettleGame { activity_id: String, newspaper_id: String, cards: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.settle_newspaper(uid, now, &activity_id, &newspaper_id, &cards)
}
