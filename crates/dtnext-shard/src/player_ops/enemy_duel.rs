player_operation! {
    EnemyDuelCommand { action: String, args: serde_json::Value }
    [Skip] |worker, uid, now| worker.enemy_duel_command(uid, now, &action, &args)
}
