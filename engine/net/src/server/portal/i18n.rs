pub(super) fn english(source: &str) -> Option<&'static str> {
    Some(match source {
        "语言" => "Language",
        "刷新" => "Refresh",
        "重试" => "Retry",
        "DTNext 本地网页业务" => "DTNext Local Portal",
        "正在连接 DTNext 本地 SDK…" => "Connecting to the local DTNext SDK…",
        "本地活动公告" => "Local Event Notices",
        "本地寻访记录" => "Local Headhunting History",
        "根据本地选定内容包及服务时钟整理，非官方公告。" => {
            "These unofficial notices use the selected local content pack and server time."
        }
        "只包含本地存档真实记录的寻访，非官服记录。" => {
            "This history only includes pulls recorded in your local save. It excludes official server records."
        }
        "请求失败" => "Request failed",
        "未知" => "Unknown",
        "开放：" => "Event dates:",
        "领奖截止：" => "Claim rewards by:",
        "标记已读" => "Mark as read",
        "目前 %d 条活动资讯。" => "Current events: %d",
        "当前暂无活动资讯。" => "No current events.",
        "指定卡池：" => "Banner: ",
        "%d 条寻访记录。" => "Headhunting records: %d",
        "请从 DTNext 本地网页业务入口打开。" => "Open this page from the DTNext local portal.",
        "罗德岛动态频道 · DTNext 本地" => "Rhodes Island Communication Channel · DTNext Local",
        "罗德岛动态频道" => "Rhodes Island Communication Channel",
        "DTNEXT · 本地" => "DTNEXT · LOCAL",
        "正在连接本机动态频道…" => "Connecting to the local channel…",
        "频道分类" => "Channel categories",
        "全部动态" => "All posts",
        "正在加载…" => "Loading…",
        "频道动态" => "Channel posts",
        "加载更多" => "Load more",
        "已显示全部本地动态" => "All local posts loaded",
        "数据来自本机已导入的离线频道内容；与官方频道实时数据不互通。" => {
            "Posts come from your offline import. Changes do not sync with the official channel."
        }
        "仅显示实际可用的本地图片，缺失内容会明确标注；音乐仅展示文字与封面。本地收藏与阅读状态仅属于当前 DTNext 账号。" => {
            "Missing local images are marked. Music posts show only text and cover art. Likes and read status are saved to your current DTNext account."
        }
        "动态详情" => "Post details",
        "返回动态" => "Back to posts",
        "图片预览" => "Image preview",
        "关闭" => "Close",
        "动态原图" => "Original image",
        "本地登录已失效，请从 DTNext 重新打开频道。" => {
            "Your local session expired. Reopen the channel from DTNext."
        }
        "本地服务返回无效数据（HTTP %d）。" => "The local server returned invalid data (HTTP %d).",
        "操作失败（HTTP %d）。" => "Request failed (HTTP %d).",
        "图片不在本地" => "Image is not stored locally",
        "本地图片不可用" => "Local image unavailable",
        "不支持的图片格式" => "Unsupported image format",
        "我的赞" => "Liked posts",
        "动态" => "Post",
        "头像" => "Avatar",
        "未知发布者" => "Unknown author",
        "图集" => "Gallery",
        "文字" => "Text",
        "音乐" => "Music",
        "正在加载封面" => "Loading cover…",
        "查看动态封面" => "View post cover",
        "动态封面" => "Post cover",
        "本地封面未缓存" => "Cover not cached locally",
        "本地仅展示文字及可用封面，音频不可播放。" => {
            "Only text and available cover art are shown. Audio playback is unavailable."
        }
        "图片 %d 未缓存" => "Image %d is not cached",
        "正在加载图片" => "Loading image…",
        "查看图片 %d" => "View image %d",
        "图片 %d" => "Image %d",
        "共 %d 张图片，打开详情查看全部。" => "Open post details to see all %d images.",
        "查看详情" => "View details",
        "收藏浏览 · 不标记已读" => "Viewing liked posts does not mark them as read",
        "阅读详情后更新本地已读状态" => "Reading the post marks it as read locally",
        "已赞 · 取消赞" => "Liked · Unlike",
        "♡ 赞" => "♡ Like",
        "暂无收藏动态。" => "No liked posts yet.",
        "操作失败：" => "Action failed: ",
        "本地频道已连接 · 已更新阅读状态" => "Connected · Read status updated",
        "阅读状态未更新：" => "Could not update read status: ",
        "已载入 %d 条" => "Posts loaded: %d",
        "本地未读 %d" => "Unread locally: %d",
        "正在加载动态…" => "Loading posts…",
        "动态列表格式错误。" => "Invalid post list format.",
        "当前分类尚无可用的本地动态。" => "No local posts in this category.",
        "本地频道已连接 · 离线内容" => "Connected to local channel · Offline content",
        "本地服务未提供有效会话。" => "The local server did not return a valid session.",
        "请从 DTNext 本地动态频道入口打开。" => "Open the local channel from DTNext.",
        "本地频道已连接 · 部分分类或表情数据未能加载" => {
            "Connected to local channel · Some categories or emoji could not be loaded"
        }
        "本地会话不可用" => "Local session unavailable",
        _ => return None,
    })
}
