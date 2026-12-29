player_operation! { |uid, now|
    SandboxV2 { action: dtnext_rules::sandbox_v2::Action, args: serde_json::Value } [Ordinary] =>
        sandbox_v2_command(action, &args);
    SandboxV3 { action: dtnext_rules::sandbox_v3::Action, args: serde_json::Value } [Ordinary] =>
        sandbox_v3_command(action, &args);
}
