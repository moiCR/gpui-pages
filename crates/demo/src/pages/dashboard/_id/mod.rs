use gpui_pages::prelude::*;

pub struct DashboardItem {
    id: String,
}

impl Page for DashboardItem {
    fn new(_: &mut Context<Self>) -> Self {
        Self { id: String::new() }
    }

    fn on_params(&mut self, params: &RouteParams, _: &mut Context<Self>) {
        self.id = params.get("id").unwrap_or_default().to_owned();
    }

    fn title(&self, _: &App) -> Option<SharedString> {
        (!self.id.is_empty()).then(|| format!("Item {}", self.id).into())
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().text_xl().child(format!("Dashboard item {}", self.id))
    }
}
