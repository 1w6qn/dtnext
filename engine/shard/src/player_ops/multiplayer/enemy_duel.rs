player_operation! { |uid, now|
    EnemyDuelCommand { action: String, args: serde_json::Value } [Skip] => enemy_duel_command(&action, &args);
}
