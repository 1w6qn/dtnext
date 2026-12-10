player_operation! {
    SandboxV2 { action: dtnext_rules::sandbox_v2::Action, args: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.sandbox_v2_command(uid, now, action, &args)
}

player_operation! {
    SandboxV3 { action: dtnext_rules::sandbox_v3::Action, args: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.sandbox_v3_command(uid, now, action, &args)
}
