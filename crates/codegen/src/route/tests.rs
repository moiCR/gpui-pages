use super::{DiscoveryError, RouteNode};
use crate::{GenerateError, generate};
use std::{
    fs, io,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

#[test]
fn discovers_dynamic_directories_and_inherits_their_layouts()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let page = fixture.add("users/_id/posts/_post/mod.rs")?;
    let layout = fixture.add("users/_id/layout.rs")?;
    let root = RouteNode::discover(&fixture.0)?;
    let table = root.route_table();
    assert_eq!(table.len(), 1);
    assert_eq!(table[0].page.path, "/users/:id/posts/:post");
    assert_eq!(table[0].page.source, page);
    assert_eq!(table[0].layouts[0].source, layout);
    Ok(())
}

#[test]
fn reports_ambiguous_and_repeated_parameters() -> Result<(), Box<dyn std::error::Error>> {
    let ambiguous = Fixture::new()?;
    let first = ambiguous.add("users/_id/mod.rs")?;
    let second = ambiguous.add("users/_name/mod.rs")?;
    assert!(matches!(RouteNode::discover(&ambiguous.0),
        Err(DiscoveryError::AmbiguousParameters { first: left, second: right })
            if Some(left.as_path()) == first.parent() && Some(right.as_path()) == second.parent()));

    let repeated = Fixture::new()?;
    let page = repeated.add("users/_id/posts/_id/mod.rs")?;
    assert!(matches!(RouteNode::discover(&repeated.0),
        Err(DiscoveryError::RepeatedParameter { path, parameter })
            if Some(path.as_path()) == page.parent() && parameter == "id"));
    Ok(())
}

#[test]
fn generates_reproducible_rust() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.add("mod.rs")?,
        "pub struct Home; impl gpui_pages::Page for Home {}",
    )?;
    fs::write(
        fixture.add("type/mod.rs")?,
        "pub(crate) struct ArbitraryName; impl Page for ArbitraryName {}",
    )?;
    let generated = generate(&fixture.0)?;
    assert_eq!(generated, generate(&fixture.0)?);
    assert!(generated.contains("pub mod r#type {"));
    assert!(generated.contains("r#pages::r#type::ArbitraryName"));
    Ok(())
}

#[test]
fn rejects_missing_ambiguous_and_unsupported_page_implementations()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let page = fixture.add("mod.rs")?;
    for (source, message) in [
        ("pub struct Home;", "expected one top-level"),
        (
            "pub struct A; pub struct B; impl Page for A {} impl Page for B {}",
            "multiple",
        ),
        ("struct Home; impl Page for Home {}", "non-generic pub"),
        (
            "pub struct Home<T>(T); impl<T> Page for Home<T> {}",
            "non-generic pub",
        ),
    ] {
        fs::write(&page, source)?;
        assert!(
            matches!(generate(&fixture.0), Err(GenerateError::InvalidComponent { path, reason })
            if path == page && reason.contains(message))
        );
    }
    Ok(())
}

#[test]
fn rejects_index_module_collisions() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let index = fixture.add("mod.rs")?;
    fixture.add("__gpui_pages_index/mod.rs")?;
    assert!(
        matches!(generate(&fixture.0), Err(GenerateError::IndexCollision(path)) if path == index)
    );
    Ok(())
}

#[test]
fn rejects_collisions_between_page_types_and_child_modules()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let page = fixture.add("mod.rs")?;
    fs::write(&page, "pub struct Dashboard; impl Page for Dashboard {}")?;
    fixture.add("Dashboard/mod.rs")?;
    assert!(
        matches!(generate(&fixture.0), Err(GenerateError::InvalidComponent { path, reason })
        if path == page && reason.contains("conflicts with a generated module"))
    );
    Ok(())
}

#[test]
fn generates_updated_routes_as_directories_and_layouts_change()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.add("mod.rs")?,
        "pub struct Home; impl Page for Home {}",
    )?;
    assert!(!generate(&fixture.0)?.contains("path: \"/account\""));

    let page = fixture.add("account/mod.rs")?;
    fs::write(&page, "pub struct Account; impl Page for Account {}")?;
    let layout = fixture.add("account/layout.rs")?;
    fs::write(&layout, "pub struct Shell; impl PageLayout for Shell {}")?;
    let mut watched = Vec::new();
    let generated = crate::generate::generate_tracking(&fixture.0, |path| {
        watched.push(path.to_owned());
    })?;
    assert!(watched.contains(&page));
    assert!(watched.contains(&layout));
    assert!(generated.modules.contains("#[path = \"pages/account\"]"));
    assert!(generated.modules.contains("#[path = \"mod.rs\"]"));
    assert!(
        !generated
            .modules
            .contains(&fixture.0.to_string_lossy().into_owned())
    );
    assert!(!generated.registry.contains("pub mod"));
    assert!(generated.registry.contains("path: \"/account\""));
    assert!(generated.registry.contains("pages::account::layout"));
    assert!(
        generated
            .registry
            .contains("::gpui_pages::render_layout(self, window, cx)")
    );

    fs::remove_file(layout)?;
    assert!(!generate(&fixture.0)?.contains("pages::account::layout"));
    let pages = fixture.0.join("src/pages");
    fs::rename(pages.join("account"), pages.join("profile"))?;
    let generated = generate(&fixture.0)?;
    assert!(!generated.contains("path: \"/account\""));
    assert!(generated.contains("path: \"/profile\""));
    fs::remove_file(pages.join("profile/mod.rs"))?;
    fs::remove_dir(pages.join("profile"))?;
    assert!(!generate(&fixture.0)?.contains("path: \"/profile\""));
    Ok(())
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let sequence = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "gpui-pages-codegen-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        Ok(Self(root))
    }

    fn add(&self, name: &str) -> io::Result<PathBuf> {
        let path = self.0.join("src/pages").join(name);
        fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        fs::write(&path, "")?;
        Ok(path)
    }

    fn add_src(&self, name: &str) -> io::Result<PathBuf> {
        let path = self.0.join("src").join(name);
        fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        fs::write(&path, "")?;
        Ok(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn discovers_pages_and_nested_layouts_in_sorted_order() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let users = fixture.add("dashboard/users/mod.rs")?;
    let settings = fixture.add("settings/mod.rs")?;
    let root_page = fixture.add("mod.rs")?;
    let dashboard_page = fixture.add("dashboard/mod.rs")?;
    let analytics = fixture.add("dashboard/analytics/mod.rs")?;
    let root_layout = fixture.add("layout.rs")?;
    let dashboard_layout = fixture.add("dashboard/layout.rs")?;
    fixture.add("notes.txt")?;

    let root = RouteNode::discover(&fixture.0)?;
    let dashboard = &root.children["dashboard"];
    assert_eq!(
        root.children.keys().collect::<Vec<_>>(),
        ["dashboard", "settings"]
    );
    assert_eq!(
        dashboard.children.keys().collect::<Vec<_>>(),
        ["analytics", "users"]
    );
    for (node, route, source) in [
        (&root, "/", root_page),
        (&root.children["settings"], "/settings", settings),
        (dashboard, "/dashboard", dashboard_page),
        (
            &dashboard.children["analytics"],
            "/dashboard/analytics",
            analytics,
        ),
        (&dashboard.children["users"], "/dashboard/users", users),
    ] {
        assert_eq!(
            node.page
                .as_ref()
                .map(|page| (page.path.as_str(), &page.source)),
            Some((route, &source))
        );
    }
    assert_eq!(
        root.layout.as_ref().map(|layout| &layout.source),
        Some(&root_layout)
    );
    assert_eq!(
        dashboard.layout.as_ref().map(|layout| &layout.source),
        Some(&dashboard_layout)
    );
    Ok(())
}

#[test]
fn resolves_layouts_for_each_page_without_leaking_across_branches()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let root_layout = fixture.add("layout.rs")?;
    let dashboard_layout = fixture.add("dashboard/layout.rs")?;
    let reports_layout = fixture.add("dashboard/reports/layout.rs")?;
    fixture.add("mod.rs")?;
    fixture.add("dashboard/mod.rs")?;
    fixture.add("dashboard/analytics/mod.rs")?;
    fixture.add("dashboard/reports/monthly/mod.rs")?;
    fixture.add("dashboard/users/mod.rs")?;
    fixture.add("settings/mod.rs")?;

    let root = RouteNode::discover(&fixture.0)?;
    let table = root.route_table();
    let routes: Vec<_> = table
        .iter()
        .map(|entry| {
            (
                entry.page.path.as_str(),
                entry
                    .layouts
                    .iter()
                    .map(|layout| &layout.source)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        routes,
        [
            ("/", vec![&root_layout]),
            ("/dashboard", vec![&root_layout, &dashboard_layout]),
            (
                "/dashboard/analytics",
                vec![&root_layout, &dashboard_layout]
            ),
            (
                "/dashboard/reports/monthly",
                vec![&root_layout, &dashboard_layout, &reports_layout]
            ),
            ("/dashboard/users", vec![&root_layout, &dashboard_layout]),
            ("/settings", vec![&root_layout]),
        ]
    );
    Ok(())
}

#[test]
fn ignores_standalone_pages_and_auxiliary_files() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let dashboard = fixture.add("dashboard/mod.rs")?;
    fs::write(
        &dashboard,
        "pub struct Dashboard; impl Page for Dashboard {}",
    )?;
    fixture.add("dashboard.rs")?;
    fixture.add("dashboard/components.rs")?;
    fixture.add("dashboard/helpers.rs")?;
    fixture.add("dashboard/state.rs")?;
    fixture.add("standalone.rs")?;
    let root = RouteNode::discover(&fixture.0)?;
    let table = root.route_table();
    assert_eq!(table.len(), 1);
    assert_eq!(table[0].page.path, "/dashboard");
    assert_eq!(table[0].page.source, dashboard);
    assert!(!generate(&fixture.0)?.contains("standalone.rs"));
    Ok(())
}

#[test]
fn reports_the_path_of_an_invalid_page_name() -> Result<(), Box<dyn std::error::Error>> {
    for bad in ["bad--name", "-bad", "bad-", "1bad", "bad.name"] {
        let fixture = Fixture::new()?;
        let invalid = fixture.add(&format!("{bad}/mod.rs"))?;
        assert!(
            matches!(RouteNode::discover(&fixture.0), Err(DiscoveryError::InvalidName(path)) if Some(path.as_path()) == invalid.parent()),
            "expected InvalidName for {bad}"
        );
    }
    Ok(())
}

#[test]
fn discovers_route_groups_without_adding_url_segments() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let root_layout = fixture.add("layout.rs")?;
    let auth_layout = fixture.add("(auth)/layout.rs")?;
    let login = fixture.add("(auth)/login/mod.rs")?;
    let register = fixture.add("(auth)/register/mod.rs")?;
    let dashboard = fixture.add("dashboard/mod.rs")?;
    fs::write(&root_layout, "pub struct Root; impl PageLayout for Root {}")?;
    fs::write(&auth_layout, "pub struct Auth; impl PageLayout for Auth {}")?;
    fs::write(&login, "pub struct Login; impl Page for Login {}")?;
    fs::write(&register, "pub struct Register; impl Page for Register {}")?;
    fs::write(
        &dashboard,
        "pub struct Dashboard; impl Page for Dashboard {}",
    )?;

    let root = RouteNode::discover(&fixture.0)?;
    let table = root.route_table();
    let routes: Vec<_> = table
        .iter()
        .map(|entry| {
            (
                entry.page.path.as_str(),
                entry
                    .layouts
                    .iter()
                    .map(|layout| &layout.source)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        routes,
        [
            ("/login", vec![&root_layout, &auth_layout]),
            ("/register", vec![&root_layout, &auth_layout]),
            ("/dashboard", vec![&root_layout]),
        ]
    );

    let generated = crate::generate::generate_tracking(&fixture.0, |_| {})?;
    assert!(generated.modules.contains("#[path = \"pages/(auth)\"]"));
    assert!(
        generated
            .modules
            .contains("pub mod r#__gpui_pages_group_auth {")
    );
    assert!(generated.registry.contains("path: \"/login\""));
    assert!(generated.registry.contains("path: \"/register\""));
    Ok(())
}

#[test]
fn rejects_duplicate_and_ambiguous_routes_across_route_groups()
-> Result<(), Box<dyn std::error::Error>> {
    let duplicate = Fixture::new()?;
    let first = duplicate.add("(a)/settings/mod.rs")?;
    let second = duplicate.add("(b)/settings/mod.rs")?;
    assert!(matches!(
        RouteNode::discover(&duplicate.0),
        Err(DiscoveryError::DuplicateRoute { path, first: left, second: right })
            if path == "/settings" && left == first && right == second
    ));

    let ambiguous = Fixture::new()?;
    let left_page = ambiguous.add("(a)/_id/mod.rs")?;
    let right_page = ambiguous.add("(b)/_slug/mod.rs")?;
    assert!(matches!(
        RouteNode::discover(&ambiguous.0),
        Err(DiscoveryError::AmbiguousParameters { first, second })
            if first == left_page && second == right_page
    ));

    for bad_group in ["()", "(bad-name)", "(mod)", "(layout)"] {
        let invalid = Fixture::new()?;
        let page = invalid.add(&format!("{bad_group}/mod.rs"))?;
        assert!(matches!(
            RouteNode::discover(&invalid.0),
            Err(DiscoveryError::InvalidName(path)) if Some(path.as_path()) == page.parent()
        ));
    }
    Ok(())
}

#[test]
fn supports_kebab_case_directories_and_rejects_module_collisions()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let page = fixture.add("user-settings/mod.rs")?;
    fs::write(
        &page,
        "pub struct UserSettings; impl Page for UserSettings {}",
    )?;
    let generated = crate::generate::generate_tracking(&fixture.0, |_| {})?;
    assert!(generated.modules.contains("#[path = \"pages/user-settings\"]"));
    assert!(generated.modules.contains("pub mod r#user_settings {"));
    assert!(generated.registry.contains("path: \"/user-settings\""));
    assert!(generated.registry.contains("UserSettings,"));

    let collision = Fixture::new()?;
    let first = collision.add("user-settings/mod.rs")?;
    let second = collision.add("user_settings/mod.rs")?;
    assert!(matches!(
        RouteNode::discover(&collision.0),
        Err(DiscoveryError::ModuleCollision { first: left, second: right, ident })
            if Some(left.as_path()) == first.parent()
                && Some(right.as_path()) == second.parent()
                && ident == "user_settings"
    ));
    Ok(())
}

#[test]
fn discovers_special_files_async_pages_app_route_and_directories()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let root_page = fixture.add("mod.rs")?;
    let root_nf = fixture.add("not_found.rs")?;
    let root_loading = fixture.add("loading.rs")?;
    let root_error = fixture.add("error.rs")?;
    let dash_nf = fixture.add("dashboard/not_found.rs")?;
    let dash_id = fixture.add("dashboard/_id/mod.rs")?;
    let dash_static_id = fixture.add("dashboard/id/mod.rs")?;
    let async_page = fixture.add("user-profile/_user_id/mod.rs")?;
    let nested_loading = fixture.add("user-profile/loading.rs")?;

    fs::write(&root_page, "pub struct Home; impl Page for Home {}")?;
    fs::write(&root_nf, "pub struct RootNotFound; impl Page for RootNotFound {}")?;
    fs::write(&root_loading, "pub struct RootLoading; impl Page for RootLoading {}")?;
    fs::write(&root_error, "pub struct RootError; impl ErrorPage for RootError {}")?;
    fs::write(&dash_nf, "pub struct DashNotFound; impl Page for DashNotFound {}")?;
    fs::write(&dash_id, "pub struct DashItem; impl Page for DashItem {}")?;
    fs::write(&dash_static_id, "pub struct DashStatic; impl Page for DashStatic {}")?;
    fs::write(&async_page, "pub struct UserProfile; impl AsyncPage for UserProfile {}")?;
    fs::write(&nested_loading, "pub struct ProfileLoading; impl Page for ProfileLoading {}")?;

    let root = RouteNode::discover(&fixture.0)?;
    let nf_table = root.not_found_table();
    assert_eq!(
        nf_table
            .iter()
            .map(|entry| entry.prefix.as_str())
            .collect::<Vec<_>>(),
        ["/dashboard", "/"]
    );

    let mut tracked = Vec::new();
    let generated = crate::generate::generate_tracking(&fixture.0, |path| {
        tracked.push(path.to_owned());
    })?;
    assert!(tracked.contains(&fixture.0.join("src/pages")));
    assert!(tracked.contains(&fixture.0.join("src/pages/user-profile")));
    assert!(tracked.contains(&fixture.0.join("src/pages/user-profile/_user_id")));

    assert!(generated.registry.contains("PageMount::Async(::gpui_pages::load_async_page::<r#pages::r#user_profile::r#_user_id::UserProfile>)"));
    assert!(generated.registry.contains("mount_simple_page::<r#pages::r#user_profile::r#loading::ProfileLoading>"));
    assert!(generated.registry.contains("mount_error_page::<r#pages::r#error::RootError>"));
    assert!(generated.registry.contains("const NOT_FOUND_ROUTES: &[::gpui_pages::NotFoundRoute]"));
    assert!(generated.registry.contains("pub enum AppRoute"));
    assert!(generated.registry.contains("Index,"));
    assert!(generated.registry.contains("DashboardId,"));
    assert!(generated.registry.contains("DashboardById { id: String },"));
    assert!(generated.registry.contains("UserProfileUserId { user_id: String },"));
    assert!(generated.registry.contains("impl ::gpui_pages::gpui::Render for r#pages::r#error::RootError"));
    Ok(())
}

#[test]
fn discovers_sync_and_async_root_middleware_without_render_impl()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.add("mod.rs")?,
        "pub struct Home; impl Page for Home {}",
    )?;

    let without_mw = generate(&fixture.0)?;
    assert!(without_mw.contains("middleware: None"));
    assert!(!without_mw.contains("__gpui_pages_middleware"));

    let mw = fixture.add_src("middleware.rs")?;
    fs::write(
        &mw,
        "pub struct AppMiddleware; impl Middleware for AppMiddleware {}",
    )?;

    let mut tracked = Vec::new();
    let generated = crate::generate::generate_tracking(&fixture.0, |path| {
        tracked.push(path.to_owned());
    })?;
    assert!(tracked.contains(&mw));
    assert!(generated.modules.contains("#[path = \"middleware.rs\"]\npub mod __gpui_pages_middleware;"));
    assert!(
        generated
            .registry
            .contains("pub use self::pages::__gpui_pages_middleware as middleware;")
    );
    assert!(generated.registry.contains(
        "Some(::gpui_pages::MiddlewareHandler::Sync { matcher: <r#pages::__gpui_pages_middleware::AppMiddleware as ::gpui_pages::Middleware>::matcher, handle: <r#pages::__gpui_pages_middleware::AppMiddleware as ::gpui_pages::Middleware>::handle })"
    ));
    assert!(!generated.registry.contains("Render for r#pages::__gpui_pages_middleware"));
    assert!(!generated.registry.contains("AppMiddleware as ::gpui_pages::gpui::Render"));

    fs::write(
        &mw,
        "pub(crate) struct AsyncAppMiddleware; impl AsyncMiddleware for AsyncAppMiddleware {}",
    )?;
    let generated_async = generate(&fixture.0)?;
    assert!(generated_async.contains(
        "Some(::gpui_pages::MiddlewareHandler::Async { matcher: <r#pages::__gpui_pages_middleware::AsyncAppMiddleware as ::gpui_pages::AsyncMiddleware>::matcher, handle: <r#pages::__gpui_pages_middleware::AsyncAppMiddleware as ::gpui_pages::AsyncMiddleware>::handle })"
    ));
    assert!(!generated_async.contains("Render for r#pages::__gpui_pages_middleware"));
    assert!(generated_async.contains("AsyncAppMiddleware as ::gpui_pages::AsyncMiddleware"));
    Ok(())
}

#[test]
fn rejects_invalid_middleware_and_module_collisions() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.add("mod.rs")?,
        "pub struct Home; impl Page for Home {}",
    )?;
    let mw = fixture.add_src("middleware.rs")?;

    for (source, expected) in [
        ("pub struct Mw;", "expected one top-level"),
        ("pub struct Mw; impl Page for Mw {}", "expected one top-level"),
        (
            "pub struct A; pub struct B; impl Middleware for A {} impl AsyncMiddleware for B {}",
            "multiple",
        ),
        ("struct Mw; impl Middleware for Mw {}", "non-generic pub"),
        (
            "pub struct Mw<T>(T); impl<T> Middleware for Mw<T> {}",
            "non-generic pub",
        ),
    ] {
        fs::write(&mw, source)?;
        assert!(
            matches!(
                generate(&fixture.0),
                Err(GenerateError::InvalidComponent { path, reason })
                    if path == mw && reason.contains(expected)
            ),
            "expected error containing {expected:?} for {source:?}"
        );
    }

    let colliding_fixture = Fixture::new()?;
    fs::write(
        colliding_fixture.add("mod.rs")?,
        "pub struct Home; impl Page for Home {}",
    )?;
    let colliding = colliding_fixture.add("__gpui_pages_middleware/mod.rs")?;
    assert!(matches!(
        generate(&colliding_fixture.0),
        Err(GenerateError::MiddlewareCollision(path))
            if Some(path.as_path()) == colliding.parent()
    ));
    Ok(())
}
