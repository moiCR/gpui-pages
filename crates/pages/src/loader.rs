use crate::{
    guard::GuardDecision,
    runtime::{MountedPage, NavigationData, Page},
    transition::PageOptions,
    url::RouteParams,
};
use gpui::{AnyView, App, AppContext, Context, IntoElement, Render, SharedString, Task, Window};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageError {
    pub path: SharedString,
    pub message: SharedString,
}

pub trait ErrorPage: Render {
    fn new(error: PageError, cx: &mut Context<Self>) -> Self;
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement;
}

pub trait AsyncPage: Render {
    type Data: 'static;
    type Error: std::fmt::Display + 'static;

    fn load(params: RouteParams, cx: &mut App) -> Task<Result<Self::Data, Self::Error>>;
    fn new(data: Self::Data, cx: &mut Context<Self>) -> Self;
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement;

    fn on_params(&mut self, _params: &RouteParams, _cx: &mut Context<Self>) {}

    fn on_navigate(&mut self, _data: NavigationData, _cx: &mut Context<Self>) {}

    fn on_mount(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn before_leave(&mut self, _to: &str, _cx: &mut Context<Self>) -> GuardDecision {
        GuardDecision::Allow
    }

    fn title(&self, _cx: &App) -> Option<SharedString> {
        None
    }

    fn options() -> PageOptions {
        PageOptions::default()
    }
}

pub type LoadedPageFactory =
    Box<dyn FnOnce(&RouteParams, Option<NavigationData>, &mut App) -> MountedPage>;

pub fn load_async_page<P: AsyncPage>(
    params: RouteParams,
    cx: &mut App,
) -> Task<Result<LoadedPageFactory, String>> {
    let load_task = P::load(params, cx);
    cx.spawn(async move |_| match load_task.await {
        Ok(data) => Ok(Box::new(
            move |params: &RouteParams, nav_data: Option<NavigationData>, cx: &mut App| {
                mount_async_page_instance::<P>(data, params, nav_data, cx)
            },
        ) as LoadedPageFactory),
        Err(error) => Err(error.to_string()),
    })
}

fn mount_async_page_instance<P: AsyncPage>(
    data: P::Data,
    params: &RouteParams,
    nav_data: Option<NavigationData>,
    cx: &mut App,
) -> MountedPage {
    let entity = cx.new(|cx| {
        let mut page = P::new(data, cx);
        page.on_params(params, cx);
        if let Some(nav_data) = nav_data {
            page.on_navigate(nav_data, cx);
        }
        page
    });
    let mount_entity = entity.clone();
    let leave_entity = entity.clone();
    let title_entity = entity.clone();
    MountedPage {
        view: entity.into(),
        on_mount: Some(Box::new(move |window, cx| {
            mount_entity.update(cx, |page, cx| page.on_mount(window, cx));
        })),
        before_leave: Box::new(move |to, cx| {
            leave_entity.update(cx, |page, cx| page.before_leave(to, cx))
        }),
        dynamic_title: Box::new(move |cx| title_entity.read(cx).title(cx)),
    }
}

pub fn mount_error_page<E: ErrorPage>(error: PageError, cx: &mut App) -> AnyView {
    cx.new(|cx| E::new(error, cx)).into()
}

pub fn mount_simple_page<P: Page>(cx: &mut App) -> AnyView {
    cx.new(|cx| P::new(cx)).into()
}
