pub const TITLE: &str = "Dashboard layout";

use gpui_pages::{
    PageLayout,
    gpui::{AnyView, Context, IntoElement, Window, div, prelude::*},
};

pub(crate) struct DashboardLayout {
    count: usize,
}

impl PageLayout for DashboardLayout {
    fn new(_: &mut Context<Self>) -> Self {
        Self { count: 0 }
    }

    fn render(
        &mut self,
        child: AnyView,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .mt_4()
            .child(TITLE)
            .child(
                div()
                    .id("layout-counter")
                    .cursor_pointer()
                    .child(format!("Layout counter: {}", self.count))
                    .on_click(cx.listener(|layout, _, _, cx| {
                        layout.count += 1;
                        cx.notify();
                    })),
            )
            .child(child)
    }
}
