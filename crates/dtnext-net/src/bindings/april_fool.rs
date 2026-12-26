use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops::activity::AprilFoolCommand;

crate::bindings::json_commands! {
    april_fool => call execute(path);
}

async fn execute(ctx: &PostContext<'_>, _: i64, action: &str, args: serde_json::Value) -> PlayerResponse {
    let family = ctx.endpoint.path.rsplit('/').nth(1).expect("April Fool contract path");
    ctx.player()
        .execute(AprilFoolCommand {
            family: family.to_owned(),
            action: action.to_owned(),
            args,
        })
        .await
}
