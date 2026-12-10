player_operation! {
    AutoChess { action: &'static str, args: serde_json::Value }
    [Skip] |worker, uid, now| worker.autochess_command(uid, now, action, &args)
}

player_operation! {
    AutoChessVerify1 { action: &'static str, args: serde_json::Value }
    [Skip] |worker, uid, now| worker.autochess_verify1_command(uid, now, action, &args)
}
