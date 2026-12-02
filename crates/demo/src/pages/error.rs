use gpui_pages::prelude::*;

pub struct RootErrorPage {
    error: PageError,
}

impl ErrorPage for RootErrorPage {
    fn new(error: PageError, _: &mut Context<Self>) -> Self {
        Self { error }
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xl().child("Failed to load page"))
            .child(format!("{}: {}", self.error.path, self.error.message))
            .child(
                div()
                    .id("retry-load")
                    .cursor_pointer()
                    .child("Retry")
                    .on_click(|_, window, cx| {
                        if let Some(manager) = router(window, cx) {
                            manager.update(cx, |manager, cx| {
                                manager.reload(cx);
                            });
                        }
                    }),
            )
    }
}
