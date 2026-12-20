//! Typed destinations only: searching or pinning never calls a gameplay command.
use std::path::Path;

use gpui::{
    App, Context, Div, Entity, FontWeight, InteractiveElement, KeyDownEvent, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, div, point, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement,
};

use crate::{
    Desktop, Page, appearance, game_ui::glyph, input,
    pages::{
        client_live::ClientPanel, connection::ServerTab,
        releases::ResourceTab, saves::Section,
    },
};

const PINS: &str = "run/native-gpui/shortcuts.json";
const PIN_LIMIT: usize = 4;

pub(crate) struct Finder {
    pub(crate) open: bool,
    query: Entity<InputState>,
    selected: usize,
    scroll: ScrollHandle,
    pins: Vec<String>,
    notice: Option<&'static str>,
}

#[derive(Clone, Copy)]
enum Target {
    Page(Page),
    Save(Section),
    Client(ClientPanel),
    Server(ServerTab),
    Resource(ResourceTab),
}

#[derive(Clone, Copy)]
struct Entry {
    id: &'static str,
    title: &'static str,
    hint: &'static str,
    aliases: &'static str,
    target: Target,
}

impl Entry {
    fn page(self) -> Page {
        match self.target {
            Target::Page(page) => page,
            Target::Save(_) => Page::SaveLibrary,
            Target::Server(_) => Page::Server,
            Target::Client(_) => Page::Client,
            Target::Resource(_) => Page::Releases,
        }
    }

    fn icon(self) -> &'static str {
        match self.target {
            Target::Save(Section::Items) => "game-ui/package.svg",
            Target::Save(Section::Operators) => "game-ui/operator.svg",
            Target::Save(Section::Squads) => "game-ui/friends.svg",
            Target::Save(Section::DrawHistory) => "game-ui/gift.svg",
            Target::Save(Section::Replays) => "game-ui/replay.svg",
            Target::Save(Section::Stronghold | Section::Rogue) => "game-ui/battle.svg",
            Target::Save(Section::Base) => "game-ui/base.svg",
            Target::Save(Section::Journey) => "game-ui/history.svg",
            _ => self.page().icon(),
        }
    }
}

fn entries() -> impl Iterator<Item = Entry> {
    use Target::{Client, Resource, Save, Server};
    [
        ("start", "启动游戏", "选择服务器和存档", "开始游戏 play launch 换服 切服 选服 登录游戏 刷关 领邮件 收邮件 邮箱", Target::Page(Page::Launch)),
        ("save", "存档概览", "状态与进度", "玩家 档位 新建 重命名 回收 status", Save(Section::Status)),
        ("operators", "干员", "职业、练度与技能", "角色 精英 模组 operator", Save(Section::Operators)),
        ("items", "仓库", "物品与数量", "材料 道具 inventory", Save(Section::Items)),
        ("squads", "编队", "查看与调整队伍", "阵容 队伍 小队 squad 改阵容 换队 换人 队伍调整", Save(Section::Squads)),
        ("draws", "寻访记录", "查询本机抽卡记录", "卡池 历史 抽卡 gacha", Save(Section::DrawHistory)),
        ("recordings", "保存的录像", "按关卡提取录像", "代理 回放 journal 找录像 上一局", Save(Section::Replays)),
        ("shop", "商店", "查看各类商店状态", "采购 shop", Save(Section::Shop)),
        ("journey", "出战与收支", "查看关卡进度与收支记录", "任务 作战 进度 资源 收入 支出", Save(Section::Journey)),
        ("base", "基建", "设施与进驻干员", "房间 制造 电力 building", Save(Section::Base)),
        ("rogue", "集成战略", "当前地图与节点", "肉鸽 rlv2 rogue", Save(Section::Rogue)),
        ("stronghold", "卫戍协议", "赛季与策略", "卫戌 自走棋 奖杯 autochess", Save(Section::Stronghold)),
        ("history", "历史活动", "漫游往期与复刻", "历史存档 sidestory", Target::Page(Page::History)),
        ("planner", "基建规划", "比较排班与收益", "换班 无人机 planner 排班 搓玉 缺钱", Target::Page(Page::Planner)),
        ("solver", "战斗规划", "静态求解与限时推演", "作战 关卡 solver 求解器 预算 planner", Target::Page(Page::Solve)),
        ("replay", "回放", "播放录屏或浏览事件", "本机回放 replay journal 录像 录屏 视频 复盘", Target::Page(Page::Replay)),
        ("story", "剧情阅读", "本机故事与章节", "story avg", Target::Page(Page::Story)),
        ("friends", "好友", "本机服好友与申请", "社交 friend", Target::Page(Page::Friends)),
        ("official", "官服账号", "读取账号、同步与导出", "登录 导入 卡池 录像 同步账号", Target::Page(Page::Official)),
        ("backups", "备份与导入", "本机玩家与恢复", "存档 还原 backup 恢复存档 回档", Target::Page(Page::Backups)),
        ("targets", "服务器列表", "本机、官服与第三方服", "管理服务器 连接 地址 添加 加服 服务器地址", Target::Page(Page::Connections)),
        ("install", "游戏安装", "定位游戏目录", "自动检测 路径", Target::Page(Page::Install)),
        ("appearance", "外观", "主题与自定义配色", "深色 浅色 高对比 颜色", Target::Page(Page::Appearance)),
        ("resources", "本机资源", "自动匹配或固定版本", "内容包 发布 资源版本", Resource(ResourceTab::Versions)),
        ("library", "导入与目录", "读取游戏资源或导入发布", "本机资源 资源库 路径", Resource(ResourceTab::Library)),
        ("recycle", "回收区", "恢复已移除的资源", "资源库 恢复", Resource(ResourceTab::Recycle)),
        ("audit", "分发检查", "检查资源配置", "离线 分发", Resource(ResourceTab::Audit)),
        ("server", "服务端", "本机服务总览与启停", "概览 运行状态 地址 内存 启动 停服", Server(ServerTab::Overview)),
        ("ports", "启动设置", "端口、规程与存档权限", "服务端 只读 写入", Server(ServerTab::Settings)),
        ("server-log", "服务日志", "查看服务端日志", "服务器 log", Server(ServerTab::Logs)),
        ("diagnostics", "服务诊断", "服务查询与检查", "服务端 房间", Server(ServerTab::Diagnostics)),
        ("client", "客户端状态", "游戏进程与版本", "客户端 检测 client", Client(ClientPanel::State)),
        ("client-log", "客户端日志", "游戏运行日志", "log", Client(ClientPanel::Logs)),
        ("preview", "游戏画面", "客户端预览", "窗口 输入", Client(ClientPanel::Preview)),
        ("bridge", "连接配置", "客户端连接设置", "桥 恢复官服", Client(ClientPanel::Connection)),
        ("plugins", "插件", "开关、原位预览与技能工坊", "模块 lua 设定 plugins 技能工坊 自定义技能 积木 试放 skill graph", Client(ClientPanel::Plugins)),
        ("versions", "构建版本", "归档与切换工具", "项目维护 版本号 回退", Target::Page(Page::Versions)),
        ("project", "项目维护", "构建组件与管理版本", "开发维护 打包 编译", Target::Page(Page::Maintenance)),
    ].into_iter().map(|(id, title, hint, aliases, target)| Entry { id, title, hint, aliases, target })
}

impl Finder {
    pub(crate) fn new(repo: &Path, window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let query = input(window, cx, "搜索功能或分组，例如「仓库」「日志」", String::new());
        cx.subscribe(&query, |ui, _, event: &InputEvent, cx| {
            if !ui.finder.open { return; }
            match event {
                InputEvent::Change => {
                    ui.finder.selected = 0;
                    ui.finder.scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(&entry) = ui.finder_matches(cx).get(ui.finder.selected) {
                        ui.visit(entry, cx);
                    }
                }
                _ => {}
            }
        }).detach();
        let mut pins: Vec<String> = appearance::read_preference(repo.join(PINS))
            .unwrap_or_else(|| ["operators", "items", "squads"].map(str::to_owned).into());
        let mut seen = std::collections::BTreeSet::new();
        pins.retain_mut(|id| {
            if id.as_str() == "maintenance" { *id = "project".to_owned(); }
            entries().any(|e| e.id == id.as_str()) && seen.insert(id.clone())
        });
        pins.truncate(PIN_LIMIT);
        Self { open: false, query, selected: 0, scroll: ScrollHandle::new(), pins, notice: None }
    }

    pub(crate) fn close(&mut self) { self.open = false; }
}

impl Desktop {
    fn finder_matches(&self, cx: &App) -> Vec<Entry> {
        let raw = self.finder.query.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<_> = entries().filter(|e| {
            let page = e.page();
            if !self.page_available(page) { return false; }
            let root = if !self.management_only && page.in_settings() { "设置" } else { "" };
            let terms = [e.title, e.hint, e.aliases, page.title(), self.group_name(page), root];
            raw.split_whitespace().all(|word| terms.iter().any(|term| term.to_lowercase().contains(word)))
        }).collect();
        rows.sort_by_key(|e| (!e.title.starts_with(&raw), !e.title.contains(&raw), self.navigation_order(e.page())));
        rows
    }

    pub(crate) fn open_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_select.close();
        self.finder.selected = 0;
        self.finder.notice = None;
        self.finder.open = true;
        self.finder.scroll.set_offset(point(px(0.), px(0.)));
        self.finder.query.update(cx, |field, cx| {
            field.set_value("", window, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn close_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finder.close();
        self.workspace_focus.focus(window);
        cx.notify();
    }

    pub(crate) fn workspace_keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let mods = &key.modifiers;
        if !mods.control && !mods.alt && !mods.platform && key.key == "tab" && !self.finder.open {
            if mods.shift { window.focus_prev(); } else { window.focus_next(); }
        } else if !self.finder.open && mods.control && !mods.alt && !mods.shift && key.key=="j" {
            self.toggle_ledger(cx);
        } else if !self.finder.open && self.workspace.ledger.open && key.key=="escape" {
            self.workspace_back(window,cx);
        } else if mods.control && !mods.alt && !mods.shift && key.key == "k" {
            if self.finder.open { self.close_finder(window, cx); } else { self.open_finder(window, cx); }
        } else if mods.alt && !mods.control && key.key == "left" {
            self.workspace_back(window, cx);
        } else if self.finder.open && key.key == "escape" {
            self.close_finder(window, cx);
        } else if self.finder.open && matches!(key.key.as_str(), "up" | "down") {
            let n = self.finder_matches(cx).len();
            if n > 0 {
                let step = if key.key == "up" { n - 1 } else { 1 };
                self.finder.selected = (self.finder.selected + step) % n;
                self.finder.scroll.scroll_to_item(self.finder.selected);
                cx.notify();
            }
        } else { return; }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn visit(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if !self.page_available(entry.page()) { return; }
        self.finder.close();
        self.workspace.ledger.close();
        self.workspace.report = None;
        match entry.target {
            Target::Page(page) => self.navigate(page, cx),
            Target::Save(tab) => self.open_save_section(tab, cx),
            Target::Client(panel) => {
                self.navigate(Page::Client, cx);
                self.choose_client_panel(panel, cx);
            }
            Target::Resource(tab) => {
                self.resource_tab = tab;
                self.navigate(Page::Releases, cx);
            }
            Target::Server(tab) => {
                self.navigate(Page::Server, cx);
                self.select_server_tab(tab, cx);
            }
        }
        cx.notify();
    }

    fn toggle_pin(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let mut next = self.finder.pins.clone();
        if let Some(i) = next.iter().position(|id| id == entry.id) {
            next.remove(i);
        } else if next.len() < PIN_LIMIT {
            next.push(entry.id.to_owned());
        } else { return; }
        self.finder.notice = if appearance::write_preference(self.repo.join(PINS), &next).is_ok() {
            self.finder.pins = next;
            None
        } else {
            Some("没能保存首页快捷入口，原设置未变。")
        };
        cx.notify();
    }

    pub(crate) fn render_finder(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let f = &self.finder;
        let rows = self.finder_matches(cx);
        let scope = if self.profile_error.is_some() {
            "本机存档不可用".to_owned()
        } else {
            let slot = self.profiles.active();
            format!("本机 · {} · {}", slot.name, slot.template.label())
        };
        let wide = self.workspace.content_width() >= 610.;
        let at_limit = f.pins.len() >= PIN_LIMIT;
        let pin_status = if at_limit {
            format!("已固定 {PIN_LIMIT} 项，取消一项后可再添加")
        } else {
            format!("首页已固定 {} / {PIN_LIMIT} 项", f.pins.len())
        };
        div().flex_1().min_h_0().flex().flex_col().gap_2().px(px(self.workspace.inset())).pb_3()
            .child(div().flex_none().child(Input::new(&f.query).w_full().rounded_full()
                .h(px(50.)).px_4().prefix(glyph("icons/search.svg", p.accent, 22.)).cleanable(true)))
            .child(div().flex_none().flex().items_center().flex_wrap().gap_2().px_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("{} 项", rows.len())))
                .child(div().text_xs().text_color(p.muted).child("↑ ↓ 选择    Enter 打开    Esc 返回"))
                .when(!self.management_only, |row| row.child(div().flex_1())
                    .child(div().text_xs().text_color(p.accent).child(pin_status))))
            .when_some(f.notice, |view, note| view.child(div().text_sm().text_color(p.warning).child(note)))
            .when(rows.is_empty(), |view| view.child(
                div().py_5().rounded(px(24.)).bg(p.panel).flex().flex_col().items_center().gap_2()
                    .child(glyph("icons/search.svg", p.accent, 28.))
                    .child(div().text_sm().text_color(p.muted).child("没找到对应功能，试试「存档」或「日志」。")),
            ))
            .child(div().relative().flex_1().min_h_0().child(
                div().id("finder-results").size_full().pr_2().flex().flex_col().gap(px(3.))
                    .overflow_y_scroll().track_scroll(&f.scroll)
                    .children(rows.into_iter().enumerate().map(|(i, entry)| {
                        let chosen = i == f.selected;
                        let pinned = f.pins.iter().any(|id| id == entry.id);
                        let page = entry.page();
                        let root = if !self.management_only && page.in_settings() { "设置 › " } else { "" };
                        let parent = page.navigation_page();
                        let context = if parent.title() == entry.title {
                            format!("{root}{} · {}", self.group_name(page), entry.hint)
                        } else {
                            format!("{root}{} › {} · {}", self.group_name(page), parent.title(), entry.hint)
                        };
                        div().flex_none().flex().min_w_0().items_center().rounded(px(18.)).gap_1()
                            .when(chosen, |row| row.rounded(px(28.)))
                            .bg(if chosen { p.selected } else { p.panel })
                            .child(div().flex_1().min_w_0().child(
                                Button::new(("jump", i)).ghost().px_3().w_full().justify_start()
                                    .rounded(px(if chosen { 28. } else { 18. }))
                                    .h(px(if wide { 56. } else { 64. })).tooltip(format!("{} · {context}", entry.title))
                                    .child(div().size(px(36.)).flex_none().rounded_full().flex().items_center().justify_center()
                                        .bg(if chosen { p.primary } else { p.surface })
                                        .child(glyph(entry.icon(), if chosen { p.on_primary } else { p.muted }, 21.)))
                                    .child(div().min_w_0().flex().gap_1().pl_1()
                                        .when(!wide, |row| row.flex_col())
                                        .when(wide, |row| row.items_center())
                                        .child(div().w(px(110.)).text_base().text_color(p.text)
                                            .font_weight(FontWeight::SEMIBOLD).child(entry.title))
                                        .child(div().min_w_0().truncate().text_sm().text_color(p.muted).child(context)))
                                    .on_click(cx.listener(move |ui, _, _, cx| ui.visit(entry, cx))),
                            ))
                            .when(!self.management_only, |row| {
                                let (color, action) = if pinned {
                                    (p.on_secondary_container, "从首页移除")
                                } else if at_limit {
                                    (p.muted.opacity(0.6), "请先取消一个已固定的入口")
                                } else {
                                    (p.muted, "固定到首页")
                                };
                                row.child(Button::new(("pin-home", i)).ghost().compact().rounded_full().mr_2()
                                    .disabled(at_limit && !pinned)
                                    .tooltip(action)
                                    .when(pinned, |pin| pin.bg(p.secondary_container))
                                    .child(glyph(if pinned { "game-ui/pinned.svg" } else { "game-ui/pin.svg" }, color, 18.))
                                    .when(wide, |pin| pin.child(div().text_sm().text_color(color)
                                        .child(if pinned { "已固定" } else { "固定" })))
                                    .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_pin(entry, cx))))
                            })
                    })),
            ).vertical_scrollbar(&f.scroll))
            .child(div().flex_none().px_2().text_xs().text_color(p.muted).truncate()
                .child(format!("当前游戏目标：{}　/　{}", self.connections.label(), scope)))
    }

    pub(crate) fn shortcuts(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let pins = &self.finder.pins;
        let n = u16::try_from(pins.len()).unwrap_or(1).max(1);
        let columns = self.workspace.columns(195., n);
        let columns = if n == 4 && columns == 3 { 2 } else { columns };
        div().flex().flex_col().min_w_0().gap_2()
            .child(div().flex().items_center().justify_between()
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("常用入口"))
                .child(Button::new("edit-pins").ghost().rounded_full().px_3()
                    .child(glyph("game-ui/pin.svg", p.accent, 17.))
                    .child(div().text_sm().text_color(p.accent).child("自定义"))
                    .on_click(cx.listener(|ui, _, w, cx| ui.open_finder(w, cx)))))
            .when(pins.is_empty(), |view| view.child(
                div().p_4().rounded(px(20.)).bg(p.panel).text_sm().text_color(p.muted)
                    .child(format!("点「自定义」可固定最多 {PIN_LIMIT} 个常用入口。")),
            ))
            .when(!pins.is_empty(), |view| view.child(
                div().grid().grid_cols(columns).gap(px(10.)).children(
                    pins.iter().filter_map(|id| entries().find(|entry| entry.id == id))
                        .enumerate().map(|(index, entry)| self.pinned_shortcut(index, entry, cx)),
                ),
            ))
    }

    fn pinned_shortcut(&self, index: usize, entry: Entry, cx: &Context<Self>) -> Button {
        let p = self.appearance.palette();
        let shape = div().size(px(48.)).flex_none().flex().items_center().justify_center();
        let (background, foreground, shape) = match index {
            0 => (p.selected, p.text, shape.rounded_full()),
            1 => (p.tertiary_container, p.on_tertiary_container,
                shape.rounded(px(9.)).rounded_tl(px(24.)).rounded_br(px(24.))),
            2 => (p.secondary_container, p.on_secondary_container, shape.rounded(px(15.))),
            _ => (p.surface, p.text, shape.rounded(px(24.)).rounded_bl(px(9.)).rounded_br(px(9.))),
        };
        let (badge, ink) = if index == 0 {
            (p.primary, p.on_primary)
        } else {
            (background.blend(p.panel.opacity(0.65)), foreground)
        };
        Button::new(("hub-pin", index))
            .custom(ButtonCustomVariant::new(cx).color(background)
                .hover(background.blend(foreground.opacity(0.08)))
                .active(background.blend(foreground.opacity(0.14))))
            .w_full().min_w_0().h(px(96.)).rounded(px(26.)).px_4().justify_start()
            .tooltip(format!("{} · {}", entry.title, entry.hint))
            .child(shape.bg(badge).child(glyph(entry.icon(), ink, 27.)))
            .child(div().flex().flex_col().gap_1().min_w_0().pl_1().text_color(foreground)
                .child(div().truncate().text_base().font_weight(FontWeight::SEMIBOLD).child(entry.title))
                .child(div().truncate().text_sm().child(entry.hint)))
            .on_click(cx.listener(move |ui, _, _, cx| ui.visit(entry, cx)))
    }
}
