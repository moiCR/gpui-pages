use crate::{runtime::router, url::IntoRoutePath};
use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, ViewElement,
    Window, div,
};

type ActiveStyleFn = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

pub struct Link {
    base: Stateful<Div>,
    target: SharedString,
    exact: bool,
    replace: bool,
    active_style: Option<ActiveStyleFn>,
}

impl Link {
    pub fn new(id: impl Into<ElementId>, target: impl IntoRoutePath) -> Self {
        Self {
            base: div().id(id).cursor_pointer(),
            target: SharedString::from(target.to_route_path().into_owned()),
            exact: false,
            replace: false,
            active_style: None,
        }
    }

    pub fn exact(mut self) -> Self {
        self.exact = true;
        self
    }

    pub fn replace(mut self) -> Self {
        self.replace = true;
        self
    }

    pub fn active_style(mut self, style: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static) -> Self {
        self.active_style = Some(Box::new(style));
        self
    }
}

impl Styled for Link {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for Link {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl RenderOnce for Link {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_active = router(window, cx).is_some_and(|manager| {
            let manager = manager.read(cx);
            if self.exact {
                manager.is_exact_active(&self.target)
            } else {
                manager.is_active(&self.target)
            }
        });
        let mut element = self.base;
        if is_active && let Some(apply_style) = self.active_style {
            element = apply_style(element);
        }
        let target = self.target;
        let replace = self.replace;
        element.on_click(move |_, window, cx| {
            if let Some(manager) = router(window, cx) {
                manager.update(cx, |manager, cx| {
                    let result = if replace {
                        manager.replace(&target, cx)
                    } else {
                        manager.navigate(&target, cx)
                    };
                    if let Err(error) = result {
                        eprintln!("{error}");
                    }
                });
            }
        })
    }
}

impl IntoElement for Link {
    type Element = ViewElement<Self>;

    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}
