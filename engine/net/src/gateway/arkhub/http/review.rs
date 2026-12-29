use super::*;
use crate::gateway::arkhub::pixel::notify_review;
use dtnext_shard::arkhub_pixel_shard;

pub(crate) async fn review_pixel_art(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    if !ctx.state.arkhub_pixel_reviewer(ctx.headers) {
        return review_reply(StatusCode::FORBIDDEN, "没有画像审核权限");
    }
    review(ctx.state, ctx.now, &body).await
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewItem {
    uid: String,
    pixel_art_id: u64,
    status: u64,
}

impl ReviewItem {
    fn notify_change(&self, state: &ServerState, bytes: &[u8]) {
        let Ok(row) = dtnext_json::from_slice::<Value>(bytes) else {
            return;
        };
        if row["changed"] == true {
            notify_review(state, &self.uid, self.pixel_art_id, &row["image"]);
        }
    }
}

async fn review(state: &ServerState, now: i64, body: &[u8]) -> PlayerResponse {
    let items = contract::ActArkhubReviewPixelArtRequest::parse(body)
        .ok()
        .and_then(|args| serde_json::from_value::<Vec<ReviewItem>>(args.items).ok());
    let Some(items) = items.filter(|items| !items.is_empty() && items.len() <= PIXEL_LIMIT) else {
        return review_reply(StatusCode::BAD_REQUEST, "无效的画像审核批次");
    };
    let mut seen = std::collections::BTreeSet::new();
    for item in &items {
        if !matches!(item.status, 2 | 3)
            || item.pixel_art_id == 0
            || item.uid.is_empty()
            || item.uid.len() > 64
            || item.uid.chars().any(char::is_control)
            || state.router.handle_for(&item.uid).id != arkhub_pixel_shard(item.pixel_art_id)
            || !seen.insert(item.pixel_art_id)
        {
            return review_reply(StatusCode::BAD_REQUEST, "无效或重复的画像审核条目");
        }
    }
    // 先核对全批所有者和状态。独立分片提交若遇故障，重复整个批次不会反复派发。
    for check_only in [true, false] {
        for item in &items {
            let out = request(
                state,
                &item.uid,
                now,
                ArkhubCommand::ReviewPixel {
                    id: item.pixel_art_id,
                    status: item.status,
                    check_only,
                },
            )
            .await;
            match out {
                Some(Ok(reply)) if !check_only => item.notify_change(state, &reply.bytes),
                Some(Ok(_)) => {}
                Some(Err(e)) if e.status == 400 => {
                    return review_reply(StatusCode::BAD_REQUEST, "找不到对应作者已提交的画像");
                }
                _ => {
                    return review_reply(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "画像审核未全部提交，请重试",
                    )
                }
            }
        }
    }
    review_reply(StatusCode::OK, "")
}

fn review_reply(status: StatusCode, message: &str) -> PlayerResponse {
    let message = serde_json::to_vec(message).expect("review message");
    json_status(
        status,
        response::arkhub_review_pixel_art_body(
            if status == StatusCode::OK {
                0
            } else {
                i64::from(status.as_u16())
            },
            &message,
            EMPTY_DELTA,
        ),
    )
}
