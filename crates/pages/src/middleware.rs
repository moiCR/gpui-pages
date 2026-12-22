use crate::{
    guard::GuardDecision,
    url::{IntoRoutePath, RouteParams},
};
use gpui::{App, SharedString, Task};
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MiddlewareMatcher {
    pub include: &'static [&'static str],
    pub exclude: &'static [&'static str],
}

impl Default for MiddlewareMatcher {
    fn default() -> Self {
        Self::all()
    }
}

impl MiddlewareMatcher {
    pub const fn all() -> Self {
        Self {
            include: &["/*"],
            exclude: &[],
        }
    }

    pub const fn only(patterns: &'static [&'static str]) -> Self {
        Self {
            include: patterns,
            exclude: &[],
        }
    }

    pub const fn exclude(mut self, patterns: &'static [&'static str]) -> Self {
        self.exclude = patterns;
        self
    }

    pub fn matches(&self, path: &str) -> bool {
        self.include.iter().any(|pattern| matches_pattern(pattern, path))
            && !self.exclude.iter().any(|pattern| matches_pattern(pattern, path))
    }
}

pub(crate) fn matches_pattern(pattern: &str, path: &str) -> bool {
    fn normalize(raw: &str) -> &str {
        if raw.len() > 1 {
            raw.trim_end_matches('/')
        } else {
            raw
        }
    }
    fn split_segments(s: &str) -> Vec<&str> {
        if s.is_empty() || s == "/" {
            Vec::new()
        } else {
            s.trim_start_matches('/').split('/').collect()
        }
    }

    let pat = normalize(pattern);
    let path = normalize(path);

    if matches!(pat, "*" | "/*" | "/**") {
        return true;
    }

    let pat_segs = split_segments(pat);
    let path_segs = split_segments(path);

    for (i, pat_seg) in pat_segs.iter().enumerate() {
        if (*pat_seg == "*" || *pat_seg == "**") && i + 1 == pat_segs.len() {
            return true;
        }
        let Some(path_seg) = path_segs.get(i) else {
            return false;
        };
        if *pat_seg == "*" || pat_seg.starts_with(':') {
            if path_seg.is_empty() {
                return false;
            }
        } else if *pat_seg != *path_seg {
            return false;
        }
    }

    path_segs.len() == pat_segs.len()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MiddlewareContext {
    pub from: Option<SharedString>,
    pub to: SharedString,
    pub raw_url: SharedString,
    pub params: RouteParams,
}

impl MiddlewareContext {
    pub fn is_initial(&self) -> bool {
        self.from.is_none()
    }

    pub fn path(&self) -> &str {
        self.to.as_ref()
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name)
    }

    pub fn query(&self, name: &str) -> Option<Cow<'_, str>> {
        self.params.query(name)
    }

    pub fn query_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Cow<'a, str>> + 'a {
        self.params.query_all(name)
    }

    pub fn fragment(&self) -> Option<&str> {
        self.params.fragment()
    }

    pub fn matches(&self, pattern: &str) -> bool {
        matches_pattern(pattern, self.to.as_ref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MiddlewareResponse {
    Next,
    Redirect(SharedString),
    Rewrite(SharedString),
    Cancel(Option<SharedString>),
}

impl MiddlewareResponse {
    pub fn next() -> Self {
        Self::Next
    }

    pub fn redirect(target: impl IntoRoutePath) -> Self {
        Self::Redirect(SharedString::from(target.to_route_path().into_owned()))
    }

    pub fn rewrite(target: impl IntoRoutePath) -> Self {
        Self::Rewrite(SharedString::from(target.to_route_path().into_owned()))
    }

    pub fn cancel() -> Self {
        Self::Cancel(None)
    }

    pub fn cancel_with_reason(reason: impl Into<SharedString>) -> Self {
        Self::Cancel(Some(reason.into()))
    }
}

impl From<GuardDecision> for MiddlewareResponse {
    fn from(decision: GuardDecision) -> Self {
        match decision {
            GuardDecision::Allow => Self::Next,
            GuardDecision::Redirect(target) => Self::Redirect(target),
            GuardDecision::Cancel(reason) => Self::Cancel(reason),
        }
    }
}

pub trait Middleware: 'static {
    fn matcher() -> MiddlewareMatcher {
        MiddlewareMatcher::all()
    }

    fn handle(ctx: &MiddlewareContext, cx: &mut App) -> MiddlewareResponse;
}

pub trait AsyncMiddleware: 'static {
    fn matcher() -> MiddlewareMatcher {
        MiddlewareMatcher::all()
    }

    fn handle(ctx: MiddlewareContext, cx: &mut App) -> Task<MiddlewareResponse>;
}

#[derive(Clone, Copy)]
pub enum MiddlewareHandler {
    Sync {
        matcher: fn() -> MiddlewareMatcher,
        handle: fn(&MiddlewareContext, &mut App) -> MiddlewareResponse,
    },
    Async {
        matcher: fn() -> MiddlewareMatcher,
        handle: fn(MiddlewareContext, &mut App) -> Task<MiddlewareResponse>,
    },
}

impl MiddlewareHandler {
    pub const fn sync<M: Middleware>() -> Self {
        Self::Sync {
            matcher: M::matcher,
            handle: M::handle,
        }
    }

    pub const fn async_handler<M: AsyncMiddleware>() -> Self {
        Self::Async {
            matcher: M::matcher,
            handle: M::handle,
        }
    }

    pub(crate) fn matches(self, path: &str) -> bool {
        let matcher = match self {
            Self::Sync { matcher, .. } | Self::Async { matcher, .. } => matcher(),
        };
        matcher.matches(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matcher_all_and_exclude() {
        let matcher = MiddlewareMatcher::all().exclude(&["/public/*", "/health"]);
        assert!(matcher.matches("/"));
        assert!(matcher.matches("/dashboard"));
        assert!(matcher.matches("/dashboard/42"));
        assert!(!matcher.matches("/health"));
        assert!(!matcher.matches("/health/"));
        assert!(!matcher.matches("/public"));
        assert!(!matcher.matches("/public/assets/logo.png"));
        assert!(matcher.matches("/public-api"));
    }

    #[test]
    fn matcher_only_exact_params_and_wildcards() {
        let matcher = MiddlewareMatcher::only(&[
            "/",
            "/admin",
            "/users/:id",
            "/orgs/*/settings",
            "/dashboard/*",
        ]);
        assert!(matcher.matches("/"));
        assert!(matcher.matches("/admin"));
        assert!(matcher.matches("/admin/"));
        assert!(!matcher.matches("/admin/users"));

        assert!(matcher.matches("/users/42"));
        assert!(!matcher.matches("/users"));
        assert!(!matcher.matches("/users/42/edit"));

        assert!(matcher.matches("/orgs/acme/settings"));
        assert!(!matcher.matches("/orgs/acme/billing"));
        assert!(!matcher.matches("/orgs/a/b/settings"));

        assert!(matcher.matches("/dashboard"));
        assert!(matcher.matches("/dashboard/settings"));
        assert!(matcher.matches("/dashboard/42/edit"));
        assert!(!matcher.matches("/dashboard-2"));
    }

    #[test]
    fn matcher_double_star_and_root_wildcards() {
        assert!(matches_pattern("*", "/"));
        assert!(matches_pattern("*", "/a/b/c"));
        assert!(matches_pattern("/*", "/"));
        assert!(matches_pattern("/*", "/a/b/c"));
        assert!(matches_pattern("/**", "/"));
        assert!(matches_pattern("/**", "/a/b/c"));
        assert!(matches_pattern("/legacy/**", "/legacy"));
        assert!(matches_pattern("/legacy/**", "/legacy/v1/old"));
        assert!(!matches_pattern("/legacy/**", "/legacy-v2"));
    }
}
