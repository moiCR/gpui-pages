# gpui-pages

Directory-based routing for GPUI (`gpui`), inspired by Next.js App Router. Automatically discover pages, nested layouts, dynamic segments, route groups, async loaders, and type-safe `AppRoute` enums at compile time without manual route tables.

## Features

- **File-based routing**: `src/pages/**/mod.rs` defines routes with deterministic compile-time discovery, `kebab-case` directory support, and validation.
- **Type-safe `AppRoute` & `Link`**: compile-time generated `AppRoute` enum with `to_path` / `from_path` plus a reactive `Link` component with `.active_style(...)` and `.exact()`.
- **Persistent nested layouts**: `layout.rs` files wrap descendant routes and preserve GPUI entity state across sibling navigations.
- **Route groups**: `(group)/...` directories share layouts without adding URL segments.
- **Dynamic segments, queries & fragments**: `_id` directories match `:id` parameters with percent-decoding, multi-value `query_all`, `parse::<T>`, and `#fragment` support.
- **Lifecycle, events & titles**: `Page::on_params`, `Page::on_mount(&mut Window)`, dynamic `Page::title` / `set_title`, and `EventEmitter<NavigationEvent>`.
- **Navigation guards**: sync & async global guards (`Allow`, `Redirect`, `Cancel`, redirect-loop protection) and `Page::before_leave` + `force_navigate`.
- **Root middleware**: auto-discovered `src/middleware.rs` (`Middleware` / `AsyncMiddleware`) running before route matching and on initial mount, with `MiddlewareMatcher`, `Redirect`, `Rewrite`, and `Cancel`.
- **Async pages & fallbacks**: `AsyncPage` with cancelable `Task` loaders, `loading.rs` (with `loading_delay`), `error.rs` (with `reload`), and hierarchical `not_found.rs`.
- **Directional transitions**: per-page titles, `without_root_layout()`, and `Fade`/`Slide`/`Scale` transitions that invert on `back()`, self-unmount on completion, and respect `reduce_motion`.
- **Custom window support**: works standalone or embedded inside custom window wrappers such as `gpui-kit`.

## Version Compatibility

| Dependency | Version |
| --- | --- |
| `gpui` | `0.3.0` |
| `gpui-kit` | `1.1.0` |

## Installation

Add `gpui-pages` and `gpui_platform` to your dependencies. Enable only the `codegen` feature under `[build-dependencies]` so your build script generates routes without compiling the GPUI runtime.

```toml
[dependencies]
gpui-pages = "0.1"
gpui_platform = { version = "=0.3.0" }

[build-dependencies]
gpui-pages = { version = "0.1", default-features = false, features = ["codegen"] }
```

## Quick Start

### `build.rs`

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    gpui_pages::build()
}
```

### `src/main.rs`

```rust
use gpui_pages::prelude::*;

#[rustfmt::skip]
#[path = "pages_modules.rs"]
pub mod pages;

include_pages!();

fn main() {
    gpui_platform::application()
        .use_pages()
        .routes(PAGE_ROUTES)
        .title("Pages Demo")
        .run();
}
```

### `src/pages/mod.rs`

```rust
use gpui_pages::prelude::*;

pub struct HomePage;

impl Page for HomePage {
    fn new(_: &mut Context<Self>) -> Self {
        Self
    }

    fn options() -> PageOptions {
        PageOptions::default().title("Home")
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Home")
    }
}
```

The build script watches `src/pages` (including subdirectories) and generates `src/pages_modules.rs` with ordinary module declarations so `rust-analyzer` can index all route files. Run `cargo check` once after cloning to generate it (you may ignore `src/pages_modules.rs` in Git). The route registry, `AppRoute` enum, and generated `Render` implementations are emitted into `OUT_DIR` and included via `include_pages!()`.

## Routing Conventions

| File | Route / Role |
| --- | --- |
| `src/middleware.rs` | Auto-discovered root middleware (`impl Middleware` or `impl AsyncMiddleware`) |
| `src/pages/mod.rs` | `/` |
| `src/pages/dashboard/mod.rs` | `/dashboard` |
| `src/pages/dashboard/_id/mod.rs` | `/dashboard/:id` |
| `src/pages/user-profile/_id/mod.rs` | `/user-profile/:id` (`kebab-case` -> `r#user_profile` module) |
| `src/pages/(auth)/login/mod.rs` | `/login` |
| `src/pages/not_found.rs` | Hierarchical 404 fallback (`impl Page`) |
| `src/pages/loading.rs` | Nearest-ancestor loading view (`impl Page`) |
| `src/pages/error.rs` | Nearest-ancestor error view (`impl ErrorPage`) |

- Only `mod.rs` defines a route. Other `.rs` files inside a page directory can be declared as ordinary auxiliary modules (e.g., `mod helpers;`).
- Directories without `mod.rs` can still contain descendant routes and a `layout.rs` / `not_found.rs` / `loading.rs` / `error.rs`.
- Each `mod.rs` must contain one top-level `impl Page` or `impl AsyncPage` for a local, non-generic `pub` or `pub(crate)` struct.
- Directories wrapped in parentheses such as `(auth)` are **route groups**: they apply their `layout.rs` to descendants without adding a URL segment. Duplicate or ambiguous routes across groups are rejected at compile time.

## Layouts

Place a `layout.rs` file in any directory under `src/pages/` to wrap that directory's page and all nested routes. Shared ancestor layouts stay mounted and retain their state when navigating between sibling routes.

```rust
use gpui_pages::prelude::*;

pub(crate) struct RootLayout(AnyView);

impl PageLayout for RootLayout {
    fn new(child: AnyView, _: &mut Context<Self>) -> Self {
        Self(child)
    }

    fn set_child(&mut self, child: AnyView) {
        self.0 = child;
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(
                Link::new("nav-home", crate::AppRoute::Index)
                    .exact()
                    .active_style(|el| el.underline())
                    .child("Home"),
            )
            .child(self.0.clone())
    }
}
```

## Navigation, `AppRoute` & Lifecycle

Access the current window's router with `router(window, cx)` or render `Link` components directly:

```rust
if let Some(manager) = router(window, cx) {
    manager.update(cx, |manager, cx| {
        let _ = manager.navigate(AppRoute::DashboardId { id: "42".into() }, cx);
        let _ = manager.navigate("/dashboard/42?tab=overview#top", cx);
    });
}
```

Available methods on `PageManager`:

- `navigate(target, cx)` / `force_navigate(target, cx)` / `replace(target, cx)` (accepts `&str`, `String`, `AppRoute`, `&AppRoute`)
- `navigate_with(target, data, cx)` / `replace_with(target, data, cx)` — passes an in-memory payload delivered once to `Page::on_navigate`
- `back(cx)` / `forward(cx)` / `can_back()` / `can_forward()` / `reload(cx)`
- `current_path()` / `params()` / `param(name)` / `query(name)` / `query_all(name)` / `query_string()` / `fragment()`
- `is_active(target)` / `is_exact_active(target)` / `is_loading()`
- `current_title(cx)` / `set_title(title, cx)` / `clear_title(cx)`

Lifecycle hooks on `Page` (and `AsyncPage`):

- `on_params(&mut self, params: &RouteParams, cx: &mut Context<Self>)` — runs after `new` with percent-decoded params/query/fragment.
- `on_mount(&mut self, window: &mut Window, cx: &mut Context<Self>)` — runs with `&mut Window` on first render (e.g. for `window.focus(...)`).
- `before_leave(&mut self, to: &str, cx: &mut Context<Self>) -> GuardDecision` — blocks or redirects away from dirty pages.
- `title(&self, cx: &App) -> Option<SharedString>` — dynamic per-instance title.

`PageManager` implements `EventEmitter<NavigationEvent>` (`WillNavigate`, `Loading`, `DidNavigate`, `Blocked`, `Redirected`, `Rewritten`, `NotFound`, `LoadError`).

## Middleware

Create `src/middleware.rs` at the root of `src/` to intercept navigations (including the initial route) **before** route matching. `gpui-pages-codegen` automatically discovers it, declares it in `src/pages_modules.rs`, re-exports it as `crate::middleware`, and wires it into `PAGE_ROUTES` — no changes to `src/main.rs` are required.

Each `src/middleware.rs` must contain one top-level `impl Middleware` (sync) or `impl AsyncMiddleware` (async) for a local, non-generic `pub` or `pub(crate)` struct:

```rust
use gpui_pages::prelude::*;

pub struct AppMiddleware;

impl Middleware for AppMiddleware {
    fn matcher() -> MiddlewareMatcher {
        MiddlewareMatcher::only(&["/old-dashboard", "/about-alias", "/legacy/*"])
    }

    fn handle(ctx: &MiddlewareContext, _cx: &mut App) -> MiddlewareResponse {
        match ctx.path() {
            "/old-dashboard" => MiddlewareResponse::redirect("/dashboard"),
            "/about-alias" => MiddlewareResponse::rewrite("/profile"),
            path if path.starts_with("/legacy/") => {
                MiddlewareResponse::cancel_with_reason("legacy route disabled")
            }
            _ => MiddlewareResponse::next(),
        }
    }
}
```

- **`MiddlewareMatcher`**: `all()` (default), `only(&[...])`, and `.exclude(&[...])`. Patterns support exact paths (`"/admin"`), dynamic segments (`"/users/:id"`), single-segment wildcards (`"/orgs/*/settings"`), and trailing catch-all wildcards (`"/dashboard/*"` matches `/dashboard` and `/dashboard/...`).
- **`MiddlewareContext`**: exposes `from`, `to` (`path()`), `raw_url`, `params` (`param`, `query`, `query_all`, `fragment`), `is_initial()`, and `matches(pattern)`.
- **`MiddlewareResponse`**:
  - `MiddlewareResponse::next()` — continue to route matching and `PagesConfig` guards.
  - `MiddlewareResponse::redirect(target)` — redirect and re-run middleware (bounded by `max_redirects`).
  - `MiddlewareResponse::rewrite(target)` — render `target` while keeping the visible URL (`current_path()`, `is_active()`, history) unchanged.
  - `MiddlewareResponse::cancel()` / `cancel_with_reason(reason)` — block navigation and emit `NavigationEvent::Blocked`.
- **`AsyncMiddleware`**: same contract, returning `Task<MiddlewareResponse>` and automatically canceled if superseded by a newer navigation.

## Guards & Async Loaders

Configure global sync/async guards, redirect loop limit, and loading delay via `PagesConfig`:

```rust
gpui_platform::application()
    .use_pages()
    .configure(
        PagesConfig::new()
            .default_animation(PageAnimation::SlideFade)
            .loading_delay(std::time::Duration::from_millis(80))
            .guard(|ctx, _cx| {
                if ctx.to.starts_with("/admin") {
                    GuardDecision::redirect("/login")
                } else {
                    GuardDecision::Allow
                }
            }),
    )
    .routes(PAGE_ROUTES)
    .run();
```

Implement `AsyncPage` in `mod.rs` to run a cancelable async `Task` before mounting the page; navigating away mid-flight automatically cancels the previous `Task`:

```rust
impl AsyncPage for UserProfilePage {
    type Data = UserProfileData;
    type Error = String;

    fn load(params: RouteParams, cx: &mut App) -> Task<Result<Self::Data, Self::Error>> {
        let id = params.get("id").unwrap_or_default().to_owned();
        cx.spawn(async move |_| Ok(UserProfileData { id }))
    }

    fn new(data: Self::Data, _: &mut Context<Self>) -> Self {
        Self { data }
    }

    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.data.id.clone())
    }
}
```

## Custom Window Setup

When opening windows manually (for example with `gpui-kit`, custom `WindowOptions`, or system tray integration), use `run_with` together with `PageManager::new` / `PageManager::with_config` and `PageManager::attach` (or `gpui_pages::init(cx)` when managing your own `Application`):

```rust
app.use_pages().run_with(|cx| {
    let manager = match PageManager::new(PAGE_ROUTES, "/", cx) {
        Ok(manager) => cx.new(|_| manager),
        Err(error) => {
            eprintln!("{error}");
            cx.quit();
            return;
        }
    };

    let _ = cx.open_window(WindowOptions::default(), move |window, cx| {
        PageManager::attach(&manager, window, cx);
        manager
    });
});
```

`PageManager::attach` registers the router for `router(window, cx)`, keeps the window title synchronized (restoring the base window title when navigating to untitled pages), and cleans up when the window closes. You can also use `PageManager::mount` or `PageManager::mount_with_config` directly inside a window constructor.

## Example

Run `cargo run -p demo` to explore nested layouts, `Link` active styles, `AppRoute`, `kebab-case` routes, `not_found.rs`, `AsyncPage` with `loading.rs`/`error.rs`, and directional page transitions.
