use super::*;
use gpui_component::input::InputEvent;

type Current = fn(&mut Console) -> Option<&mut Search>;

pub(super) struct Search {
    pub(super) input: Entity<InputState>,
    index: usize,
    size: usize,
    current: Current,
}

impl Search {
    pub(super) fn new(
        placeholder: &'static str,
        size: usize,
        current: Current,
        w: &mut Window,
        cx: &mut Context<Console>,
    ) -> Self {
        let input = field(placeholder, w, cx);
        cx.subscribe(&input, move |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(search) = current(app)
            {
                search.first();
                cx.notify();
            }
        })
        .detach();
        Self { input, index: 0, size, current }
    }

    pub(super) fn first(&mut self) {
        self.index = 0;
    }

    pub(super) fn clear(&mut self, w: &mut Window, cx: &mut Context<Console>) {
        self.first();
        self.input.update(cx, |input, c| input.set_value("", w, c));
    }

    pub(super) fn term(&self, cx: &Context<Console>) -> String {
        self.input.read(cx).value().trim().to_ascii_lowercase()
    }

    pub(super) fn matching<'a>(
        &self,
        rows: impl Iterator<Item = &'a Value>,
        keys: &[&str],
        cx: &Context<Console>,
    ) -> Vec<&'a Value> {
        let term = self.input.read(cx).value().trim().to_lowercase();
        rows.filter(|item| {
            term.is_empty() || keys.iter().any(|key| string(&item[*key]).to_lowercase().contains(&term))
        })
        .collect()
    }

    pub(super) fn page<T>(&self, rows: Vec<T>) -> (Pager, impl Iterator<Item = (usize, T)>) {
        let total = rows.len();
        let pages = total.div_ceil(self.size);
        let index = self.index.min(pages.saturating_sub(1));
        let pager = Pager { total, pages, index, current: self.current };
        (pager, rows.into_iter().skip(index * self.size).take(self.size).enumerate())
    }
}

pub(super) struct Pager {
    pub(super) total: usize,
    pub(super) pages: usize,
    pub(super) index: usize,
    current: Current,
}

impl Pager {
    pub(super) fn buttons(
        self,
        mut footer: Div,
        [prev, next]: [&'static str; 2],
        p: Palette,
        cx: &Context<Console>,
    ) -> Div {
        let current = self.current;
        for (key, title, target) in [
            (prev, tr("上一页"), self.index.checked_sub(1)),
            (next, tr("下一页"), (self.index + 1 < self.pages).then_some(self.index + 1)),
        ] {
            if let Some(target) = target {
                footer = footer.child(command(key, "", title, false, p, cx, move |app, _, _| {
                    if let Some(search) = current(app) {
                        search.index = target;
                    }
                }));
            }
        }
        footer
    }

    pub(super) fn footer(self, text: String, p: Palette, cx: &Context<Console>) -> Div {
        let footer = row().gap(px(6.)).child(label(text, 13., p.muted).flex_1());
        self.buttons(footer, ["previous", "next"], p, cx)
    }
}
