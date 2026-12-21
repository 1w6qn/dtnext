player_operation! { |uid, now|
    AutoChess { action: &'static str, args: serde_json::Value } [Skip] => autochess_command(action, &args);
    AutoChessVerify1 { action: &'static str, args: serde_json::Value } [Skip] =>
        autochess_verify1_command(action, &args);
}
