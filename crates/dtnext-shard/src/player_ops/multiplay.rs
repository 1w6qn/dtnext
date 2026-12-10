player_operation! {
    MultiplayVerify2 {
        action: dtnext_rules::multiplay_verify2::Action,
        args: serde_json::Value,
    }
    [Skip] |worker, uid, now| worker.multiplay_verify2_command(uid, now, action, &args)
}

player_operation! {
    MultiplayV3 { action: dtnext_rules::multiplay_v3::Action, args: serde_json::Value }
    [Skip] |worker, uid, now| worker.multiplay_v3_command(uid, now, action, &args)
}

player_operation! {
    Multiplay { action: dtnext_rules::multiplay::Action, args: serde_json::Value }
    [Skip] |worker, uid, now| worker.multiplay_command(uid, now, action, &args)
}
