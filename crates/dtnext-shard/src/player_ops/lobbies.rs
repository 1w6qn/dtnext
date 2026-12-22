pub mod arkhub {
    pub use crate::arkhub::ArkhubCommand;

    player_operation! {
        impl ArkhubCommand [Skip]
        |worker, uid, now, command| worker.arkhub_command(uid, now, command)
    }
}

pub mod autochess {
    player_operation! { |uid, now|
        AutoChess { action: &'static str, args: serde_json::Value } [Skip] => autochess_command(action, &args);
        AutoChessVerify1 { action: &'static str, args: serde_json::Value } [Skip] =>
            autochess_verify1_command(action, &args);
    }
}

pub mod enemy_duel {
    player_operation! { |uid, now|
        EnemyDuelCommand { action: String, args: serde_json::Value } [Skip] => enemy_duel_command(&action, &args);
    }
}

pub mod multiplay {
    player_operation! { |uid, now|
        MultiplayVerify2 { action: dtnext_rules::multiplay_verify2::Action, args: serde_json::Value } [Skip] =>
            multiplay_verify2_command(action, &args);
        MultiplayV3 { action: dtnext_rules::multiplay_v3::Action, args: serde_json::Value } [Skip] =>
            multiplay_v3_command(action, &args);
        Multiplay { action: dtnext_rules::multiplay::Action, args: serde_json::Value } [Skip] =>
            multiplay_command(action, &args);
    }
}
