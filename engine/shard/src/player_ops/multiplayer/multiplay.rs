player_operation! { |uid, now|
    MultiplayVerify2 { action: dtnext_rules::multiplay_verify2::Action, args: serde_json::Value } [Skip] =>
        multiplay_verify2_command(action, &args);
    MultiplayV3 { action: dtnext_rules::multiplay_v3::Action, args: serde_json::Value } [Skip] =>
        multiplay_v3_command(action, &args);
    Multiplay { action: dtnext_rules::multiplay::Action, args: serde_json::Value } [Skip] =>
        multiplay_command(action, &args);
}
