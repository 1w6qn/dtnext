player_operation! {
    Halfidle { activity_id: String, command: dtnext_rules::halfidle::Action }
    [Ordinary] |worker, uid, now| worker.halfidle_command(uid, now, &activity_id, command)
}
