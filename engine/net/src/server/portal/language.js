const language = document.getElementById("language");
const locale = document.documentElement.lang;
language.value = locale;
language.disabled = false;
language.addEventListener("change", () => {
    document.cookie = "dtnext-lang=" + language.value + "; Path=/; Max-Age=31536000; SameSite=Lax";
    location.reload();
});

let pendingWrites = 0, canReload = true;
function rememberSession(key, token) {
    try {
        sessionStorage.setItem(key, token);
    } catch {
        // 票据只能兑换一次。浏览器未能保存会话时，刷新会丢失当前会话。
        canReload = false;
        language.disabled = true;
    }
}
async function writing(request) {
    pendingWrites++;
    language.disabled = true;
    try {
        return await request;
    } finally {
        language.disabled = --pendingWrites > 0 || !canReload;
    }
}

function serverMessage(message) {
    if (locale !== "en-US") return message;
    switch (message) {
        case "当前资源未启用动态频道": return "The channel is disabled in this content pack.";
        case "需要 JSON": return "Expected a JSON request.";
        case "请求超时": return "Request timed out.";
        case "正文过大或无效": return "Request body is too large or invalid.";
        case "JSON 格式错误": return "Invalid JSON.";
        case "本地存档尚未同步": return "The local save has not synced yet.";
        case "本地存档暂不可读写": return "The local save is temporarily unavailable.";
        case "只能从本机频道入口访问": return "Open the channel on this device.";
        case "没有此频道操作": return "Unknown channel action.";
        case "此资源版本未开放频道，或尚未导入频道内容": return "This content version does not support the channel or no posts have been imported.";
        case "本地频道资源不可用，请重新导入": return "Local channel content is unavailable. Please import it again.";
        case "频道会话已失效": return "Your channel session expired.";
        case "本地没有此图片": return "Image not found locally.";
        case "需要当前 DTNext 存档会话": return "Sign in to the current DTNext save.";
        case "会话不可用": return "Session unavailable.";
        case "打开的窗口太多": return "Too many windows are open.";
        case "打开凭据已失效，请从启动器重新打开": return "Your ticket expired. Reopen the page from the launcher.";
        case "分类不存在": return "Category not found.";
        case "页大小无效": return "Invalid page size.";
        case "查询条件无效": return "Invalid search criteria.";
        case "翻页位置不存在": return "Page position not found.";
        case "动态不存在": return "Post not found.";
        case "此操作方法不适用": return "Method not allowed.";
        case "SDK 查询参数无效": return "Invalid SDK query parameters.";
        case "当前资源未启用寻访记录": return "Headhunting history is disabled in this content pack.";
        case "当前资源缺少活动公告": return "This content pack has no event notices.";
        case "没有此本地 SDK 接口": return "Unknown local SDK endpoint.";
        case "需要本地 SDK 登录会话": return "Sign in to the local SDK.";
        case "本地存档暂不可读": return "Cannot read the local save right now.";
        case "寻访记录参数无效": return "Invalid headhunting history parameters.";
        case "本地网页业务未启用": return "The local portal is disabled.";
        case "需要 SDK 页面会话": return "An SDK page session is required.";
        case "SDK 会话繁忙": return "The SDK session is busy.";
        case "SDK 页面会话已失效": return "Your SDK page session expired.";
        case "打开次数过多": return "Too many page requests. Try again later.";
        case "票据无效或不属于此页面": return "This ticket is invalid or belongs to a different page.";
        case "SDK 页面会话失效或业务不匹配": return "Your SDK session expired or belongs to a different page.";
        case "本地寻访记录暂不可读": return "Cannot read local headhunting history right now.";
        case "本地公告状态暂不可读": return "Cannot read the local notice status right now.";
        case "活动公告已变化，请刷新": return "Event notices have changed. Refresh this page.";
        default: return message;
    }
}
