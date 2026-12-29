use super::*;

pub(super) fn localized_input<V: EventEmitter<LocaleChanged> + 'static>(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<V>,
    configure: impl FnOnce(InputState) -> InputState,
) -> Entity<InputState> {
    let owner = cx.entity();
    cx.new(|cx: &mut Context<InputState>| {
        cx.subscribe_in(&owner, window, move |input, _, _: &LocaleChanged, w, cx| {
            input.set_placeholder(tr(placeholder), w, cx);
        })
        .detach();
        configure(InputState::new(window, cx).placeholder(tr(placeholder)))
    })
}

pub(super) fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub(super) fn col() -> Div {
    div().flex().flex_col()
}
pub(super) fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}
pub(super) fn label(text: impl Into<SharedString>, size: f32, color: Hsla) -> Div {
    div()
        .text_color(color)
        .text_size(px(size))
        .whitespace_nowrap()
        .child(text.into())
}
pub(super) fn bold(text: impl Into<SharedString>, size: f32, color: Hsla) -> Div {
    label(text, size, color).font_weight(FontWeight::SEMIBOLD)
}
pub(super) fn click<V: 'static>(
    id: impl Into<ElementId>,
    content: Div,
    cx: &Context<V>,
    action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    content
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .hover(|d| d.opacity(0.78))
        .active(|d| d.opacity(0.58))
        .on_click(cx.listener(move |app, _, window, cx| {
            action(app, window, cx);
            cx.notify();
        }))
}
pub(super) fn panel(p: Palette) -> Div {
    col()
        .w_full()
        .flex_shrink_0()
        .bg(p.panel)
        .border_1()
        .border_color(p.border.opacity(0.25))
        .rounded(px(14.))
}
pub(super) fn modal_panel(width: f32, p: Palette) -> Div {
    panel(p)
        .w(px(width))
        .max_h(relative(0.86))
        .shadow_xl()
        .p(px(21.))
        .gap(px(16.))
}

pub(super) fn modal_overlay(
    top: f32,
    panel: Div,
    scroll_id: &'static str,
    body: Div,
    actions: Option<Div>,
) -> Div {
    row()
        .absolute()
        .top(px(top))
        .bottom_0()
        .left_0()
        .right_0()
        .justify_center()
        .bg(black().opacity(0.56))
        .occlude()
        .child(panel.child(body.id(scroll_id).min_h_0().overflow_y_scroll()).children(actions))
}

pub(super) fn modal_actions() -> Div {
    row().justify_end().gap(px(10.))
}

pub(super) fn heading(title: &'static str, p: Palette) -> Div {
    row()
        .w_full()
        .h(px(72.))
        .pt(px(6.))
        .px(px(5.))
        .flex_shrink_0()
        .justify_between()
        .child(bold(title, 31., p.text).font_weight(FontWeight::BOLD))
}
pub(super) fn section(title: &'static str, p: Palette) -> Div {
    row()
        .h(px(60.))
        .pt(px(8.))
        .px(px(6.))
        .flex_shrink_0()
        .justify_between()
        .child(bold(title, 23., p.text))
}
pub(super) fn toggle(on: bool, p: Palette) -> Div {
    row()
        .w(px(48.))
        .h(px(24.))
        .px(px(3.))
        .rounded_full()
        .bg(if on { p.primary } else { p.border })
        .when(on, |r| r.justify_end())
        .child(
            div()
                .size(px(18.))
                .rounded_full()
                .bg(if on { p.on_primary } else { p.panel }),
        )
}
pub(super) fn status(text: &'static str, color: Hsla) -> Div {
    row()
        .gap(px(10.))
        .child(div().size(px(10.)).bg(color).rounded_full())
        .child(bold(text, 16., color))
}
pub(super) fn button(key: &'static str, text: &'static str, bg: Hsla, fg: Hsla) -> Div {
    row()
        .justify_center()
        .gap(px(9.))
        .px(px(17.))
        .h(px(38.))
        .rounded(px(9.))
        .bg(bg)
        .when(!key.is_empty(), |d| d.child(icon(key, 19., fg)))
        .when(!text.is_empty(), |d| d.child(bold(text, 16., fg)))
}
pub(super) fn primary(key: &'static str, text: &'static str, p: Palette) -> Div {
    button(key, text, p.primary, p.on_primary)
}
pub(super) fn secondary(key: &'static str, text: &'static str, p: Palette) -> Div {
    button(key, text, p.surface, p.accent)
}
pub(super) fn ghost(key: &'static str, text: &'static str, fg: Hsla) -> Div {
    button(key, text, transparent_black(), fg).px(px(6.))
}
pub(super) fn tile(key: &'static str, size: f32, p: Palette) -> Div {
    row()
        .justify_center()
        .size(px(size))
        .flex_shrink_0()
        .bg(p.surface)
        .rounded(px(size * 0.2))
        .child(icon(key, size * 0.54, p.accent))
}
pub(super) fn line(key: &'static str, title: &'static str, border: bool, p: Palette) -> Div {
    row()
        .w_full()
        .h(px(58.))
        .px(px(19.))
        .gap(px(18.))
        .justify_between()
        .when(border, |d| {
            d.border_t_1().border_color(p.border.opacity(0.25))
        })
        .child(
            row()
                .gap(px(18.))
                .child(icon(key, 24., p.accent))
                .child(bold(title, 17., p.text)),
        )
}
pub(super) fn detail(value: impl Into<SharedString>, key: &'static str, p: Palette) -> Div {
    row()
        .min_w_0()
        .gap(px(18.))
        .child(label(value, 17., p.text).truncate())
        .child(icon(key, 21., p.muted))
}
pub(super) fn banner(art: &Arc<RenderImage>, height: f32, compact: bool) -> Div {
    let radius = px(16.);
    col()
        .relative()
        .w_full()
        .h(px(height))
        .flex_shrink_0()
        .justify_center()
        .px(px(if compact { 19. } else { 35. }))
        .overflow_hidden()
        .rounded(radius)
        .child(
            img(art.clone())
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(if compact {
                    ObjectFit::Cover
                } else {
                    ObjectFit::Fill
                })
                .rounded(radius),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(rgba(0x0c0a19bc), 0.),
                    linear_color_stop(rgba(0x0c0a1900), if compact { 0.96 } else { 0.62 }),
                )),
        )
}
pub(super) fn summary(
    top: &'static str,
    color: Hsla,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    compact: bool,
) -> Div {
    col()
        .gap(px(10.))
        .child(status(top, color))
        .child(bold(title, if compact { 24. } else { 33. }, white()).truncate())
        .child(label(detail, 16., rgb(0xe4dfed).into()).truncate())
}
pub(super) fn tabs(
    names: [&'static str; 2],
    second: bool,
    p: Palette,
    cx: &Context<Desktop>,
    select: fn(&mut Desktop, bool, &mut Window, &mut Context<Desktop>),
) -> Div {
    row()
        .w_full()
        .h(px(64.))
        .pt(px(10.))
        .mb(px(19.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(p.border.opacity(0.5))
        .children(names.into_iter().enumerate().map(|(i, title)| {
            let active = second == (i == 1);
            click(
                title,
                row()
                    .justify_center()
                    .px(px(16.))
                    .h_full()
                    .border_b(px(4.))
                    .border_color(if active {
                        p.primary
                    } else {
                        transparent_black()
                    })
                    .child(bold(tr(title), 19., if active { p.accent } else { p.muted })),
                cx,
                move |app, w, c| select(app, i == 1, w, c),
            )
        }))
        .child(div().flex_1())
}
pub(super) fn hint(text: impl Into<SharedString>, p: Palette) -> Div {
    row()
        .px(px(20.))
        .py(px(28.))
        .child(div().text_color(p.muted).child(text.into()))
}
