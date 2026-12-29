//! 狂欢夜集市使用既有目录。首开返场商品与其他获取渠道共享持有状态。

use crate::act38side::{shop_currency, ORIGINAL, RERUN};
pub(in super::super) use crate::crisis::shop::{erato_order, ERATO_PROGRESS};

pub(in super::super) fn edition(shop_id: &str) -> Option<&'static str> {
    [ORIGINAL, RERUN]
        .into_iter()
        .find(|edition| shop_currency(edition).is_some_and(|(shop, _)| shop == shop_id))
}
