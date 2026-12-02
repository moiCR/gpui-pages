use crate::url::{IntoRoutePath, RouteParams};
use gpui::{App, AsyncApp, SharedString, Task};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardDecision {
    Allow,
    Redirect(SharedString),
    Cancel(Option<SharedString>),
}

impl GuardDecision {
    pub fn redirect(target: impl IntoRoutePath) -> Self {
        Self::Redirect(SharedString::from(target.to_route_path().into_owned()))
    }

    pub fn cancel() -> Self {
        Self::Cancel(None)
    }

    pub fn cancel_with_reason(reason: impl Into<SharedString>) -> Self {
        Self::Cancel(Some(reason.into()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardContext {
    pub from: Option<SharedString>,
    pub to: SharedString,
    pub params: RouteParams,
}

pub(crate) type SyncGuardFn = Rc<dyn Fn(&GuardContext, &mut App) -> GuardDecision>;
pub(crate) type AsyncGuardFn = Rc<dyn Fn(GuardContext, AsyncApp) -> Task<GuardDecision>>;

#[derive(Clone)]
pub(crate) enum NavigationGuard {
    Sync(SyncGuardFn),
    Async(AsyncGuardFn),
}
