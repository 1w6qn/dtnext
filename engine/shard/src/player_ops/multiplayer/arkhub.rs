pub use crate::multiplayer::arkhub::ArkhubCommand;

player_operation! {
    impl ArkhubCommand [Skip]
    |worker, uid, now, command| worker.arkhub_command(uid, now, command)
}
