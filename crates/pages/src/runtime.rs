use crate::{
    guard::NavigationGuard,
    transition::{NavigationDirection, Transition},
    url::{ParsedLocation, parse_location},
};
pub use crate::{
    guard::{GuardContext, GuardDecision},
    link::Link,
    loader::{
        AsyncPage, ErrorPage, LoadedPageFactory, PageError, load_async_page, mount_error_page,
        mount_simple_page,
    },
    middleware::{
        AsyncMiddleware, Middleware, MiddlewareContext, MiddlewareHandler, MiddlewareMatcher,
        MiddlewareResponse,
    },
    transition::{PageAnimation, PageOptions, PagesConfig},
    url::{
        IntoRoutePath, RouteParams, normalize_route_path, percent_decode, percent_encode_segment,
    },
};
pub use gpui;
use gpui::{
    AnyView, App, AppContext, Application, Context, Empty, Entity, EntityId, EventEmitter, Global,
    IntoElement, ParentElement, Render, SharedString, Styled, Subscription, Task, WeakEntity,
    Window, WindowId, WindowOptions, div,
};
pub use gpui_pages_macros::include_pages;
use std::{any::Any, borrow::Cow, collections::HashMap, ops::Deref};

struct PagesEnabled;

impl Global for PagesEnabled {}

pub fn init(cx: &mut App) {
    if cx.try_global::<PagesEnabled>().is_none() {
        cx.set_global(PagesEnabled);
    }
}

struct AttachedRouter {
    manager: WeakEntity<PageManager>,
    _title_subscription: Subscription,
}

#[derive(Default)]
struct WindowRouters {
    routers: HashMap<WindowId, AttachedRouter>,
    _closed_subscription: Option<Subscription>,
}

impl Global for WindowRouters {}

fn register_window_router(window: &mut Window, manager: &Entity<PageManager>, cx: &mut App) {
    let window_handle = window.window_handle();
    let initial_title = window.window_title();
    let default_title = (!initial_title.is_empty()).then(|| SharedString::from(initial_title));
    if let Some(title) = manager.read(cx).current_title(cx) {
        window.set_window_title(&title);
    }
    let subscription = cx.observe(manager, move |manager, cx| {
        let title = manager
            .read(cx)
            .current_title(cx)
            .or_else(|| default_title.clone())
            .unwrap_or_default();
        let _ = window_handle.update(cx, |_, window, _| {
            window.set_window_title(&title);
        });
    });
    let closed_subscription = if cx
        .try_global::<WindowRouters>()
        .is_none_or(|routers| routers._closed_subscription.is_none())
    {
        Some(cx.on_window_closed(|cx, window_id| {
            if cx.has_global::<WindowRouters>() {
                cx.global_mut::<WindowRouters>().routers.remove(&window_id);
            }
        }))
    } else {
        None
    };
    let routers = cx.default_global::<WindowRouters>();
    if closed_subscription.is_some() {
        routers._closed_subscription = closed_subscription;
    }
    routers
        .routers
        .retain(|_, entry| entry.manager.is_upgradable());
    routers.routers.insert(
        window_handle.window_id(),
        AttachedRouter {
            manager: manager.downgrade(),
            _title_subscription: subscription,
        },
    );
}

pub trait ApplicationExt {
    fn use_pages(self) -> PagesApplication;
}

impl ApplicationExt for Application {
    fn use_pages(self) -> PagesApplication {
        PagesApplication {
            application: self,
            config: PagesConfig::default(),
        }
    }
}

pub struct PagesApplication {
    application: Application,
    config: PagesConfig,
}

impl PagesApplication {
    pub fn configure(mut self, config: PagesConfig) -> Self {
        self.config = config;
        self
    }

    pub fn routes(self, routes: impl IntoRouteTable) -> RoutedApplication {
        RoutedApplication {
            application: self,
            table: routes.into_route_table(),
            window_options: WindowOptions::default(),
        }
    }

    pub fn run_with(self, launch: impl FnOnce(&mut App) + 'static) {
        self.application.run(move |cx| {
            init(cx);
            launch(cx);
        });
    }
}

pub struct RoutedApplication {
    application: PagesApplication,
    table: PageRoutes,
    window_options: WindowOptions,
}

impl RoutedApplication {
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.window_options.titlebar.get_or_insert_default().title = Some(title.into());
        self
    }

    pub fn run(self) {
        let config = self.application.config.clone();
        let table = self.table;
        self.application.run_with(move |cx| {
            let manager = match PageManager::with_config(table, "/", config, cx) {
                Ok(manager) => {
                    let entity = cx.new(|_| manager);
                    PageManager::bind_initial_transition(&entity, cx);
                    entity.update(cx, |manager, cx| manager.start_initial_load(cx));
                    entity
                }
                Err(error) => {
                    eprintln!("{error}");
                    cx.quit();
                    return;
                }
            };
            let mut window_options = self.window_options;
            let default_title = window_options
                .titlebar
                .as_ref()
                .and_then(|bar| bar.title.clone());
            if let Some(title) = manager.read(cx).current_title(cx) {
                window_options.titlebar.get_or_insert_default().title = Some(title);
            }
            let open_task = cx.open_window(window_options, |window, cx| {
                cx.new(|cx| {
                    let title_subscription =
                        cx.observe_in(&manager, window, move |_, manager, window, cx| {
                            let title = manager
                                .read(cx)
                                .current_title(cx)
                                .or_else(|| default_title.clone())
                                .unwrap_or_default();
                            window.set_window_title(&title);
                        });
                    PagesRoot {
                        manager,
                        _title_subscription: title_subscription,
                    }
                })
            });
            cx.spawn(async move |cx| match open_task.await {
                Ok(_) => cx.update(|cx| cx.activate(true)),
                Err(error) => {
                    eprintln!("{error}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    }
}

struct PagesRoot {
    manager: Entity<PageManager>,
    _title_subscription: Subscription,
}

impl Render for PagesRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.manager.clone())
    }
}

pub fn router(window: &Window, cx: &App) -> Option<Entity<PageManager>> {
    if let Some(root) = window.root::<PagesRoot>().flatten() {
        return Some(root.read(cx).manager.clone());
    }
    cx.try_global::<WindowRouters>()?
        .routers
        .get(&window.window_handle().window_id())?
        .manager
        .upgrade()
}

#[derive(Default)]
struct LayoutChildren(HashMap<EntityId, AnyView>);

impl Global for LayoutChildren {}

pub trait PageLayout: Render {
    fn new(cx: &mut Context<Self>) -> Self;
    fn render(
        &mut self,
        child: AnyView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement;

    fn on_mount(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
}

pub fn render_layout<L: PageLayout>(
    layout: &mut L,
    window: &mut Window,
    cx: &mut Context<L>,
) -> impl IntoElement {
    let child = cx
        .try_global::<LayoutChildren>()
        .and_then(|children| children.0.get(&cx.entity_id()).cloned())
        .unwrap_or_else(|| cx.new(|_| Empty).into());
    <L as PageLayout>::render(layout, child, window, cx)
}

pub trait Page: Render {
    fn new(cx: &mut Context<Self>) -> Self;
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

pub struct NavigationData(Box<dyn Any>);

impl NavigationData {
    pub fn take<T: 'static>(self) -> Option<T> {
        self.0.downcast::<T>().ok().map(|value| *value)
    }
}

pub(crate) type MountHook = Box<dyn FnOnce(&mut Window, &mut App)>;
pub(crate) type BeforeLeaveCheck = Box<dyn Fn(&str, &mut App) -> GuardDecision>;
pub(crate) type DynamicTitleFn = Box<dyn Fn(&App) -> Option<SharedString>>;
pub(crate) type AsyncPageLoader = fn(RouteParams, &mut App) -> Task<Result<LoadedPageFactory, String>>;

pub struct MountedPage {
    pub(crate) view: AnyView,
    pub(crate) on_mount: Option<MountHook>,
    pub(crate) before_leave: BeforeLeaveCheck,
    pub(crate) dynamic_title: DynamicTitleFn,
}

pub fn mount_page<P: Page>(
    params: &RouteParams,
    data: Option<NavigationData>,
    cx: &mut App,
) -> MountedPage {
    let entity = cx.new(|cx| {
        let mut page = P::new(cx);
        page.on_params(params, cx);
        if let Some(data) = data {
            page.on_navigate(data, cx);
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

pub fn mount_layout<L: PageLayout>(child: AnyView, cx: &mut App) -> MountedLayout {
    MountedLayout::new::<L>(child, cx)
}

pub mod prelude {
    pub use crate::{
        ApplicationExt, AsyncMiddleware, AsyncPage, ErrorPage, GuardContext, GuardDecision,
        IntoRoutePath, Link, Middleware, MiddlewareContext, MiddlewareMatcher, MiddlewareResponse,
        NavigationData, NavigationEvent, Page, PageAnimation, PageError, PageLayout, PageOptions,
        PagesConfig, RouteParams, include_pages, router,
    };
    pub use gpui::{AnyView, App, Context, IntoElement, SharedString, Window, div, prelude::*};
}

type UpdateChild = Box<dyn Fn(AnyView, &mut App)>;
type NotifyLayout = Box<dyn Fn(&mut App)>;

pub struct MountedLayout {
    view: AnyView,
    update_child: UpdateChild,
    notify: NotifyLayout,
    on_mount: Option<MountHook>,
}

impl MountedLayout {
    pub fn new<L: PageLayout>(child: AnyView, cx: &mut App) -> Self {
        let entity = cx.new(|cx| L::new(cx));
        let entity_id = entity.entity_id();
        cx.default_global::<LayoutChildren>()
            .0
            .insert(entity_id, child);
        cx.observe_release(&entity, move |_, cx| {
            if cx.has_global::<LayoutChildren>() {
                cx.global_mut::<LayoutChildren>().0.remove(&entity_id);
            }
        })
        .detach();
        let notify_entity = entity.clone();
        let mount_entity = entity.clone();
        Self {
            view: entity.clone().into(),
            update_child: Box::new(move |child, cx| {
                cx.default_global::<LayoutChildren>()
                    .0
                    .insert(entity_id, child);
                entity.update(cx, |_, cx| {
                    cx.notify();
                });
            }),
            notify: Box::new(move |cx| {
                notify_entity.update(cx, |_, cx| {
                    cx.notify();
                });
            }),
            on_mount: Some(Box::new(move |window, cx| {
                mount_entity.update(cx, |layout, cx| layout.on_mount(window, cx));
            })),
        }
    }
}

pub struct Layout {
    pub id: &'static str,
    pub is_root: bool,
    pub mount: fn(AnyView, &mut App) -> MountedLayout,
}

#[derive(Clone, Copy)]
pub enum PageMount {
    Sync(fn(&RouteParams, Option<NavigationData>, &mut App) -> MountedPage),
    Async(AsyncPageLoader),
}

pub struct Route {
    pub path: &'static str,
    pub mount: PageMount,
    pub layouts: &'static [Layout],
    pub options: fn() -> PageOptions,
    pub loading: Option<fn(&mut App) -> AnyView>,
    pub error: Option<fn(PageError, &mut App) -> AnyView>,
}

impl Route {
    pub const fn sync(
        path: &'static str,
        mount: fn(&RouteParams, Option<NavigationData>, &mut App) -> MountedPage,
        layouts: &'static [Layout],
        options: fn() -> PageOptions,
    ) -> Self {
        Self {
            path,
            mount: PageMount::Sync(mount),
            layouts,
            options,
            loading: None,
            error: None,
        }
    }
}

pub struct NotFoundRoute {
    pub prefix: &'static str,
    pub mount: fn(&RouteParams, Option<NavigationData>, &mut App) -> MountedPage,
    pub layouts: &'static [Layout],
    pub options: fn() -> PageOptions,
}

#[derive(Clone, Copy)]
pub struct PageRoutes {
    pub routes: &'static [Route],
    pub not_found: &'static [NotFoundRoute],
    pub middleware: Option<MiddlewareHandler>,
}

impl Deref for PageRoutes {
    type Target = [Route];

    fn deref(&self) -> &Self::Target {
        self.routes
    }
}

pub trait IntoRouteTable {
    fn into_route_table(self) -> PageRoutes;
}

impl IntoRouteTable for &'static [Route] {
    fn into_route_table(self) -> PageRoutes {
        PageRoutes {
            routes: self,
            not_found: &[],
            middleware: None,
        }
    }
}

impl IntoRouteTable for PageRoutes {
    fn into_route_table(self) -> PageRoutes {
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationEvent {
    WillNavigate {
        from: SharedString,
        to: SharedString,
    },
    Loading {
        path: SharedString,
    },
    DidNavigate {
        from: Option<SharedString>,
        to: SharedString,
    },
    Blocked {
        from: SharedString,
        to: SharedString,
        reason: Option<SharedString>,
    },
    Redirected {
        from: SharedString,
        to: SharedString,
    },
    Rewritten {
        from: SharedString,
        to: SharedString,
    },
    NotFound {
        path: SharedString,
    },
    LoadError {
        path: SharedString,
        message: SharedString,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationError {
    Disabled,
    UnknownRoute(String),
    RedirectLoop(String),
    Blocked(Option<String>),
}

impl std::fmt::Display for NavigationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => f.write_str("call Application::use_pages() before mounting pages"),
            Self::UnknownRoute(path) => write!(f, "unknown page route {path}"),
            Self::RedirectLoop(path) => write!(f, "navigation redirect loop at {path}"),
            Self::Blocked(Some(reason)) => write!(f, "navigation blocked: {reason}"),
            Self::Blocked(None) => f.write_str("navigation blocked"),
        }
    }
}

impl std::error::Error for NavigationError {}

#[derive(Clone, Copy)]
enum HistoryMode {
    Push,
    Replace,
    GoTo(usize),
    Reload,
}

#[derive(Clone, Copy)]
enum ResolvedTarget {
    Matched(&'static Route),
    NotFound(&'static NotFoundRoute),
    Pending,
}

impl ResolvedTarget {
    fn options(self) -> PageOptions {
        match self {
            Self::Matched(route) => (route.options)(),
            Self::NotFound(route) => (route.options)(),
            Self::Pending => PageOptions::default(),
        }
    }

    fn active_layouts(self, options: PageOptions) -> &'static [Layout] {
        let layouts = match self {
            Self::Matched(route) => route.layouts,
            Self::NotFound(route) => route.layouts,
            Self::Pending => return &[],
        };
        match layouts {
            [root, nested @ ..] if options.omit_root_layout && root.is_root => nested,
            layouts => layouts,
        }
    }
}

#[derive(Clone)]
struct RouteMatch {
    target: ResolvedTarget,
    location: ParsedLocation,
    params: RouteParams,
}

impl RouteMatch {
    fn raw_location(&self) -> String {
        self.location.to_raw_url().to_string()
    }
}

enum PendingInitialLoad {
    AsyncPage {
        resolved: RouteMatch,
        loader: AsyncPageLoader,
        seq: u64,
    },
    AsyncMiddleware {
        location: ParsedLocation,
        seq: u64,
    },
}

enum PipelineStage {
    Middleware {
        location: ParsedLocation,
    },
    Guards {
        resolved: RouteMatch,
        guard_idx: usize,
    },
}

pub struct PageManager {
    table: PageRoutes,
    active: RouteMatch,
    active_layouts: &'static [Layout],
    layouts: Vec<MountedLayout>,
    view: AnyView,
    page: AnyView,
    config: PagesConfig,
    transition: Option<Entity<Transition>>,
    transition_id: u64,
    transition_depth: usize,
    history: Vec<RouteMatch>,
    history_index: usize,
    navigation_seq: u64,
    pending_task: Option<Task<()>>,
    loading_timer_task: Option<Task<()>>,
    pending_initial_load: Option<PendingInitialLoad>,
    is_loading: bool,
    before_leave_check: Option<BeforeLeaveCheck>,
    dynamic_title: Option<DynamicTitleFn>,
    custom_title: Option<SharedString>,
    pending_mounts: Vec<MountHook>,
}

impl EventEmitter<NavigationEvent> for PageManager {}

impl PageManager {
    pub fn new(
        routes: impl IntoRouteTable,
        path: impl IntoRoutePath,
        cx: &mut App,
    ) -> Result<Self, NavigationError> {
        Self::with_config(routes, path, PagesConfig::default(), cx)
    }

    pub fn attach(manager: &Entity<Self>, window: &mut Window, cx: &mut App) {
        register_window_router(window, manager, cx);
    }

    pub fn mount(
        routes: impl IntoRouteTable,
        path: impl IntoRoutePath,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Entity<Self>, NavigationError> {
        Self::mount_with_config(routes, path, PagesConfig::default(), window, cx)
    }

    pub fn mount_with_config(
        routes: impl IntoRouteTable,
        path: impl IntoRoutePath,
        config: PagesConfig,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Entity<Self>, NavigationError> {
        let manager = Self::with_config(routes, path, config, cx)?;
        let entity = cx.new(|_| manager);
        Self::bind_initial_transition(&entity, cx);
        entity.update(cx, |manager, cx| manager.start_initial_load(cx));
        Self::attach(&entity, window, cx);
        Ok(entity)
    }

    pub fn with_config(
        routes: impl IntoRouteTable,
        path: impl IntoRoutePath,
        config: PagesConfig,
        cx: &mut App,
    ) -> Result<Self, NavigationError> {
        if cx.try_global::<PagesEnabled>().is_none() {
            return Err(NavigationError::Disabled);
        }
        let table = routes.into_route_table();
        let target_path = path.to_route_path();
        let mut location = parse_location(target_path.as_ref())
            .ok_or_else(|| NavigationError::UnknownRoute(target_path.into_owned()))?;

        let active = match table.middleware {
            Some(MiddlewareHandler::Sync { matcher, handle }) => {
                let mut redirects = 0usize;
                loop {
                    if !matcher().matches(location.path.as_ref()) {
                        break resolve_location(table, location)?;
                    }
                    let ctx = MiddlewareContext {
                        from: None,
                        to: location.path.clone(),
                        raw_url: location.to_raw_url(),
                        params: try_match_params(table, &location),
                    };
                    match handle(&ctx, cx) {
                        MiddlewareResponse::Next => {
                            break resolve_location(table, location)?;
                        }
                        MiddlewareResponse::Rewrite(next) => {
                            break resolve_rewrite(table, location, next.as_ref())?;
                        }
                        MiddlewareResponse::Redirect(next) => {
                            redirects += 1;
                            if redirects > config.max_redirects {
                                return Err(NavigationError::RedirectLoop(next.to_string()));
                            }
                            location = parse_location(next.as_ref()).ok_or_else(|| {
                                NavigationError::UnknownRoute(next.to_string())
                            })?;
                        }
                        MiddlewareResponse::Cancel(reason) => {
                            return Err(NavigationError::Blocked(
                                reason.map(|text| text.to_string()),
                            ));
                        }
                    }
                }
            }
            Some(MiddlewareHandler::Async { matcher, .. })
                if matcher().matches(location.path.as_ref()) =>
            {
                let empty_view: AnyView = cx.new(|_| Empty).into();
                let active = RouteMatch {
                    target: ResolvedTarget::Pending,
                    params: RouteParams::empty(&location),
                    location: location.clone(),
                };
                return Ok(Self {
                    table,
                    active: active.clone(),
                    active_layouts: &[],
                    layouts: Vec::new(),
                    view: empty_view.clone(),
                    page: empty_view,
                    config,
                    transition: None,
                    transition_id: 1,
                    transition_depth: 0,
                    history: vec![active],
                    history_index: 0,
                    navigation_seq: 1,
                    pending_task: None,
                    loading_timer_task: None,
                    pending_initial_load: Some(PendingInitialLoad::AsyncMiddleware {
                        location,
                        seq: 1,
                    }),
                    is_loading: true,
                    before_leave_check: None,
                    dynamic_title: None,
                    custom_title: None,
                    pending_mounts: Vec::new(),
                });
            }
            _ => resolve_location(table, location)?,
        };

        let options = active.target.options();
        let active_layouts = active.target.active_layouts(options);
        let mut pending_mounts = Vec::new();
        let mut pending_initial_load = None;
        let mut is_loading = false;
        let mut before_leave_check = None;
        let mut dynamic_title = None;

        let page = match active.target {
            ResolvedTarget::Matched(route) => match route.mount {
                PageMount::Sync(mount_fn) => {
                    let mut mounted = mount_fn(&active.params, None, cx);
                    if let Some(on_mount) = mounted.on_mount.take() {
                        pending_mounts.push(on_mount);
                    }
                    before_leave_check = Some(mounted.before_leave);
                    dynamic_title = Some(mounted.dynamic_title);
                    mounted.view
                }
                PageMount::Async(loader_fn) => {
                    is_loading = true;
                    pending_initial_load = Some(PendingInitialLoad::AsyncPage {
                        resolved: active.clone(),
                        loader: loader_fn,
                        seq: 1,
                    });
                    if config.loading_delay.is_zero()
                        && let Some(mount_loading) = route.loading
                    {
                        mount_loading(cx)
                    } else {
                        cx.new(|_| Empty).into()
                    }
                }
            },
            ResolvedTarget::NotFound(not_found) => {
                let mut mounted = (not_found.mount)(&active.params, None, cx);
                if let Some(on_mount) = mounted.on_mount.take() {
                    pending_mounts.push(on_mount);
                }
                before_leave_check = Some(mounted.before_leave);
                dynamic_title = Some(mounted.dynamic_title);
                mounted.view
            }
            ResolvedTarget::Pending => cx.new(|_| Empty).into(),
        };

        let transition_id = 1;
        let transition = (!is_loading && !cx.reduce_motion())
            .then(|| options.effect(&config, true))
            .flatten()
            .map(|effect| {
                Transition::mount(
                    page.clone(),
                    Some(effect),
                    None,
                    NavigationDirection::Forward,
                    Box::new(|_| {}),
                    cx,
                )
            });
        let content = transition
            .clone()
            .map_or_else(|| page.clone(), AnyView::from);
        let (view, mut layouts) = mount_layouts(active_layouts, content, cx);
        let mut layout_mounts: Vec<_> = layouts
            .iter_mut()
            .filter_map(|layout| layout.on_mount.take())
            .collect();
        layout_mounts.extend(pending_mounts);

        Ok(Self {
            table,
            active: active.clone(),
            active_layouts,
            layouts,
            view,
            page,
            config,
            transition,
            transition_id,
            transition_depth: 0,
            history: vec![active],
            history_index: 0,
            navigation_seq: 1,
            pending_task: None,
            loading_timer_task: None,
            pending_initial_load,
            is_loading,
            before_leave_check,
            dynamic_title,
            custom_title: None,
            pending_mounts: layout_mounts,
        })
    }

    fn bind_initial_transition(entity: &Entity<Self>, cx: &mut App) {
        let Some(transition) = entity.read(cx).transition.clone() else {
            return;
        };
        let seq = entity.read(cx).transition_id;
        let weak = entity.downgrade();
        transition.update(cx, |transition, _| {
            transition.set_on_complete(Box::new(move |cx| {
                let _ = weak.update(cx, |manager, cx| {
                    manager.complete_transition(seq, cx);
                });
            }));
        });
    }

    pub fn start_initial_load(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_initial_load.take() else {
            return;
        };
        match pending {
            PendingInitialLoad::AsyncPage {
                resolved,
                loader,
                seq,
            } => {
                self.spawn_async_pipeline(
                    PipelineStage::Guards {
                        resolved,
                        guard_idx: 0,
                    },
                    Vec::new(),
                    0,
                    seq,
                    None,
                    HistoryMode::Reload,
                    NavigationDirection::Forward,
                    None,
                    Some(loader),
                    cx,
                );
            }
            PendingInitialLoad::AsyncMiddleware { location, seq } => {
                self.spawn_async_pipeline(
                    PipelineStage::Middleware { location },
                    Vec::new(),
                    0,
                    seq,
                    None,
                    HistoryMode::Reload,
                    NavigationDirection::Forward,
                    None,
                    None,
                    cx,
                );
            }
        }
    }

    fn complete_transition(&mut self, seq: u64, cx: &mut Context<Self>) {
        if self.transition_id != seq || self.transition.take().is_none() {
            return;
        }
        let plain = self
            .layouts
            .get(self.transition_depth)
            .map_or_else(|| self.page.clone(), |layout| layout.view.clone());
        if let Some(depth) = self.transition_depth.checked_sub(1)
            && let Some(parent_layout) = self.layouts.get(depth)
        {
            (parent_layout.update_child)(plain, cx);
        } else {
            self.view = plain;
        }
        cx.notify();
    }

    pub fn navigate(
        &mut self,
        path: impl IntoRoutePath,
        cx: &mut Context<Self>,
    ) -> Result<(), NavigationError> {
        let target = path.to_route_path();
        self.start_navigation(
            target.as_ref(),
            None,
            HistoryMode::Push,
            NavigationDirection::Forward,
            false,
            cx,
        )
    }

    pub fn force_navigate(
        &mut self,
        path: impl IntoRoutePath,
        cx: &mut Context<Self>,
    ) -> Result<(), NavigationError> {
        let target = path.to_route_path();
        self.start_navigation(
            target.as_ref(),
            None,
            HistoryMode::Push,
            NavigationDirection::Forward,
            true,
            cx,
        )
    }

    pub fn navigate_with<T: 'static>(
        &mut self,
        path: impl IntoRoutePath,
        data: T,
        cx: &mut Context<Self>,
    ) -> Result<(), NavigationError> {
        let target = path.to_route_path();
        self.start_navigation(
            target.as_ref(),
            Some(NavigationData(Box::new(data))),
            HistoryMode::Push,
            NavigationDirection::Forward,
            false,
            cx,
        )
    }

    pub fn replace(
        &mut self,
        path: impl IntoRoutePath,
        cx: &mut Context<Self>,
    ) -> Result<(), NavigationError> {
        let target = path.to_route_path();
        self.start_navigation(
            target.as_ref(),
            None,
            HistoryMode::Replace,
            NavigationDirection::Forward,
            false,
            cx,
        )
    }

    pub fn replace_with<T: 'static>(
        &mut self,
        path: impl IntoRoutePath,
        data: T,
        cx: &mut Context<Self>,
    ) -> Result<(), NavigationError> {
        let target = path.to_route_path();
        self.start_navigation(
            target.as_ref(),
            Some(NavigationData(Box::new(data))),
            HistoryMode::Replace,
            NavigationDirection::Forward,
            false,
            cx,
        )
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let current = self.active.raw_location();
        let _ = self.start_navigation(
            &current,
            None,
            HistoryMode::Reload,
            NavigationDirection::Forward,
            false,
            cx,
        );
    }

    pub fn current_path(&self) -> &str {
        &self.active.location.path
    }

    pub fn params(&self) -> &RouteParams {
        &self.active.params
    }

    pub fn query_string(&self) -> Option<&str> {
        self.active.params.query_string()
    }

    pub fn query(&self, name: &str) -> Option<Cow<'_, str>> {
        self.active.params.query(name)
    }

    pub fn query_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Cow<'a, str>> + 'a {
        self.active.params.query_all(name)
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.active.params.get(name)
    }

    pub fn fragment(&self) -> Option<&str> {
        self.active.params.fragment()
    }

    pub fn is_loading(&self) -> bool {
        self.is_loading
    }

    pub fn is_exact_active(&self, target: impl IntoRoutePath) -> bool {
        let raw = target.to_route_path();
        let Some(parsed) = parse_location(raw.as_ref()) else {
            return false;
        };
        self.active.location.path == parsed.path
    }

    pub fn is_active(&self, target: impl IntoRoutePath) -> bool {
        let raw = target.to_route_path();
        let Some(parsed) = parse_location(raw.as_ref()) else {
            return false;
        };
        let active = self.active.location.path.as_ref();
        let prefix = parsed.path.as_ref();
        if prefix == "/" {
            return active == "/";
        }
        active == prefix
            || active
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    pub fn set_title(&mut self, title: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.custom_title = Some(title.into());
        cx.notify();
    }

    pub fn clear_title(&mut self, cx: &mut Context<Self>) {
        if self.custom_title.take().is_some() {
            cx.notify();
        }
    }

    pub fn current_title(&self, cx: &App) -> Option<SharedString> {
        self.custom_title
            .clone()
            .or_else(|| {
                self.dynamic_title
                    .as_ref()
                    .and_then(|title_fn| title_fn(cx))
            })
            .or_else(|| self.active.target.options().title.map(SharedString::from))
    }

    pub fn can_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        self.history_index
            .checked_sub(1)
            .is_some_and(|index| self.go_to(index, NavigationDirection::Back, cx))
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) -> bool {
        self.go_to(self.history_index + 1, NavigationDirection::Forward, cx)
    }

    fn go_to(
        &mut self,
        index: usize,
        direction: NavigationDirection,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self.history.get(index) else {
            return false;
        };
        let raw = entry.raw_location();
        self.start_navigation(&raw, None, HistoryMode::GoTo(index), direction, false, cx)
            .is_ok()
    }

    fn start_navigation(
        &mut self,
        raw_target: &str,
        data: Option<NavigationData>,
        mode: HistoryMode,
        direction: NavigationDirection,
        bypass_leave: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), NavigationError> {
        let from_path = self.active.location.path.clone();
        let mut target_str = raw_target.to_owned();
        let mut redirects = 0usize;

        if !bypass_leave && let Some(check) = &self.before_leave_check {
            match check(&target_str, cx) {
                GuardDecision::Allow => {}
                GuardDecision::Cancel(reason) => {
                    cx.emit(NavigationEvent::Blocked {
                        from: from_path,
                        to: SharedString::from(target_str),
                        reason: reason.clone(),
                    });
                    return Err(NavigationError::Blocked(
                        reason.map(|text| text.to_string()),
                    ));
                }
                GuardDecision::Redirect(next) => {
                    redirects += 1;
                    if redirects > self.config.max_redirects {
                        cx.emit(NavigationEvent::Blocked {
                            from: from_path,
                            to: next.clone(),
                            reason: Some(SharedString::from("redirect loop")),
                        });
                        return Err(NavigationError::RedirectLoop(next.to_string()));
                    }
                    cx.emit(NavigationEvent::Redirected {
                        from: SharedString::from(target_str),
                        to: next.clone(),
                    });
                    target_str = next.to_string();
                }
            }
        }

        let mut mode = mode;
        let location = parse_location(&target_str)
            .ok_or_else(|| NavigationError::UnknownRoute(target_str.clone()))?;
        if matches!(mode, HistoryMode::Push | HistoryMode::Replace)
            && !self.is_loading
            && self.active.location == location
        {
            if data.is_none() {
                return Ok(());
            }
            mode = HistoryMode::Replace;
        }

        cx.emit(NavigationEvent::WillNavigate {
            from: from_path.clone(),
            to: location.path.clone(),
        });

        self.navigation_seq += 1;
        let seq = self.navigation_seq;
        self.pending_task = None;
        self.loading_timer_task = None;
        self.is_loading = false;
        self.pending_initial_load = None;

        let guards = self.config.guards.clone();
        let mut stage = PipelineStage::Middleware { location };
        let resolved = loop {
            match stage {
                PipelineStage::Middleware { location } => match self.table.middleware {
                    Some(MiddlewareHandler::Sync { matcher, handle })
                        if matcher().matches(location.path.as_ref()) =>
                    {
                        let ctx = MiddlewareContext {
                            from: Some(from_path.clone()),
                            to: location.path.clone(),
                            raw_url: location.to_raw_url(),
                            params: try_match_params(self.table, &location),
                        };
                        match handle(&ctx, cx) {
                            MiddlewareResponse::Next => {
                                let resolved = resolve_location(self.table, location)?;
                                stage = PipelineStage::Guards {
                                    resolved,
                                    guard_idx: 0,
                                };
                            }
                            MiddlewareResponse::Rewrite(next) => {
                                cx.emit(NavigationEvent::Rewritten {
                                    from: location.path.clone(),
                                    to: next.clone(),
                                });
                                let resolved =
                                    resolve_rewrite(self.table, location, next.as_ref())?;
                                stage = PipelineStage::Guards {
                                    resolved,
                                    guard_idx: 0,
                                };
                            }
                            MiddlewareResponse::Redirect(next) => {
                                redirects += 1;
                                if redirects > self.config.max_redirects {
                                    cx.emit(NavigationEvent::Blocked {
                                        from: from_path,
                                        to: next.clone(),
                                        reason: Some(SharedString::from("redirect loop")),
                                    });
                                    return Err(NavigationError::RedirectLoop(next.to_string()));
                                }
                                cx.emit(NavigationEvent::Redirected {
                                    from: location.path,
                                    to: next.clone(),
                                });
                                let next_loc = parse_location(next.as_ref()).ok_or_else(|| {
                                    NavigationError::UnknownRoute(next.to_string())
                                })?;
                                stage = PipelineStage::Middleware { location: next_loc };
                            }
                            MiddlewareResponse::Cancel(reason) => {
                                cx.emit(NavigationEvent::Blocked {
                                    from: from_path,
                                    to: location.path,
                                    reason: reason.clone(),
                                });
                                return Err(NavigationError::Blocked(
                                    reason.map(|text| text.to_string()),
                                ));
                            }
                        }
                    }
                    Some(MiddlewareHandler::Async { matcher, .. })
                        if matcher().matches(location.path.as_ref()) =>
                    {
                        self.spawn_async_pipeline(
                            PipelineStage::Middleware { location },
                            guards,
                            redirects,
                            seq,
                            data,
                            mode,
                            direction,
                            Some(from_path),
                            None,
                            cx,
                        );
                        return Ok(());
                    }
                    _ => {
                        let resolved = resolve_location(self.table, location)?;
                        stage = PipelineStage::Guards {
                            resolved,
                            guard_idx: 0,
                        };
                    }
                },
                PipelineStage::Guards {
                    resolved,
                    mut guard_idx,
                } => {
                    let mut redirected = None;
                    while guard_idx < guards.len() {
                        match &guards[guard_idx] {
                            NavigationGuard::Sync(guard_fn) => {
                                let ctx = GuardContext {
                                    from: Some(from_path.clone()),
                                    to: resolved.location.path.clone(),
                                    params: resolved.params.clone(),
                                };
                                match guard_fn(&ctx, cx) {
                                    GuardDecision::Allow => {
                                        guard_idx += 1;
                                    }
                                    GuardDecision::Cancel(reason) => {
                                        cx.emit(NavigationEvent::Blocked {
                                            from: from_path,
                                            to: resolved.location.path,
                                            reason: reason.clone(),
                                        });
                                        return Err(NavigationError::Blocked(
                                            reason.map(|text| text.to_string()),
                                        ));
                                    }
                                    GuardDecision::Redirect(next) => {
                                        redirects += 1;
                                        if redirects > self.config.max_redirects {
                                            cx.emit(NavigationEvent::Blocked {
                                                from: from_path,
                                                to: next.clone(),
                                                reason: Some(SharedString::from("redirect loop")),
                                            });
                                            return Err(NavigationError::RedirectLoop(
                                                next.to_string(),
                                            ));
                                        }
                                        cx.emit(NavigationEvent::Redirected {
                                            from: resolved.location.path.clone(),
                                            to: next.clone(),
                                        });
                                        let next_loc =
                                            parse_location(next.as_ref()).ok_or_else(|| {
                                                NavigationError::UnknownRoute(next.to_string())
                                            })?;
                                        redirected = Some(next_loc);
                                        break;
                                    }
                                }
                            }
                            NavigationGuard::Async(_) => {
                                self.spawn_async_pipeline(
                                    PipelineStage::Guards {
                                        resolved,
                                        guard_idx,
                                    },
                                    guards,
                                    redirects,
                                    seq,
                                    data,
                                    mode,
                                    direction,
                                    Some(from_path),
                                    None,
                                    cx,
                                );
                                return Ok(());
                            }
                        }
                    }
                    if let Some(next_loc) = redirected {
                        stage = PipelineStage::Middleware { location: next_loc };
                    } else {
                        break resolved;
                    }
                }
            }
        };

        match resolved.target {
            ResolvedTarget::Matched(route) => match route.mount {
                PageMount::Sync(mount_fn) => {
                    let mounted = mount_fn(&resolved.params, data, cx);
                    self.commit_navigation(resolved, mounted, mode, direction, false, cx);
                }
                PageMount::Async(loader_fn) => {
                    self.spawn_async_pipeline(
                        PipelineStage::Guards {
                            resolved,
                            guard_idx: 0,
                        },
                        Vec::new(),
                        redirects,
                        seq,
                        data,
                        mode,
                        direction,
                        Some(from_path),
                        Some(loader_fn),
                        cx,
                    );
                }
            },
            ResolvedTarget::NotFound(not_found) => {
                let mounted = (not_found.mount)(&resolved.params, data, cx);
                self.commit_navigation(resolved, mounted, mode, direction, true, cx);
            }
            ResolvedTarget::Pending => {}
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_async_pipeline(
        &mut self,
        mut stage: PipelineStage,
        guards: Vec<NavigationGuard>,
        mut redirects: usize,
        seq: u64,
        data: Option<NavigationData>,
        mode: HistoryMode,
        direction: NavigationDirection,
        from_path: Option<SharedString>,
        preselected_loader: Option<AsyncPageLoader>,
        cx: &mut Context<Self>,
    ) {
        let table = self.table;
        let max_redirects = self.config.max_redirects;
        let task = cx.spawn(async move |manager, cx| {
            let resolved = if let Some(loader_fn) = preselected_loader {
                let PipelineStage::Guards { resolved, .. } = stage else {
                    return;
                };
                let Ok(()) = manager.update(cx, |this, cx| {
                    this.begin_loading(&resolved, seq, cx);
                }) else {
                    return;
                };
                let load_task = cx.update(|cx| loader_fn(resolved.params.clone(), cx));
                let result = load_task.await;
                let _ = manager.update(cx, |this, cx| {
                    if this.navigation_seq != seq {
                        return;
                    }
                    this.is_loading = false;
                    this.loading_timer_task = None;
                    match result {
                        Ok(factory) => {
                            let mounted = factory(&resolved.params, data, cx);
                            this.commit_navigation(resolved, mounted, mode, direction, false, cx);
                        }
                        Err(message) => {
                            this.handle_load_error(resolved, message, mode, direction, cx);
                        }
                    }
                });
                return;
            } else {
                loop {
                    if !manager
                        .read_with(cx, |this, _| this.navigation_seq == seq)
                        .unwrap_or(false)
                    {
                        return;
                    }
                    match stage {
                        PipelineStage::Middleware { location } => match table.middleware {
                            Some(handler) if handler.matches(location.path.as_ref()) => {
                                let ctx = MiddlewareContext {
                                    from: from_path.clone(),
                                    to: location.path.clone(),
                                    raw_url: location.to_raw_url(),
                                    params: try_match_params(table, &location),
                                };
                                let response = match handler {
                                    MiddlewareHandler::Sync { handle, .. } => {
                                        cx.update(|cx| handle(&ctx, cx))
                                    }
                                    MiddlewareHandler::Async { handle, .. } => {
                                        let mw_task = cx.update(|cx| handle(ctx, cx));
                                        mw_task.await
                                    }
                                };
                                if !manager
                                    .read_with(cx, |this, _| this.navigation_seq == seq)
                                    .unwrap_or(false)
                                {
                                    return;
                                }
                                match response {
                                    MiddlewareResponse::Next => {
                                        match resolve_location(table, location) {
                                            Ok(resolved) => {
                                                stage = PipelineStage::Guards {
                                                    resolved,
                                                    guard_idx: 0,
                                                };
                                            }
                                            Err(_) => {
                                                let _ = manager.update(cx, |this, cx| {
                                                    if this.navigation_seq == seq {
                                                        this.is_loading = false;
                                                        cx.notify();
                                                    }
                                                });
                                                return;
                                            }
                                        }
                                    }
                                    MiddlewareResponse::Rewrite(next) => {
                                        let _ = manager.update(cx, |this, cx| {
                                            if this.navigation_seq == seq {
                                                cx.emit(NavigationEvent::Rewritten {
                                                    from: location.path.clone(),
                                                    to: next.clone(),
                                                });
                                            }
                                        });
                                        match resolve_rewrite(table, location, next.as_ref()) {
                                            Ok(resolved) => {
                                                stage = PipelineStage::Guards {
                                                    resolved,
                                                    guard_idx: 0,
                                                };
                                            }
                                            Err(_) => {
                                                let _ = manager.update(cx, |this, cx| {
                                                    if this.navigation_seq == seq {
                                                        this.is_loading = false;
                                                        cx.notify();
                                                    }
                                                });
                                                return;
                                            }
                                        }
                                    }
                                    MiddlewareResponse::Redirect(next) => {
                                        redirects += 1;
                                        if redirects > max_redirects {
                                            let _ = manager.update(cx, |this, cx| {
                                                if this.navigation_seq != seq {
                                                    return;
                                                }
                                                this.is_loading = false;
                                                cx.emit(NavigationEvent::Blocked {
                                                    from: from_path.clone().unwrap_or_else(|| {
                                                        this.active.location.path.clone()
                                                    }),
                                                    to: next.clone(),
                                                    reason: Some(SharedString::from(
                                                        "redirect loop",
                                                    )),
                                                });
                                                cx.notify();
                                            });
                                            return;
                                        }
                                        let _ = manager.update(cx, |this, cx| {
                                            if this.navigation_seq == seq {
                                                cx.emit(NavigationEvent::Redirected {
                                                    from: location.path.clone(),
                                                    to: next.clone(),
                                                });
                                            }
                                        });
                                        match parse_location(next.as_ref()) {
                                            Some(next_loc) => {
                                                stage = PipelineStage::Middleware {
                                                    location: next_loc,
                                                };
                                            }
                                            None => {
                                                let _ = manager.update(cx, |this, cx| {
                                                    if this.navigation_seq == seq {
                                                        this.is_loading = false;
                                                        cx.notify();
                                                    }
                                                });
                                                return;
                                            }
                                        }
                                    }
                                    MiddlewareResponse::Cancel(reason) => {
                                        let _ = manager.update(cx, |this, cx| {
                                            if this.navigation_seq != seq {
                                                return;
                                            }
                                            this.is_loading = false;
                                            cx.emit(NavigationEvent::Blocked {
                                                from: from_path.clone().unwrap_or_else(|| {
                                                    this.active.location.path.clone()
                                                }),
                                                to: location.path.clone(),
                                                reason,
                                            });
                                            cx.notify();
                                        });
                                        return;
                                    }
                                }
                            }
                            _ => match resolve_location(table, location) {
                                Ok(resolved) => {
                                    stage = PipelineStage::Guards {
                                        resolved,
                                        guard_idx: 0,
                                    };
                                }
                                Err(_) => {
                                    let _ = manager.update(cx, |this, cx| {
                                        if this.navigation_seq == seq {
                                            this.is_loading = false;
                                            cx.notify();
                                        }
                                    });
                                    return;
                                }
                            },
                        },
                        PipelineStage::Guards {
                            resolved,
                            mut guard_idx,
                        } => {
                            let mut redirected = None;
                            while guard_idx < guards.len() {
                                if !manager
                                    .read_with(cx, |this, _| this.navigation_seq == seq)
                                    .unwrap_or(false)
                                {
                                    return;
                                }
                                let ctx = GuardContext {
                                    from: from_path.clone(),
                                    to: resolved.location.path.clone(),
                                    params: resolved.params.clone(),
                                };
                                let decision = match &guards[guard_idx] {
                                    NavigationGuard::Sync(guard_fn) => {
                                        let guard_fn = guard_fn.clone();
                                        cx.update(|cx| guard_fn(&ctx, cx))
                                    }
                                    NavigationGuard::Async(guard_fn) => {
                                        let task = guard_fn(ctx, cx.clone());
                                        task.await
                                    }
                                };
                                if !manager
                                    .read_with(cx, |this, _| this.navigation_seq == seq)
                                    .unwrap_or(false)
                                {
                                    return;
                                }
                                match decision {
                                    GuardDecision::Allow => {
                                        guard_idx += 1;
                                    }
                                    GuardDecision::Cancel(reason) => {
                                        let _ = manager.update(cx, |this, cx| {
                                            if this.navigation_seq != seq {
                                                return;
                                            }
                                            this.is_loading = false;
                                            cx.emit(NavigationEvent::Blocked {
                                                from: from_path.clone().unwrap_or_else(|| {
                                                    this.active.location.path.clone()
                                                }),
                                                to: resolved.location.path.clone(),
                                                reason,
                                            });
                                            cx.notify();
                                        });
                                        return;
                                    }
                                    GuardDecision::Redirect(next) => {
                                        redirects += 1;
                                        if redirects > max_redirects {
                                            let _ = manager.update(cx, |this, cx| {
                                                if this.navigation_seq != seq {
                                                    return;
                                                }
                                                this.is_loading = false;
                                                cx.emit(NavigationEvent::Blocked {
                                                    from: from_path.clone().unwrap_or_else(|| {
                                                        this.active.location.path.clone()
                                                    }),
                                                    to: next.clone(),
                                                    reason: Some(SharedString::from(
                                                        "redirect loop",
                                                    )),
                                                });
                                                cx.notify();
                                            });
                                            return;
                                        }
                                        let _ = manager.update(cx, |this, cx| {
                                            if this.navigation_seq == seq {
                                                cx.emit(NavigationEvent::Redirected {
                                                    from: resolved.location.path.clone(),
                                                    to: next.clone(),
                                                });
                                            }
                                        });
                                        match parse_location(next.as_ref()) {
                                            Some(next_loc) => {
                                                redirected = Some(next_loc);
                                                break;
                                            }
                                            None => {
                                                let _ = manager.update(cx, |this, cx| {
                                                    if this.navigation_seq == seq {
                                                        this.is_loading = false;
                                                        cx.notify();
                                                    }
                                                });
                                                return;
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(next_loc) = redirected {
                                stage = PipelineStage::Middleware { location: next_loc };
                            } else {
                                break resolved;
                            }
                        }
                    }
                }
            };

            let loader_opt = match resolved.target {
                ResolvedTarget::Matched(route) => match route.mount {
                    PageMount::Async(loader_fn) => Some(loader_fn),
                    PageMount::Sync(_) => None,
                },
                ResolvedTarget::NotFound(_) | ResolvedTarget::Pending => None,
            };

            if let Some(loader_fn) = loader_opt {
                let Ok(()) = manager.update(cx, |this, cx| {
                    this.begin_loading(&resolved, seq, cx);
                }) else {
                    return;
                };
                let load_task = cx.update(|cx| loader_fn(resolved.params.clone(), cx));
                let result = load_task.await;
                let _ = manager.update(cx, |this, cx| {
                    if this.navigation_seq != seq {
                        return;
                    }
                    this.is_loading = false;
                    this.loading_timer_task = None;
                    match result {
                        Ok(factory) => {
                            let mounted = factory(&resolved.params, data, cx);
                            this.commit_navigation(resolved, mounted, mode, direction, false, cx);
                        }
                        Err(message) => {
                            this.handle_load_error(resolved, message, mode, direction, cx);
                        }
                    }
                });
            } else {
                let _ = manager.update(cx, |this, cx| {
                    if this.navigation_seq != seq {
                        return;
                    }
                    this.is_loading = false;
                    match resolved.target {
                        ResolvedTarget::Matched(route) => {
                            if let PageMount::Sync(mount_fn) = route.mount {
                                let mounted = mount_fn(&resolved.params, data, cx);
                                this.commit_navigation(
                                    resolved, mounted, mode, direction, false, cx,
                                );
                            }
                        }
                        ResolvedTarget::NotFound(not_found) => {
                            let mounted = (not_found.mount)(&resolved.params, data, cx);
                            this.commit_navigation(resolved, mounted, mode, direction, true, cx);
                        }
                        ResolvedTarget::Pending => {}
                    }
                });
            }
        });
        self.pending_task = Some(task);
    }

    fn begin_loading(&mut self, resolved: &RouteMatch, seq: u64, cx: &mut Context<Self>) {
        if self.navigation_seq != seq {
            return;
        }
        self.is_loading = true;
        cx.emit(NavigationEvent::Loading {
            path: resolved.location.path.clone(),
        });
        let ResolvedTarget::Matched(route) = resolved.target else {
            cx.notify();
            return;
        };
        let Some(mount_loading) = route.loading else {
            cx.notify();
            return;
        };
        let options = resolved.target.options();
        let next_layouts = resolved.target.active_layouts(options);
        if self.config.loading_delay.is_zero() {
            self.mount_loading_slot(next_layouts, mount_loading, cx);
        } else {
            let delay = self.config.loading_delay;
            let timer = cx.background_executor().timer(delay);
            self.loading_timer_task = Some(cx.spawn(async move |manager, cx| {
                timer.await;
                let _ = manager.update(cx, |this, cx| {
                    if this.navigation_seq == seq && this.is_loading {
                        this.mount_loading_slot(next_layouts, mount_loading, cx);
                    }
                });
            }));
            cx.notify();
        }
    }

    fn mount_loading_slot(
        &mut self,
        next_layouts: &'static [Layout],
        mount_loading: fn(&mut App) -> AnyView,
        cx: &mut Context<Self>,
    ) {
        if let Some(transition) = self.transition.take() {
            transition.update(cx, Transition::finish);
        }
        let shared = self
            .active_layouts
            .iter()
            .zip(next_layouts)
            .take_while(|(old, new)| old.id == new.id)
            .count();
        self.layouts.truncate(shared);
        self.active_layouts = &next_layouts[..shared];
        let loading_view = mount_loading(cx);
        if let Some(layout) = self.layouts.last() {
            (layout.update_child)(loading_view.clone(), cx);
        } else {
            self.view = loading_view.clone();
        }
        for layout in &self.layouts[..shared] {
            (layout.notify)(cx);
        }
        self.page = loading_view;
        self.before_leave_check = None;
        self.dynamic_title = None;
        cx.notify();
    }

    fn handle_load_error(
        &mut self,
        resolved: RouteMatch,
        message: String,
        mode: HistoryMode,
        direction: NavigationDirection,
        cx: &mut Context<Self>,
    ) {
        let path = resolved.location.path.clone();
        let msg_shared = SharedString::from(message);
        cx.emit(NavigationEvent::LoadError {
            path: path.clone(),
            message: msg_shared.clone(),
        });
        if let ResolvedTarget::Matched(route) = resolved.target
            && let Some(mount_error) = route.error
        {
            let error_view = mount_error(
                PageError {
                    path,
                    message: msg_shared,
                },
                cx,
            );
            let mounted = MountedPage {
                view: error_view,
                on_mount: None,
                before_leave: Box::new(|_, _| GuardDecision::Allow),
                dynamic_title: Box::new(|_| None),
            };
            self.commit_navigation(resolved, mounted, mode, direction, false, cx);
        } else {
            cx.notify();
        }
    }

    fn commit_navigation(
        &mut self,
        next: RouteMatch,
        mounted: MountedPage,
        mode: HistoryMode,
        direction: NavigationDirection,
        is_not_found: bool,
        cx: &mut Context<Self>,
    ) {
        let from_path = if matches!(self.active.target, ResolvedTarget::Pending) {
            None
        } else {
            Some(self.active.location.path.clone())
        };
        match mode {
            HistoryMode::Push => {
                self.history.truncate(self.history_index + 1);
                self.history.push(next.clone());
                self.history_index += 1;
            }
            HistoryMode::Replace => {
                self.history[self.history_index] = next.clone();
            }
            HistoryMode::GoTo(index) => {
                self.history_index = index;
            }
            HistoryMode::Reload => {
                self.history[self.history_index] = next.clone();
            }
        }
        self.activate_mounted(next, mounted, direction, cx);
        if is_not_found {
            cx.emit(NavigationEvent::NotFound {
                path: self.active.location.path.clone(),
            });
        }
        cx.emit(NavigationEvent::DidNavigate {
            from: from_path,
            to: self.active.location.path.clone(),
        });
    }

    fn activate_mounted(
        &mut self,
        next: RouteMatch,
        mut mounted: MountedPage,
        direction: NavigationDirection,
        cx: &mut Context<Self>,
    ) {
        let options = next.target.options();
        let previous_options = self.active.target.options();
        let next_layouts = next.target.active_layouts(options);
        let shared = self
            .active_layouts
            .iter()
            .zip(next_layouts)
            .take_while(|(old, new)| old.id == new.id)
            .count();
        if let Some(transition) = self.transition.take() {
            transition.update(cx, Transition::finish);
        }
        let outgoing = self
            .layouts
            .get(shared)
            .map_or_else(|| self.page.clone(), |layout| layout.view.clone());
        self.layouts.truncate(shared);
        self.active = next;
        self.active_layouts = next_layouts;
        self.custom_title = None;
        self.before_leave_check = Some(mounted.before_leave);
        self.dynamic_title = Some(mounted.dynamic_title);

        let page = mounted.view;
        let (mut view, mut layouts) = mount_layouts(&next_layouts[shared..], page.clone(), cx);
        for layout in &mut layouts {
            if let Some(on_mount) = layout.on_mount.take() {
                self.pending_mounts.push(on_mount);
            }
        }
        if let Some(on_mount) = mounted.on_mount.take() {
            self.pending_mounts.push(on_mount);
        }

        if !cx.reduce_motion() {
            let opening = options.effect(&self.config, true);
            let closing = previous_options.effect(&self.config, false);
            if opening.is_some() || closing.is_some() {
                self.transition_id += 1;
                self.transition_depth = shared;
                let seq = self.transition_id;
                let weak = cx.entity().downgrade();
                let transition = Transition::mount(
                    view,
                    opening,
                    closing.map(|effect| (outgoing, effect)),
                    direction,
                    Box::new(move |cx| {
                        let _ = weak.update(cx, |manager, cx| {
                            manager.complete_transition(seq, cx);
                        });
                    }),
                    cx,
                );
                view = transition.clone().into();
                self.transition = Some(transition);
            }
        }
        if let Some(layout) = self.layouts.last() {
            (layout.update_child)(view, cx);
        } else {
            self.view = view;
        }
        for layout in &self.layouts[..shared] {
            (layout.notify)(cx);
        }
        self.layouts.extend(layouts);
        self.page = page;
        cx.notify();
    }
}

impl Render for PageManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_initial_load.is_some() {
            self.start_initial_load(cx);
        }
        if self
            .transition
            .as_ref()
            .is_some_and(|transition| transition.read(cx).is_finished())
        {
            self.complete_transition(self.transition_id, cx);
        }
        if !self.pending_mounts.is_empty() {
            let mounts = std::mem::take(&mut self.pending_mounts);
            for mount in mounts {
                mount(window, cx);
            }
        }
        div().size_full().child(self.view.clone())
    }
}

fn try_match_params(table: PageRoutes, location: &ParsedLocation) -> RouteParams {
    if let Some(route) = table
        .routes
        .iter()
        .filter(|route| matches_route(route.path, location.path.as_ref()))
        .max_by(|left, right| route_specificity(left.path).cmp(route_specificity(right.path)))
    {
        RouteParams::new(route.path, location)
    } else {
        RouteParams::empty(location)
    }
}

fn resolve_location(
    table: PageRoutes,
    location: ParsedLocation,
) -> Result<RouteMatch, NavigationError> {
    if let Some(route) = table
        .routes
        .iter()
        .filter(|route| matches_route(route.path, location.path.as_ref()))
        .max_by(|left, right| route_specificity(left.path).cmp(route_specificity(right.path)))
    {
        let params = RouteParams::new(route.path, &location);
        return Ok(RouteMatch {
            target: ResolvedTarget::Matched(route),
            location,
            params,
        });
    }

    if let Some(not_found) = table
        .not_found
        .iter()
        .filter(|candidate| matches_prefix(candidate.prefix, location.path.as_ref()))
        .max_by(|left, right| {
            prefix_specificity(left.prefix).cmp(&prefix_specificity(right.prefix))
        })
    {
        let params = RouteParams::empty(&location);
        return Ok(RouteMatch {
            target: ResolvedTarget::NotFound(not_found),
            location,
            params,
        });
    }

    Err(NavigationError::UnknownRoute(
        location.to_raw_url().to_string(),
    ))
}

fn resolve_rewrite(
    table: PageRoutes,
    visible_location: ParsedLocation,
    rewrite_raw: &str,
) -> Result<RouteMatch, NavigationError> {
    let rewrite_loc = parse_location(rewrite_raw)
        .ok_or_else(|| NavigationError::UnknownRoute(rewrite_raw.to_owned()))?;
    let effective = ParsedLocation {
        path: rewrite_loc.path,
        query: rewrite_loc
            .query
            .or_else(|| visible_location.query.clone()),
        fragment: rewrite_loc
            .fragment
            .or_else(|| visible_location.fragment.clone()),
    };
    let resolved = resolve_location(table, effective)?;
    Ok(RouteMatch {
        target: resolved.target,
        location: visible_location,
        params: resolved.params,
    })
}

fn route_specificity(pattern: &'static str) -> impl Iterator<Item = bool> {
    pattern.split('/').map(|segment| !segment.starts_with(':'))
}

fn prefix_specificity(prefix: &'static str) -> (usize, Vec<bool>) {
    if prefix == "/" {
        return (0, Vec::new());
    }
    let flags: Vec<bool> = prefix
        .trim_start_matches('/')
        .split('/')
        .map(|segment| !segment.starts_with(':'))
        .collect();
    (flags.len(), flags)
}

fn matches_route(pattern: &str, path: &str) -> bool {
    let mut segments = path.split('/');
    pattern.split('/').all(|expected| {
        segments.next().is_some_and(|actual| {
            if expected.starts_with(':') {
                !actual.is_empty()
            } else {
                expected == actual
            }
        })
    }) && segments.next().is_none()
}

fn matches_prefix(prefix: &str, path: &str) -> bool {
    if prefix == "/" {
        return true;
    }
    let mut prefix_segments = prefix.trim_start_matches('/').split('/');
    let mut path_segments = path.trim_start_matches('/').split('/');
    for expected in &mut prefix_segments {
        let Some(actual) = path_segments.next() else {
            return false;
        };
        if expected.starts_with(':') {
            if actual.is_empty() {
                return false;
            }
        } else if expected != actual {
            return false;
        }
    }
    true
}

fn mount_layouts(
    layout_specs: &[Layout],
    mut view: AnyView,
    cx: &mut App,
) -> (AnyView, Vec<MountedLayout>) {
    let mut layouts = Vec::new();
    for layout in layout_specs.iter().rev() {
        let mounted = (layout.mount)(view, cx);
        view = mounted.view.clone();
        layouts.push(mounted);
    }
    layouts.reverse();
    (view, layouts)
}
