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
