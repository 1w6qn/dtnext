use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_shard::{PlayerUpdate, ShardHandle};

use crate::server::shard_reply;

pub(crate) mod act38side;
pub(crate) mod shop;
pub(crate) mod template_shop;

pub(crate) type PlayerResponse = Response<Full<Bytes>>;

pub(crate) struct PlayerContext<'a> {
    pub shard: &'a ShardHandle,
    pub uid: &'a str,
    pub now: i64,
    pub status: u16,
}

impl PlayerContext<'_> {
    async fn update<C: Send + 'static, O: 'static>(
        self,
        update: PlayerUpdate<C, O>,
        command: C,
    ) -> PlayerResponse {
        let result = self.shard.update(self.uid, self.now, update, command).await;
        shard_reply(result.ok(), self.status)
    }
}
