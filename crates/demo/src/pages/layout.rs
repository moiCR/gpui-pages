use crate::AppRoute;
use gpui_pages::{
    gpui::{FontWeight, rgb},
    prelude::*,
};

pub(crate) struct RootLayout(AnyView);

impl PageLayout for RootLayout {
    fn new(child: AnyView, _: &mut Context<Self>) -> Self {
        Self(child)
    }

    fn set_child(&mut self, child: AnyView) {
        self.0 = child;
    }

    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_loading = router(window, cx).is_some_and(|manager| manager.read(cx).is_loading());
        let active_style = |el: gpui_pages::gpui::Stateful<gpui_pages::gpui::Div>| {
            el.font_weight(FontWeight::BOLD).text_color(rgb(0x3b82f6))
        };

        div()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .child(
                        div()
                            .id("nav-back")
                            .cursor_pointer()
                            .child("< Back")
                            .on_click(|_, window, cx| {
                                if let Some(manager) = router(window, cx) {
                                    manager.update(cx, |manager, cx| {
                                        manager.back(cx);
                                    });
                                }
                            }),
                    )
                    .child(
                        div()
                            .id("nav-forward")
                            .cursor_pointer()
                            .child("Forward >")
                            .on_click(|_, window, cx| {
                                if let Some(manager) = router(window, cx) {
                                    manager.update(cx, |manager, cx| {
                                        manager.forward(cx);
                                    });
                                }
                            }),
                    )
                    .child(
                        Link::new("link-home", AppRoute::Index)
                            .exact()
                            .active_style(active_style)
                            .child("Home"),
                    )
                    .child(
                        Link::new("link-dashboard", AppRoute::Dashboard)
                            .exact()
                            .active_style(active_style)
                            .child("Dashboard"),
                    )
                    .child(
                        Link::new("link-juanito", AppRoute::DashboardJuanito)
                            .active_style(active_style)
                            .child("Juanito"),
                    )
                    .child(
                        Link::new("link-settings", AppRoute::DashboardSettings)
                            .active_style(active_style)
                            .child("Settings"),
                    )
                    .child(
                        Link::new(
                            "link-item-42",
                            AppRoute::DashboardId { id: "42".into() },
                        )
                        .active_style(active_style)
                        .child("Item 42"),
                    )
                    .child(
                        Link::new(
                            "link-item-73",
                            AppRoute::DashboardId { id: "73".into() },
                        )
                        .active_style(active_style)
                        .child("Item 73"),
                    )
                    .child(
                        Link::new("link-profile", AppRoute::Profile)
                            .active_style(active_style)
                            .child("Profile"),
                    )
                    .child(
                        Link::new(
                            "link-user-async",
                            AppRoute::UserProfileId { id: "42".into() },
                        )
                        .active_style(active_style)
                        .child("Async User"),
                    )
                    .child(
                        Link::new(
                            "link-user-err",
                            AppRoute::UserProfileId {
                                id: "error".into(),
                            },
                        )
                        .active_style(active_style)
                        .child("Async Error"),
                    )
                    .child(
                        Link::new("link-404", "/does-not-exist")
                            .active_style(active_style)
                            .child("404 Test"),
                    ),
            )
            .when(is_loading, |el| el.child("Routing: loading..."))
            .child("Root")
            .child(self.0.clone())
    }
}
