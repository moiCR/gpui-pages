use gpui_pages::{
    gpui::{App, SharedString, Task},
    prelude::*,
};
use std::time::Duration;

pub struct UserProfileData {
    pub id: String,
    pub display_name: String,
}

pub struct UserProfilePage {
    data: UserProfileData,
}

impl AsyncPage for UserProfilePage {
    type Data = UserProfileData;
    type Error = String;

    fn load(params: RouteParams, cx: &mut App) -> Task<Result<Self::Data, Self::Error>> {
        let id = params.get("id").unwrap_or_default().to_owned();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            if id == "error" {
                return Err(format!("could not load profile for '{id}'"));
            }
            Ok(UserProfileData {
                display_name: format!("User #{id}"),
                id,
            })
        })
    }

    fn new(data: Self::Data, _: &mut Context<Self>) -> Self {
        Self { data }
    }

    fn title(&self, _: &App) -> Option<SharedString> {
        Some(self.data.display_name.clone().into())
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xl().child(self.data.display_name.clone()))
            .child(format!("Loaded async profile for id={}", self.data.id))
    }
}
