use gpui_pages::prelude::*;

pub struct LoadingPage;

impl Page for LoadingPage {
    fn new(_: &mut Context<Self>) -> Self {
        Self
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().text_lg().child("Loading page...")
    }
}
