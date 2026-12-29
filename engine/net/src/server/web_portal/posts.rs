use super::{
    body, progress, success, Catalog, Change, ChannelProgress, Fault, PlayerResponse, ServerState,
};
use hyper::{body::Incoming, Method, Request};
use serde::Deserialize;
use serde_json::{json, Value};

fn id(post: &Value) -> Option<&str> {
    post.get("id").and_then(Value::as_str)
}

impl Catalog {
    pub(super) fn unread(&self, data: &ChannelProgress) -> usize {
        self.posts
            .iter()
            .filter_map(id)
            .filter(|key| !data.seen.contains(*key))
            .count()
    }
}

enum Category {
    All,
    Favorites,
    Number { key: String, id: i64 },
}

impl Category {
    fn read(catalog: &Catalog, category: Option<String>) -> Result<Self, Fault> {
        let Some(key) = category else {
            return Ok(Self::All);
        };
        match key.as_str() {
            "all" => Ok(Self::All),
            "favorites" => Ok(Self::Favorites),
            _ => {
                let id = key
                    .parse::<i64>()
                    .ok()
                    .filter(|n| {
                        *n > 0
                            && catalog
                                .categories
                                .iter()
                                .any(|c| c["id"].as_i64() == Some(*n))
                    })
                    .ok_or((400, "分类不存在"))?;
                Ok(Self::Number { key, id })
            }
        }
    }

    fn includes(&self, post: &Value, data: &ChannelProgress) -> bool {
        match self {
            Self::All => true,
            Self::Favorites => id(post).is_some_and(|key| data.favorites.contains(key)),
            Self::Number { key, id } => post["categories"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|n| n.as_i64() == Some(*id) || n.as_str() == Some(key.as_str()))
            }),
        }
    }
}

pub(super) struct Query {
    category: Category,
    cursor: Option<String>,
    limit: usize,
}

impl Query {
    pub(super) fn read(catalog: &Catalog, query: &str) -> Result<Self, Fault> {
        let mut category = None;
        let mut cursor = None;
        let mut limit = None;
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            match k.as_ref() {
                "category" if category.is_none() => category = Some(v.into_owned()),
                "cursor" if cursor.is_none() => cursor = Some(v.into_owned()),
                "limit" if limit.is_none() => {
                    limit = Some(
                        v.parse::<usize>()
                            .ok()
                            .filter(|n| (1..=100).contains(n))
                            .ok_or((400, "页大小无效"))?,
                    )
                }
                _ => return Err((400, "查询条件无效")),
            }
        }
        Ok(Self {
            category: Category::read(catalog, category)?,
            cursor,
            limit: limit.unwrap_or(20),
        })
    }

    pub(super) fn page(
        &self,
        catalog: &Catalog,
        data: &ChannelProgress,
    ) -> Result<PlayerResponse, Fault> {
        let posts = &catalog.posts;
        let unread = catalog.unread(data);
        let start = match self.cursor.as_deref().filter(|s| !s.is_empty()) {
            Some(key) => {
                posts
                    .iter()
                    .position(|p| id(p) == Some(key))
                    .ok_or((400, "翻页位置不存在"))?
                    + 1
            }
            None => 0,
        };
        let mut filtered = posts[start..]
            .iter()
            .filter(|post| self.category.includes(post, data));
        let mut page = Vec::new();
        for post in filtered.by_ref().take(self.limit) {
            let key = id(post).expect("validated post");
            let mut post = post.clone();
            post["isNew"] = json!(!data.seen.contains(key));
            post["isFavorited"] = json!(data.favorites.contains(key));
            post["likedBy"] = json!([]);
            page.push(post);
        }
        let more = filtered.next().is_some();
        let next = if more { page.last().and_then(id) } else { None };
        Ok(success(
            json!({"posts":page,"nextCursor":next,"hasMore":more,"unreadCount":unread}),
        ))
    }
}

pub(super) async fn mark_read(
    catalog: &Catalog,
    req: Request<Incoming>,
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<PlayerResponse, Fault> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Read {
        last_seen_id: String,
    }
    let read: Read = body(req).await?;
    let at = catalog
        .posts
        .iter()
        .position(|p| id(p) == Some(read.last_seen_id.as_str()))
        .ok_or((404, "动态不存在"))?;
    let published = catalog.posts[at..]
        .iter()
        .filter_map(id)
        .map(str::to_owned)
        .collect();
    let data = progress(state, uid, now, Some(Change::Read { published })).await?;
    Ok(success(json!({"unreadCount":catalog.unread(&data)})))
}

pub(super) async fn favorite(
    catalog: &Catalog,
    key: &str,
    method: Method,
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<PlayerResponse, Fault> {
    if method != Method::POST && method != Method::DELETE {
        return Err((405, "此操作方法不适用"));
    }
    if !catalog.posts.iter().any(|p| id(p) == Some(key)) {
        return Err((404, "动态不存在"));
    }
    let data = progress(
        state,
        uid,
        now,
        Some(Change::Favorite {
            id: key.to_owned(),
            enabled: method == Method::POST,
        }),
    )
    .await?;
    Ok(success(
        json!({"id":key,"favorited":data.favorites.contains(key)}),
    ))
}
