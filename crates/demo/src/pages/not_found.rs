use gpui_pages::prelude::*;

pub struct NotFoundPage {
    path: String,
}

impl Page for NotFoundPage {
    fn new(_: &mut Context<Self>) -> Self {
        Self {
            path: String::new(),
        }
    }

    fn on_params(&mut self, params: &RouteParams, _: &mut Context<Self>) {
        self.path = params.path().to_owned();
    }

    fn options() -> PageOptions {
        PageOptions::default().title("Not Found")
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xl().child("404 — Page not found"))
            .child(format!("No route matches {}", self.path))
            .child(Link::new("go-home", crate::AppRoute::Index).child("Back to Home"))
    }
}
