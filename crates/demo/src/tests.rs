use crate::{AppRoute, PAGE_ROUTES, ROUTES, pages};
use gpui_pages::{
    ApplicationExt, AsyncMiddleware, AsyncPage, ErrorPage, GuardContext, GuardDecision,
    IntoRoutePath, Layout, Middleware, MiddlewareContext, MiddlewareHandler, MiddlewareMatcher,
    MiddlewareResponse, NavigationData, NavigationError, NavigationEvent, Page, PageAnimation,
    PageError, PageManager, PageMount, PageOptions, PageRoutes, PagesConfig, Route, RouteParams,
    gpui::{
        App, AppContext, Context, IntoElement, Render, SharedString, Task, Window, WindowOptions,
        div,
    },
    load_async_page, mount_error_page, mount_layout, mount_page, mount_simple_page,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

thread_local! {
    static ROOT_MOUNTS: Cell<usize> = const { Cell::new(0) };
    static DASHBOARD_MOUNTS: Cell<usize> = const { Cell::new(0) };
    static REGISTER_MOUNTS: Cell<usize> = const { Cell::new(0) };
    static REGISTER_DATA: RefCell<Vec<RegisterData>> = const { RefCell::new(Vec::new()) };
    static PARAMS_LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static DIRTY_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ASYNC_LOAD_COUNT: Cell<usize> = const { Cell::new(0) };
    static LOADING_MOUNTS: Cell<usize> = const { Cell::new(0) };
    static ERROR_MESSAGES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static WINDOW_MOUNT_CALLS: Cell<usize> = const { Cell::new(0) };
}

const TRACKED_LAYOUTS: &[Layout] = &[
    Layout {
        id: "root",
        is_root: true,
        mount: |child, cx| {
            ROOT_MOUNTS.with(|count| count.set(count.get() + 1));
            mount_layout::<pages::layout::RootLayout>(child, cx)
        },
    },
    Layout {
        id: "dashboard",
        is_root: false,
        mount: |child, cx| {
            DASHBOARD_MOUNTS.with(|count| count.set(count.get() + 1));
            mount_layout::<pages::dashboard::layout::DashboardLayout>(child, cx)
        },
    },
];

#[test]
fn reuses_dashboard_layout_between_sibling_routes() {
    const TEST_ROUTES: &[Route] = &[
        Route::sync(
            "/juanito",
            mount_page::<pages::dashboard::juanito::JuanitoPage>,
            TRACKED_LAYOUTS,
            PageOptions::default,
        ),
        Route::sync(
            "/settings",
            mount_page::<pages::dashboard::settings::SettingsPage>,
            TRACKED_LAYOUTS,
            PageOptions::default,
        ),
        Route::sync(
            "/bare",
            mount_page::<pages::dashboard::settings::SettingsPage>,
            TRACKED_LAYOUTS,
            || PageOptions::default().without_root_layout(),
        ),
        Route::sync(
            "/:id",
            mount_page::<pages::dashboard::_id::DashboardItem>,
            TRACKED_LAYOUTS,
            PageOptions::default,
        ),
    ];
    gpui_platform::headless().use_pages().run_with(|cx| {
        verifies_one_shot_navigation_data(cx);
        ROOT_MOUNTS.with(|count| count.set(0));
        DASHBOARD_MOUNTS.with(|count| count.set(0));
        let manager = PageManager::new(TEST_ROUTES, "/juanito", cx).expect("mount Juanito");
        cx.new(|_| manager).update(cx, |manager, cx| {
            assert!(!manager.can_back());
            assert!(!manager.can_forward());
            manager
                .navigate("/settings", cx)
                .expect("navigate to Settings");
            assert!(manager.can_back());
            assert!(!manager.can_forward());
            assert!(matches!(
                manager.navigate("/missing/extra", cx),
                Err(NavigationError::UnknownRoute(_))
            ));
            assert_eq!(manager.current_path(), "/settings");
            assert!(manager.back(cx));
            assert!(!manager.can_back());
            assert!(manager.can_forward());
            assert_eq!(manager.current_path(), "/juanito");
            assert!(manager.forward(cx));
            assert!(manager.can_back());
            assert!(!manager.can_forward());
            assert_eq!(manager.current_path(), "/settings");
            manager.replace("/juanito", cx).expect("replace Settings");
            assert_eq!(manager.current_path(), "/juanito");
            assert!(manager.back(cx));
            assert!(manager.forward(cx));
            assert_eq!(manager.current_path(), "/juanito");
            assert!(!manager.forward(cx));
            manager
                .navigate("/42/?tab=details&flag#top", cx)
                .expect("open item 42");
            assert_eq!(manager.current_path(), "/42");
            assert_eq!(manager.param("id"), Some("42"));
            assert_eq!(manager.params().parse::<u64>("id"), Some(Ok(42)));
            assert_eq!(manager.query("tab").as_deref(), Some("details"));
            assert_eq!(manager.query("flag").as_deref(), Some(""));
            assert_eq!(manager.query("missing"), None);
            assert_eq!(manager.query_string(), Some("tab=details&flag"));
            assert_eq!(manager.fragment(), Some("top"));
            manager
                .navigate("/42?tab=logs", cx)
                .expect("update query on same path");
            assert_eq!(manager.query("tab").as_deref(), Some("logs"));
            assert!(manager.back(cx));
            assert_eq!(manager.query("tab").as_deref(), Some("details"));
            manager.navigate("/73", cx).expect("open item 73");
            assert_eq!(manager.current_path(), "/73");
            assert_eq!(manager.param("id"), Some("73"));
            assert_eq!(manager.query_string(), None);
            assert!(manager.back(cx));
            assert_eq!(manager.current_path(), "/42");
            assert_eq!(manager.param("id"), Some("42"));
            assert!(manager.forward(cx));
            assert_eq!(manager.param("id"), Some("73"));
            manager.replace("/91", cx).expect("replace item");
            assert_eq!(manager.param("id"), Some("91"));
            manager
                .navigate("/settings", cx)
                .expect("prefer static route");
            assert_eq!(manager.param("id"), None);
        });
        DASHBOARD_MOUNTS.with(|count| assert_eq!(count.get(), 1));
        ROOT_MOUNTS.with(|count| assert_eq!(count.get(), 1));
        let bare = PageManager::new(TEST_ROUTES, "/bare", cx).expect("mount without root");
        ROOT_MOUNTS.with(|count| assert_eq!(count.get(), 1));
        DASHBOARD_MOUNTS.with(|count| assert_eq!(count.get(), 2));
        cx.new(|_| bare).update(cx, |manager, cx| {
            manager.navigate("/settings", cx).expect("restore root");
            assert!(manager.back(cx));
        });
        ROOT_MOUNTS.with(|count| assert_eq!(count.get(), 2));
        DASHBOARD_MOUNTS.with(|count| assert_eq!(count.get(), 4));
        let manager = PageManager::new(PAGE_ROUTES, "/", cx).expect("mount the generated index");
        cx.new(|_| manager).update(cx, |manager, cx| {
            assert_eq!(manager.current_title(cx).as_deref(), Some("Home"));
            manager
                .navigate(AppRoute::Profile, cx)
                .expect("start opening Profile");
            assert_eq!(manager.current_title(cx).as_deref(), Some("Profile"));
            manager
                .navigate(AppRoute::DashboardSettings, cx)
                .expect("interrupt the Profile transition");
            assert_eq!(manager.current_path(), "/dashboard/settings");
            assert_eq!(manager.current_title(cx), None);
            assert!(manager.back(cx));
            assert_eq!(manager.current_title(cx).as_deref(), Some("Profile"));
        });
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[derive(Debug, PartialEq, Eq)]
struct RegisterData {
    email: String,
    password: String,
}

struct RegisterPage;

impl Page for RegisterPage {
    fn new(_: &mut Context<Self>) -> Self {
        REGISTER_MOUNTS.with(|count| count.set(count.get() + 1));
        Self
    }

    fn on_navigate(&mut self, data: NavigationData, _: &mut Context<Self>) {
        if let Some(data) = data.take::<RegisterData>() {
            REGISTER_DATA.with_borrow_mut(|received| received.push(data));
        }
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for RegisterPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Page::render(self, window, cx)
    }
}

fn verifies_one_shot_navigation_data(cx: &mut App) {
    const TEST_ROUTES: &[Route] = &[
        Route::sync(
            "/",
            mount_page::<pages::HomePage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/register",
            mount_page::<RegisterPage>,
            &[],
            PageOptions::default,
        ),
    ];
    let data = || RegisterData {
        email: "demo@example.test".into(),
        password: "example-only".into(),
    };
    REGISTER_MOUNTS.with(|count| count.set(0));
    REGISTER_DATA.with_borrow_mut(Vec::clear);
    let manager = PageManager::new(TEST_ROUTES, "/", cx).expect("mount Home");
    cx.new(|_| manager).update(cx, |manager, cx| {
        assert!(matches!(
            manager.navigate_with("/missing", data(), cx),
            Err(NavigationError::UnknownRoute(_))
        ));
        manager
            .navigate_with("/register", data(), cx)
            .expect("deliver payload");
        assert_eq!(manager.current_path(), "/register");
        manager
            .navigate_with("/register", data(), cx)
            .expect("deliver a fresh payload");
        assert!(manager.back(cx));
        assert_eq!(manager.current_path(), "/");
        assert!(manager.forward(cx));
        assert_eq!(manager.current_path(), "/register");
    });
    REGISTER_MOUNTS.with(|count| assert_eq!(count.get(), 3));
    REGISTER_DATA.with_borrow(|received| assert_eq!(received.as_slice(), [data(), data()]));
}

#[test]
fn compiles_page_modules_and_inherits_layouts() {
    let _ = pages::dashboard::juanito::JuanitoPage;
    let routes: Vec<_> = ROUTES
        .iter()
        .map(|route| (route.path, route.page, route.layouts))
        .collect();
    let root = &["pages::layout"][..];
    let dashboard = &["pages::layout", "pages::dashboard::layout"][..];
    assert_eq!(
        routes,
        [
            ("/", "pages", root),
            ("/dashboard", "pages::dashboard", dashboard),
            ("/dashboard/:id", "pages::dashboard::_id", dashboard),
            ("/dashboard/juanito", "pages::dashboard::juanito", dashboard),
            (
                "/dashboard/settings",
                "pages::dashboard::settings",
                dashboard
            ),
            ("/profile", "pages::profile", root),
            (
                "/user-profile/:id",
                "pages::user_profile::_id",
                root
            ),
        ]
    );
}

#[test]
fn app_route_round_trip_and_precedence() {
    assert_eq!(AppRoute::Index.to_path(), "/");
    assert_eq!(AppRoute::DashboardSettings.to_path(), "/dashboard/settings");
    let encoded = AppRoute::UserProfileId {
        id: "juan perez".into(),
    };
    assert_eq!(encoded.to_path(), "/user-profile/juan%20perez");
    assert_eq!(
        encoded.with_query("tab=overview"),
        "/user-profile/juan%20perez?tab=overview"
    );
    assert_eq!(
        AppRoute::from_path("/user-profile/juan%20perez/?tab=1#bio"),
        Some(encoded)
    );
    assert_eq!(
        AppRoute::from_path("/dashboard/settings"),
        Some(AppRoute::DashboardSettings)
    );
    assert_eq!(
        AppRoute::from_path("/dashboard/42"),
        Some(AppRoute::DashboardId { id: "42".into() })
    );
    assert_eq!(AppRoute::from_path("/unknown/path"), None);
    let path: std::borrow::Cow<'_, str> = AppRoute::Profile.to_route_path();
    assert_eq!(path.as_ref(), "/profile");
}

struct ParamsProbePage;

impl Page for ParamsProbePage {
    fn new(_: &mut Context<Self>) -> Self {
        Self
    }

    fn on_params(&mut self, params: &RouteParams, _: &mut Context<Self>) {
        PARAMS_LOG.with_borrow_mut(|log| {
            log.push(format!(
                "{}:{}",
                params.path(),
                params.get("id").unwrap_or("none")
            ));
        });
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for ParamsProbePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Page::render(self, window, cx)
    }
}

#[test]
fn on_params_receives_incoming_params_without_stale_state() {
    const TEST_ROUTES: &[Route] = &[Route::sync(
        "/items/:id",
        mount_page::<ParamsProbePage>,
        &[],
        PageOptions::default,
    )];
    PARAMS_LOG.with_borrow_mut(Vec::clear);
    gpui_platform::headless().use_pages().run_with(|cx| {
        let manager = PageManager::new(TEST_ROUTES, "/items/10", cx).expect("mount 10");
        cx.new(|_| manager).update(cx, |manager, cx| {
            manager.navigate("/items/25", cx).expect("navigate 25");
            assert!(manager.back(cx));
        });
        PARAMS_LOG.with_borrow(|log| {
            assert_eq!(
                log.as_slice(),
                ["/items/10:10", "/items/25:25", "/items/10:10"]
            );
        });
        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn emits_navigation_events_and_supports_not_found_titles_and_active_matching() {
    gpui_platform::headless().use_pages().run_with(|cx| {
        let events: Rc<RefCell<Vec<NavigationEvent>>> = Rc::default();
        let manager = PageManager::new(PAGE_ROUTES, "/", cx).expect("mount Home");
        let entity = cx.new(|_| manager);
        let events_clone = events.clone();
        let _sub = cx.subscribe(&entity, move |_, event, _| {
            events_clone.borrow_mut().push(event.clone());
        });

        entity.update(cx, |manager, cx| {
            assert!(manager.is_exact_active("/"));
            assert!(manager.is_active("/"));
            assert!(!manager.is_active("/dashboard"));

            manager
                .navigate(AppRoute::DashboardId { id: "42".into() }, cx)
                .expect("navigate item 42");
            assert!(manager.is_active("/dashboard"));
            assert!(!manager.is_exact_active("/dashboard"));
            assert!(manager.is_exact_active("/dashboard/42"));
            assert!(!manager.is_active("/dash"));
            assert_eq!(manager.current_title(cx).as_deref(), Some("Item 42"));

            manager.set_title("Custom Title", cx);
            assert_eq!(manager.current_title(cx).as_deref(), Some("Custom Title"));
            manager.clear_title(cx);
            assert_eq!(manager.current_title(cx).as_deref(), Some("Item 42"));

            manager
                .navigate("/missing-route", cx)
                .expect("not_found.rs handles unknown route");
            assert_eq!(manager.current_path(), "/missing-route");
            assert_eq!(manager.current_title(cx).as_deref(), Some("Not Found"));
        });

        let recorded = events.borrow();
        assert!(recorded.iter().any(|e| matches!(
            e,
            NavigationEvent::NotFound { path } if path.as_ref() == "/missing-route"
        )));
        assert!(recorded.iter().any(|e| matches!(
            e,
            NavigationEvent::DidNavigate { to, .. } if to.as_ref() == "/dashboard/42"
        )));

        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

struct DirtyPage;

impl Page for DirtyPage {
    fn new(_: &mut Context<Self>) -> Self {
        Self
    }

    fn before_leave(&mut self, _: &str, _: &mut Context<Self>) -> GuardDecision {
        if DIRTY_ACTIVE.with(Cell::get) {
            GuardDecision::cancel_with_reason("unsaved changes")
        } else {
            GuardDecision::Allow
        }
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for DirtyPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Page::render(self, window, cx)
    }
}

#[test]
fn sync_guards_redirect_loops_and_before_leave() {
    const TEST_ROUTES: &[Route] = &[
        Route::sync("/", mount_page::<pages::HomePage>, &[], PageOptions::default),
        Route::sync("/dirty", mount_page::<DirtyPage>, &[], PageOptions::default),
        Route::sync(
            "/protected",
            mount_page::<pages::profile::ProfilePage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/login",
            mount_page::<pages::dashboard::settings::SettingsPage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/loop-a",
            mount_page::<pages::HomePage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/loop-b",
            mount_page::<pages::HomePage>,
            &[],
            PageOptions::default,
        ),
    ];
    gpui_platform::headless().use_pages().run_with(|cx| {
        let config = PagesConfig::new()
            .max_redirects(3)
            .guard(|ctx: &GuardContext, _| match ctx.to.as_ref() {
                "/protected" => GuardDecision::redirect("/login"),
                "/loop-a" => GuardDecision::redirect("/loop-b"),
                "/loop-b" => GuardDecision::redirect("/loop-a"),
                "/forbidden" => GuardDecision::cancel_with_reason("denied"),
                _ => GuardDecision::Allow,
            });
        let manager = PageManager::with_config(TEST_ROUTES, "/", config, cx).expect("mount");
        cx.new(|_| manager).update(cx, |manager, cx| {
            manager
                .navigate("/protected", cx)
                .expect("redirect to login");
            assert_eq!(manager.current_path(), "/login");

            assert!(matches!(
                manager.navigate("/loop-a", cx),
                Err(NavigationError::RedirectLoop(_))
            ));
            assert_eq!(manager.current_path(), "/login");

            DIRTY_ACTIVE.with(|d| d.set(true));
            manager.navigate("/dirty", cx).expect("enter dirty");
            assert!(matches!(
                manager.navigate("/", cx),
                Err(NavigationError::Blocked(Some(reason))) if reason == "unsaved changes"
            ));
            assert!(!manager.back(cx));
            assert_eq!(manager.current_path(), "/dirty");

            manager
                .force_navigate("/", cx)
                .expect("force_navigate bypasses before_leave");
            assert_eq!(manager.current_path(), "/");
            DIRTY_ACTIVE.with(|d| d.set(false));
        });

        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

struct TestLoadingPage;

impl Page for TestLoadingPage {
    fn new(_: &mut Context<Self>) -> Self {
        LOADING_MOUNTS.with(|c| c.set(c.get() + 1));
        Self
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for TestLoadingPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Page::render(self, window, cx)
    }
}

struct TestErrorPage;

impl ErrorPage for TestErrorPage {
    fn new(error: PageError, _: &mut Context<Self>) -> Self {
        ERROR_MESSAGES.with_borrow_mut(|msgs| msgs.push(error.message.to_string()));
        Self
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for TestErrorPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ErrorPage::render(self, window, cx)
    }
}

struct TestAsyncPage {
    value: String,
}

impl AsyncPage for TestAsyncPage {
    type Data = String;
    type Error = String;

    fn load(params: RouteParams, cx: &mut App) -> Task<Result<Self::Data, Self::Error>> {
        let id = params.get("id").unwrap_or_default().to_owned();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            let count = ASYNC_LOAD_COUNT.with(|c| {
                let next = c.get() + 1;
                c.set(next);
                next
            });
            if id == "fail" && count == 1 {
                return Err("boom".to_owned());
            }
            Ok(format!("loaded:{id}:{count}"))
        })
    }

    fn new(data: Self::Data, _: &mut Context<Self>) -> Self {
        Self { value: data }
    }

    fn title(&self, _: &App) -> Option<SharedString> {
        Some(self.value.clone().into())
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for TestAsyncPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        AsyncPage::render(self, window, cx)
    }
}

#[test]
fn async_guards_loaders_error_reload_and_cancellation() {
    const TEST_ROUTES: &[Route] = &[
        Route::sync("/", mount_page::<pages::HomePage>, &[], PageOptions::default),
        Route {
            path: "/async/:id",
            mount: PageMount::Async(load_async_page::<TestAsyncPage>),
            layouts: &[],
            options: <TestAsyncPage as AsyncPage>::options,
            loading: Some(mount_simple_page::<TestLoadingPage>),
            error: Some(mount_error_page::<TestErrorPage>),
        },
        Route::sync(
            "/sync-dest",
            mount_page::<pages::dashboard::settings::SettingsPage>,
            &[],
            PageOptions::default,
        ),
    ];

    ASYNC_LOAD_COUNT.with(|c| c.set(0));
    LOADING_MOUNTS.with(|c| c.set(0));
    ERROR_MESSAGES.with_borrow_mut(Vec::clear);

    gpui_platform::headless().use_pages().run_with(|cx| {
        let config = PagesConfig::new().async_guard(|ctx, cx| {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(5))
                    .await;
                if ctx.to.as_ref() == "/async/blocked" {
                    GuardDecision::cancel_with_reason("async denied")
                } else {
                    GuardDecision::Allow
                }
            })
        });
        let manager = PageManager::with_config(TEST_ROUTES, "/", config, cx).expect("mount");
        let entity = cx.new(|_| manager);

        cx.spawn(async move |cx| {
            // 1. Blocked by async guard
            let _ = entity.update(cx, |manager, cx| manager.navigate("/async/blocked", cx));
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            let current = entity.read_with(cx, |m, _| m.current_path().to_owned());
            assert_eq!(current, "/");

            // 2. Async error + reload retry
            let _ = entity.update(cx, |manager, cx| manager.navigate("/async/fail", cx));
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            ERROR_MESSAGES.with_borrow(|msgs| assert_eq!(msgs.as_slice(), ["boom"]));
            entity.update(cx, |manager, cx| manager.reload(cx));
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let title = entity.read_with(cx, |m, cx| m.current_title(cx));
            assert_eq!(title.as_deref(), Some("loaded:fail:2"));

            // 3. Cancellation when navigating away mid-load
            let _ = entity.update(cx, |manager, cx| manager.navigate("/async/slow", cx));
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
            let _ = entity.update(cx, |manager, cx| manager.navigate("/sync-dest", cx));
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let current = entity.read_with(cx, |m, _| m.current_path().to_owned());
            assert_eq!(current, "/sync-dest");
            LOADING_MOUNTS.with(|c| assert!(c.get() >= 2));

            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

struct MountHookPage;

impl Page for MountHookPage {
    fn new(_: &mut Context<Self>) -> Self {
        Self
    }

    fn on_mount(&mut self, _: &mut Window, _: &mut Context<Self>) {
        WINDOW_MOUNT_CALLS.with(|c| c.set(c.get() + 1));
    }

    fn options() -> PageOptions {
        PageOptions::default()
            .title("Mounted")
            .on_open(PageAnimation::SlideFade)
            .duration(Duration::from_millis(15))
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Render for MountHookPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Page::render(self, window, cx)
    }
}

#[test]
fn window_attach_resets_title_runs_on_mount_and_unmounts_transition() {
    const TEST_ROUTES: &[Route] = &[
        Route::sync("/", mount_page::<MountHookPage>, &[], MountHookPage::options),
        Route::sync(
            "/untitled",
            mount_page::<pages::dashboard::settings::SettingsPage>,
            &[],
            PageOptions::default,
        ),
    ];
    WINDOW_MOUNT_CALLS.with(|c| c.set(0));

    gpui_platform::headless().use_pages().run_with(|cx| {
        let mut window_options = WindowOptions::default();
        window_options.titlebar.get_or_insert_default().title = Some("Base Title".into());
        let manager = PageManager::new(TEST_ROUTES, "/", cx).expect("mount");
        let manager = cx.new(|_| manager);
        let manager_for_window = manager.clone();
        let open_task = cx.open_window(window_options, move |window, cx| {
            window.set_window_title("Base Title");
            PageManager::attach(&manager_for_window, window, cx);
            manager_for_window
        });

        cx.spawn(async move |cx| {
            let window_handle = open_task.await.expect("open headless window");
            // Render once so on_mount drains and transition completes after 15ms
            let _ = window_handle.update(cx, |_, window, cx| {
                window.refresh();
                let _ = cx;
            });
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            let title = window_handle
                .update(cx, |_, window, _| window.window_title())
                .expect("read title");
            assert_eq!(title, "Mounted");

            // Navigate to untitled page and verify title resets to "Base Title"
            let _ = manager.update(cx, |m, cx| m.navigate("/untitled", cx));
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
            let title = window_handle
                .update(cx, |_, window, _| window.window_title())
                .expect("read reset title");
            assert_eq!(title, "Base Title");

            // Navigate back to MountHookPage (direction::Back) and verify on_mount increments
            let _ = manager.update(cx, |m, cx| m.back(cx));
            let _ = window_handle.update(cx, |_, window, _| window.refresh());
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            WINDOW_MOUNT_CALLS.with(|c| assert!(c.get() >= 1));

            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn auto_discovered_middleware_redirects_rewrites_and_cancels() {
    assert!(PAGE_ROUTES.middleware.is_some());
    gpui_platform::headless().use_pages().run_with(|cx| {
        let manager = PageManager::new(PAGE_ROUTES, "/", cx).expect("mount");
        let entity = cx.new(|_| manager);
        let events: Rc<RefCell<Vec<NavigationEvent>>> = Rc::default();
        let events_sub = events.clone();
        let _sub = entity.update(cx, |_, cx| {
            cx.subscribe(&entity, move |_, _, event, _| {
                events_sub.borrow_mut().push(event.clone());
            })
        });

        entity.update(cx, |manager, cx| {
            manager
                .navigate("/old-dashboard", cx)
                .expect("redirect from unmatched route");
            assert_eq!(manager.current_path(), "/dashboard");

            manager
                .navigate("/about-alias", cx)
                .expect("rewrite to /profile");
            assert_eq!(manager.current_path(), "/about-alias");
            assert!(manager.is_exact_active("/about-alias"));
            assert!(!manager.is_exact_active("/profile"));
            assert_eq!(
                manager.current_title(cx).as_deref(),
                Some("Profile")
            );

            assert!(matches!(
                manager.navigate("/legacy/v1", cx),
                Err(NavigationError::Blocked(Some(reason))) if reason == "legacy route disabled"
            ));
            assert_eq!(manager.current_path(), "/about-alias");

            manager
                .navigate("/dashboard/settings", cx)
                .expect("unmatched route bypasses middleware");
            assert_eq!(manager.current_path(), "/dashboard/settings");
        });

        let logged = events.borrow();
        assert!(logged.iter().any(|event| matches!(
            event,
            NavigationEvent::Redirected { from, to }
                if from.as_ref() == "/old-dashboard" && to.as_ref() == "/dashboard"
        )));
        assert!(logged.iter().any(|event| matches!(
            event,
            NavigationEvent::Rewritten { from, to }
                if from.as_ref() == "/about-alias" && to.as_ref() == "/profile"
        )));
        assert!(logged.iter().any(|event| matches!(
            event,
            NavigationEvent::Blocked { to, reason, .. }
                if to.as_ref() == "/legacy/v1" && reason.as_deref() == Some("legacy route disabled")
        )));

        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn initial_route_sync_middleware_redirect_rewrite_cancel_and_loop() {
    struct InitialSyncMiddleware;

    impl Middleware for InitialSyncMiddleware {
        fn matcher() -> MiddlewareMatcher {
            MiddlewareMatcher::only(&["/", "/alias", "/blocked", "/loop-a", "/loop-b"])
        }

        fn handle(ctx: &MiddlewareContext, _cx: &mut App) -> MiddlewareResponse {
            assert!(ctx.is_initial());
            match ctx.path() {
                "/" => MiddlewareResponse::redirect("/dashboard"),
                "/alias" => MiddlewareResponse::rewrite("/dashboard/42"),
                "/blocked" => MiddlewareResponse::cancel_with_reason("nope"),
                "/loop-a" => MiddlewareResponse::redirect("/loop-b"),
                "/loop-b" => MiddlewareResponse::redirect("/loop-a"),
                _ => MiddlewareResponse::next(),
            }
        }
    }

    const TEST_ROUTES: &[Route] = &[
        Route::sync("/", mount_page::<pages::HomePage>, &[], PageOptions::default),
        Route::sync(
            "/dashboard",
            mount_page::<pages::dashboard::DashboardPage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/dashboard/:id",
            mount_page::<pages::dashboard::_id::DashboardItem>,
            &[],
            PageOptions::default,
        ),
    ];

    let routes = PageRoutes {
        routes: TEST_ROUTES,
        not_found: &[],
        middleware: Some(MiddlewareHandler::sync::<InitialSyncMiddleware>()),
    };

    gpui_platform::headless().use_pages().run_with(move |cx| {
        let redirected = PageManager::new(routes, "/", cx).expect("initial redirect");
        assert_eq!(redirected.current_path(), "/dashboard");

        let rewritten =
            PageManager::new(routes, "/alias?foo=bar", cx).expect("initial rewrite");
        assert_eq!(rewritten.current_path(), "/alias");
        assert_eq!(rewritten.param("id"), Some("42"));
        assert_eq!(rewritten.query("foo").as_deref(), Some("bar"));

        assert!(matches!(
            PageManager::new(routes, "/blocked", cx),
            Err(NavigationError::Blocked(Some(reason))) if reason == "nope"
        ));

        assert!(matches!(
            PageManager::new(routes, "/loop-a", cx),
            Err(NavigationError::RedirectLoop(_))
        ));

        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn async_middleware_initial_load_navigation_cancellation_and_async_page() {
    struct TestAsyncMiddleware;

    impl AsyncMiddleware for TestAsyncMiddleware {
        fn matcher() -> MiddlewareMatcher {
            MiddlewareMatcher::only(&["/start", "/slow", "/fast", "/to-async", "/deny"])
        }

        fn handle(ctx: MiddlewareContext, cx: &mut App) -> Task<MiddlewareResponse> {
            cx.spawn(async move |cx| {
                let delay = match ctx.path() {
                    "/slow" => 60,
                    "/fast" => 5,
                    _ => 10,
                };
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                match ctx.path() {
                    "/start" => MiddlewareResponse::redirect("/dashboard"),
                    "/to-async" => MiddlewareResponse::rewrite("/async/77"),
                    "/deny" => MiddlewareResponse::cancel_with_reason("async denied"),
                    _ => MiddlewareResponse::next(),
                }
            })
        }
    }

    const TEST_ROUTES: &[Route] = &[
        Route::sync(
            "/dashboard",
            mount_page::<pages::dashboard::DashboardPage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/slow",
            mount_page::<pages::dashboard::settings::SettingsPage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/fast",
            mount_page::<pages::profile::ProfilePage>,
            &[],
            PageOptions::default,
        ),
        Route {
            path: "/async/:id",
            mount: PageMount::Async(load_async_page::<TestAsyncPage>),
            layouts: &[],
            options: <TestAsyncPage as AsyncPage>::options,
            loading: Some(mount_simple_page::<TestLoadingPage>),
            error: Some(mount_error_page::<TestErrorPage>),
        },
    ];

    let routes = PageRoutes {
        routes: TEST_ROUTES,
        not_found: &[],
        middleware: Some(MiddlewareHandler::async_handler::<TestAsyncMiddleware>()),
    };

    ASYNC_LOAD_COUNT.with(|c| c.set(0));
    LOADING_MOUNTS.with(|c| c.set(0));

    gpui_platform::headless().use_pages().run_with(move |cx| {
        let manager = PageManager::new(routes, "/start", cx).expect("initial async mw");
        assert!(manager.is_loading());
        let entity = cx.new(|_| manager);
        let events: Rc<RefCell<Vec<NavigationEvent>>> = Rc::default();
        let events_sub = events.clone();
        let sub = entity.update(cx, |_, cx| {
            cx.subscribe(&entity, move |_, _, event, _| {
                events_sub.borrow_mut().push(event.clone());
            })
        });
        entity.update(cx, |manager, cx| manager.start_initial_load(cx));

        cx.spawn(async move |cx| {
            let _keep_sub = sub;
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            entity.read_with(cx, |manager, _| {
                assert!(!manager.is_loading());
                assert_eq!(manager.current_path(), "/dashboard");
            });
            assert!(events.borrow().iter().any(|event| matches!(
                event,
                NavigationEvent::DidNavigate { from: None, to }
                    if to.as_ref() == "/dashboard"
            )));

            // Supersede slow async middleware with fast navigation
            entity.update(cx, |manager, cx| {
                manager.navigate("/slow", cx).expect("start slow");
                manager.navigate("/fast", cx).expect("supersede with fast");
            });
            cx.background_executor()
                .timer(Duration::from_millis(90))
                .await;
            entity.read_with(cx, |manager, _| {
                assert_eq!(manager.current_path(), "/fast");
            });

            // Async middleware rewrite into an AsyncPage
            entity.update(cx, |manager, cx| {
                manager.navigate("/to-async", cx).expect("navigate to async");
            });
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            entity.read_with(cx, |manager, cx| {
                assert!(!manager.is_loading());
                assert_eq!(manager.current_path(), "/to-async");
                assert_eq!(manager.param("id"), Some("77"));
                assert_eq!(
                    manager.current_title(cx).as_deref(),
                    Some("loaded:77:1")
                );
            });

            // Async middleware cancel clears loading state and emits Blocked
            entity.update(cx, |manager, cx| {
                manager.navigate("/deny", cx).expect("start deny");
            });
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            entity.read_with(cx, |manager, _| {
                assert!(!manager.is_loading());
                assert_eq!(manager.current_path(), "/to-async");
            });
            assert!(events.borrow().iter().any(|event| matches!(
                event,
                NavigationEvent::Blocked { to, reason, .. }
                    if to.as_ref() == "/deny" && reason.as_deref() == Some("async denied")
            )));

            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

#[test]
fn middleware_runs_before_guards_and_shares_redirect_limit() {
    thread_local! {
        static TRACE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    struct OrderMiddleware;

    impl Middleware for OrderMiddleware {
        fn handle(ctx: &MiddlewareContext, _cx: &mut App) -> MiddlewareResponse {
            if ctx.is_initial() {
                return MiddlewareResponse::next();
            }
            TRACE.with_borrow_mut(|log| log.push("middleware"));
            match ctx.path() {
                "/mw-loop" => MiddlewareResponse::redirect("/guard-loop"),
                _ => MiddlewareResponse::next(),
            }
        }
    }

    const TEST_ROUTES: &[Route] = &[
        Route::sync("/", mount_page::<pages::HomePage>, &[], PageOptions::default),
        Route::sync(
            "/target",
            mount_page::<pages::dashboard::DashboardPage>,
            &[],
            PageOptions::default,
        ),
        Route::sync(
            "/guard-loop",
            mount_page::<pages::dashboard::settings::SettingsPage>,
            &[],
            PageOptions::default,
        ),
    ];

    let routes = PageRoutes {
        routes: TEST_ROUTES,
        not_found: &[],
        middleware: Some(MiddlewareHandler::sync::<OrderMiddleware>()),
    };

    TRACE.with_borrow_mut(Vec::clear);

    gpui_platform::headless().use_pages().run_with(move |cx| {
        let config = PagesConfig::new()
            .max_redirects(4)
            .guard(|ctx: &GuardContext, _| {
                TRACE.with_borrow_mut(|log| log.push("guard"));
                if ctx.to.as_ref() == "/guard-loop" {
                    GuardDecision::redirect("/mw-loop")
                } else {
                    GuardDecision::Allow
                }
            });
        let manager = PageManager::with_config(routes, "/", config, cx).expect("mount");
        cx.new(|_| manager).update(cx, |manager, cx| {
            manager.navigate("/target", cx).expect("navigate");
            TRACE.with_borrow(|log| assert_eq!(log.as_slice(), ["middleware", "guard"]));

            assert!(matches!(
                manager.navigate("/mw-loop", cx),
                Err(NavigationError::RedirectLoop(_))
            ));
            assert_eq!(manager.current_path(), "/target");
        });

        cx.spawn(async move |cx| {
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
