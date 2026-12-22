use crate::route::{DiscoveryError, RouteNode, module_ident};
use std::{
    collections::{BTreeMap, HashMap},
    error::Error,
    fmt, fs,
    path::{Path, PathBuf},
};

const INDEX: &str = "__gpui_pages_index";
const MIDDLEWARE_MOD: &str = "__gpui_pages_middleware";

#[derive(Debug)]
pub enum GenerateError {
    Discover(DiscoveryError),
    CrateRoot(std::io::Error),
    NonUtf8Path(PathBuf),
    IndexCollision(PathBuf),
    MiddlewareCollision(PathBuf),
    MissingModule(PathBuf),
    InvalidComponent { path: PathBuf, reason: String },
    VariantCollision {
        first: String,
        second: String,
        variant: String,
    },
}

impl fmt::Display for GenerateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Discover(error) => error.fmt(f),
            Self::CrateRoot(error) => write!(f, "cannot resolve the crate root: {error}"),
            Self::NonUtf8Path(path) => write!(f, "cannot emit a Rust path for {}", path.display()),
            Self::MissingModule(path) => write!(f, "no generated module for {}", path.display()),
            Self::InvalidComponent { path, reason } => write!(f, "{}: {reason}", path.display()),
            Self::IndexCollision(path) => write!(
                f,
                "{} conflicts with the reserved module name {INDEX}",
                path.display()
            ),
            Self::MiddlewareCollision(path) => write!(
                f,
                "{} conflicts with the reserved module name {MIDDLEWARE_MOD}",
                path.display()
            ),
            Self::VariantCollision {
                first,
                second,
                variant,
            } => write!(
                f,
                "routes {first} and {second} produce colliding AppRoute variant {variant}"
            ),
        }
    }
}

impl Error for GenerateError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Discover(error) => Some(error),
            Self::CrateRoot(error) => Some(error),
            _ => None,
        }
    }
}

pub fn generate(crate_root: impl AsRef<Path>) -> Result<String, GenerateError> {
    let generated = generate_parts(crate_root, None, |_| {})?;
    Ok(format!(
        "pub mod pages {{\n{}}}\n\n{}",
        generated.modules, generated.registry
    ))
}

pub(crate) struct GeneratedPages {
    pub(crate) modules: String,
    pub(crate) registry: String,
}

pub(crate) fn generate_tracking(
    crate_root: impl AsRef<Path>,
    track_source: impl FnMut(&Path),
) -> Result<GeneratedPages, GenerateError> {
    generate_parts(crate_root, Some("pages/"), track_source)
}

fn generate_parts(
    crate_root: impl AsRef<Path>,
    relative_directory: Option<&str>,
    mut track_source: impl FnMut(&Path),
) -> Result<GeneratedPages, GenerateError> {
    let absolute_root = std::path::absolute(crate_root).map_err(GenerateError::CrateRoot)?;
    let root = RouteNode::discover(&absolute_root).map_err(GenerateError::Discover)?;
    if let Some(colliding) = root.children.get(MIDDLEWARE_MOD) {
        return Err(GenerateError::MiddlewareCollision(
            colliding.directory.clone(),
        ));
    }
    let middleware_path = crate::route::discover_middleware(&absolute_root);
    let mut modules = BTreeMap::new();
    let mut declarations = String::new();
    let mut middleware_reexport = String::new();
    let middleware_expr = if let Some(mw_path) = &middleware_path {
        track_source(mw_path);
        let (mw_component, _mw_vis, mw_trait) =
            component_type(mw_path, &["Middleware", "AsyncMiddleware"])?;
        let mw_attr = if relative_directory.is_some() {
            String::from("middleware.rs")
        } else {
            mw_path
                .to_str()
                .ok_or_else(|| GenerateError::NonUtf8Path(mw_path.clone()))?
                .to_owned()
        };
        declarations.push_str(&format!(
            "#[path = {mw_attr:?}]\npub mod {MIDDLEWARE_MOD};\n"
        ));
        middleware_reexport.push_str(&format!(
            "#[allow(unused_imports)]\npub use self::pages::{MIDDLEWARE_MOD} as middleware;\n\n"
        ));
        if mw_trait == "AsyncMiddleware" {
            format!(
                "Some(::gpui_pages::MiddlewareHandler::Async {{ matcher: <r#pages::{MIDDLEWARE_MOD}::{mw_component} as ::gpui_pages::AsyncMiddleware>::matcher, handle: <r#pages::{MIDDLEWARE_MOD}::{mw_component} as ::gpui_pages::AsyncMiddleware>::handle }})"
            )
        } else {
            format!(
                "Some(::gpui_pages::MiddlewareHandler::Sync {{ matcher: <r#pages::{MIDDLEWARE_MOD}::{mw_component} as ::gpui_pages::Middleware>::matcher, handle: <r#pages::{MIDDLEWARE_MOD}::{mw_component} as ::gpui_pages::Middleware>::handle }})"
            )
        }
    } else {
        String::from("None")
    };
    emit_node(
        &root,
        "pages",
        relative_directory,
        &mut modules,
        &mut declarations,
    )?;
    for dir in root.directories() {
        track_source(dir);
    }
    for source in modules.keys() {
        track_source(source);
    }

    let mut output = middleware_reexport;
    output.push_str(
        "pub struct GeneratedRoute {\n    pub path: &'static str,\n    pub page: &'static str,\n    pub layouts: &'static [&'static str],\n}\n\npub const ROUTES: &[GeneratedRoute] = &[\n",
    );

    let routes = root.route_table();
    for entry in &routes {
        let page = module_for(&modules, &entry.page.source)?;
        output.push_str(&format!(
            "    GeneratedRoute {{ path: {:?}, page: {page:?}, layouts: &[",
            entry.page.path
        ));
        for layout in &entry.layouts {
            let layout = module_for(&modules, &layout.source)?;
            output.push_str(&format!("{layout:?},"));
        }
        output.push_str("] },\n");
    }

    output.push_str("];\n\nconst ROUTE_LIST: &[::gpui_pages::Route] = &[\n");
    for entry in &routes {
        let page = rust_module(module_for(&modules, &entry.page.source)?);
        let page_entry = module_entry(&modules, &entry.page.source)?;
        let page_type = &page_entry.component;
        let trait_name = page_entry.trait_name;
        let mount_expr = if trait_name == "AsyncPage" {
            format!("::gpui_pages::PageMount::Async(::gpui_pages::load_async_page::<{page}::{page_type}>)")
        } else {
            format!("::gpui_pages::PageMount::Sync(::gpui_pages::mount_page::<{page}::{page_type}>)")
        };
        let loading_expr = match entry.loading {
            Some(loading) => {
                let loading_mod = rust_module(module_for(&modules, &loading.source)?);
                let loading_type = component_for(&modules, &loading.source)?;
                format!("Some(::gpui_pages::mount_simple_page::<{loading_mod}::{loading_type}>)")
            }
            None => String::from("None"),
        };
        let error_expr = match entry.error {
            Some(error) => {
                let error_mod = rust_module(module_for(&modules, &error.source)?);
                let error_type = component_for(&modules, &error.source)?;
                format!("Some(::gpui_pages::mount_error_page::<{error_mod}::{error_type}>)")
            }
            None => String::from("None"),
        };
        output.push_str(&format!(
            "    ::gpui_pages::Route {{ path: {:?}, mount: {mount_expr}, options: <{page}::{page_type} as ::gpui_pages::{trait_name}>::options, loading: {loading_expr}, error: {error_expr}, layouts: &[",
            entry.page.path
        ));
        for layout in &entry.layouts {
            let id = module_for(&modules, &layout.source)?;
            let is_root = root
                .layout
                .as_ref()
                .is_some_and(|root| root.source == layout.source);
            let module = rust_module(id);
            let layout_type = component_for(&modules, &layout.source)?;
            output.push_str(&format!(
                "::gpui_pages::Layout {{ id: {id:?}, is_root: {is_root}, mount: ::gpui_pages::mount_layout::<{module}::{layout_type}> }},"
            ));
        }
        output.push_str("] },\n");
    }

    let not_found_routes = root.not_found_table();
    output.push_str("];\n\nconst NOT_FOUND_ROUTES: &[::gpui_pages::NotFoundRoute] = &[\n");
    for entry in &not_found_routes {
        let nf_mod = rust_module(module_for(&modules, &entry.page.source)?);
        let nf_type = component_for(&modules, &entry.page.source)?;
        output.push_str(&format!(
            "    ::gpui_pages::NotFoundRoute {{ prefix: {:?}, mount: ::gpui_pages::mount_page::<{nf_mod}::{nf_type}>, options: <{nf_mod}::{nf_type} as ::gpui_pages::Page>::options, layouts: &[",
            entry.prefix
        ));
        for layout in &entry.layouts {
            let id = module_for(&modules, &layout.source)?;
            let is_root = root
                .layout
                .as_ref()
                .is_some_and(|root| root.source == layout.source);
            let module = rust_module(id);
            let layout_type = component_for(&modules, &layout.source)?;
            output.push_str(&format!(
                "::gpui_pages::Layout {{ id: {id:?}, is_root: {is_root}, mount: ::gpui_pages::mount_layout::<{module}::{layout_type}> }},"
            ));
        }
        output.push_str("] },\n");
    }
    output.push_str(&format!(
        "];\n\npub const PAGE_ROUTES: ::gpui_pages::PageRoutes = ::gpui_pages::PageRoutes {{ routes: ROUTE_LIST, not_found: NOT_FOUND_ROUTES, middleware: {middleware_expr} }};\n"
    ));

    let route_paths: Vec<&str> = routes.iter().map(|entry| entry.page.path.as_str()).collect();
    emit_app_route_enum(&route_paths, &mut output)?;

    for entry in modules.values() {
        let module = rust_module(&entry.name);
        let component = &entry.component;
        let trait_name = entry.trait_name;
        let body = if trait_name == "PageLayout" {
            String::from("::gpui_pages::render_layout(self, window, cx)")
        } else {
            format!("<Self as ::gpui_pages::{trait_name}>::render(self, window, cx)")
        };
        output.push_str(&format!(
            "\nimpl ::gpui_pages::gpui::Render for {module}::{component} {{\n    fn render(&mut self, window: &mut ::gpui_pages::gpui::Window, cx: &mut ::gpui_pages::gpui::Context<Self>) -> impl ::gpui_pages::gpui::IntoElement {{\n        {body}\n    }}\n}}\n"
        ));
    }
    Ok(GeneratedPages {
        modules: declarations,
        registry: output,
    })
}

#[derive(Clone)]
enum SegmentKind<'a> {
    Static(&'a str),
    Param(&'a str),
}

struct RouteSpec<'a> {
    path: &'a str,
    segments: Vec<SegmentKind<'a>>,
    variant: String,
}

impl<'a> RouteSpec<'a> {
    fn from_path(path: &'a str) -> Self {
        let segments: Vec<SegmentKind<'a>> = if path == "/" {
            Vec::new()
        } else {
            path.trim_start_matches('/')
                .split('/')
                .map(|seg| match seg.strip_prefix(':') {
                    Some(param) => SegmentKind::Param(param),
                    None => SegmentKind::Static(seg),
                })
                .collect()
        };
        let variant = default_variant_name(&segments);
        Self {
            path,
            segments,
            variant,
        }
    }

    fn has_params(&self) -> bool {
        self.segments
            .iter()
            .any(|seg| matches!(seg, SegmentKind::Param(_)))
    }

    fn params(&self) -> Vec<&'a str> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                SegmentKind::Param(param) => Some(*param),
                SegmentKind::Static(_) => None,
            })
            .collect()
    }
}

fn default_variant_name(segments: &[SegmentKind<'_>]) -> String {
    if segments.is_empty() {
        return String::from("Index");
    }
    let mut name = String::new();
    for seg in segments {
        match seg {
            SegmentKind::Static(s) | SegmentKind::Param(s) => name.push_str(&to_pascal_case(s)),
        }
    }
    name
}

fn by_variant_name(segments: &[SegmentKind<'_>]) -> String {
    if segments.is_empty() {
        return String::from("Root");
    }
    let mut name = String::new();
    for seg in segments {
        match seg {
            SegmentKind::Static(s) => name.push_str(&to_pascal_case(s)),
            SegmentKind::Param(p) => {
                name.push_str("By");
                name.push_str(&to_pascal_case(p));
            }
        }
    }
    name
}

fn to_pascal_case(segment: &str) -> String {
    let mut out = String::new();
    for part in segment.split(['_', '-']).filter(|part| !part.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    if out.is_empty() {
        String::from("Segment")
    } else {
        out
    }
}

fn field_ident(name: &str) -> String {
    if is_rust_keyword(name) {
        format!("r#{name}")
    } else {
        name.to_owned()
    }
}

fn is_rust_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
            | "gen"
    )
}

fn emit_app_route_enum(paths: &[&str], output: &mut String) -> Result<(), GenerateError> {
    let mut specs: Vec<RouteSpec<'_>> = paths.iter().map(|path| RouteSpec::from_path(path)).collect();

    let mut counts: HashMap<String, usize> = HashMap::new();
    for spec in &specs {
        *counts.entry(spec.variant.clone()).or_default() += 1;
    }
    for spec in &mut specs {
        if counts.get(&spec.variant).copied().unwrap_or(0) > 1 {
            if spec.path == "/" {
                spec.variant = String::from("Root");
            } else if spec.has_params() {
                spec.variant = by_variant_name(&spec.segments);
            }
        }
    }

    let mut seen: HashMap<String, &str> = HashMap::new();
    for spec in &specs {
        if let Some(first) = seen.insert(spec.variant.clone(), spec.path) {
            return Err(GenerateError::VariantCollision {
                first: first.to_owned(),
                second: spec.path.to_owned(),
                variant: spec.variant.clone(),
            });
        }
    }

    output.push_str("\n#[derive(Debug, Clone, PartialEq, Eq, Hash)]\npub enum AppRoute {\n");
    for spec in &specs {
        let params = spec.params();
        if params.is_empty() {
            output.push_str(&format!("    {},\n", spec.variant));
        } else {
            let fields: Vec<String> = params
                .iter()
                .map(|param| format!("{}: String", field_ident(param)))
                .collect();
            output.push_str(&format!("    {} {{ {} }},\n", spec.variant, fields.join(", ")));
        }
    }
    output.push_str("}\n\nimpl AppRoute {\n    pub fn to_path(&self) -> String {\n        match self {\n");
    if specs.is_empty() {
        output.push_str("            _ => unreachable!(),\n");
    } else {
        for spec in &specs {
            let params = spec.params();
            if params.is_empty() {
                output.push_str(&format!(
                    "            Self::{} => {:?}.to_owned(),\n",
                    spec.variant, spec.path
                ));
            } else {
                let bindings: Vec<String> = params.iter().map(|param| field_ident(param)).collect();
                let mut fmt_str = String::new();
                let mut args = Vec::new();
                for seg in &spec.segments {
                    fmt_str.push('/');
                    match seg {
                        SegmentKind::Static(s) => fmt_str.push_str(s),
                        SegmentKind::Param(p) => {
                            fmt_str.push_str("{}");
                            args.push(format!(
                                "::gpui_pages::percent_encode_segment({})",
                                field_ident(p)
                            ));
                        }
                    }
                }
                output.push_str(&format!(
                    "            Self::{} {{ {} }} => format!({:?}, {}),\n",
                    spec.variant,
                    bindings.join(", "),
                    fmt_str,
                    args.join(", ")
                ));
            }
        }
    }
    output.push_str("        }\n    }\n\n");
    output.push_str(
        "    pub fn with_query(&self, query: &str) -> String {\n        let path = self.to_path();\n        let query = query.strip_prefix('?').unwrap_or(query);\n        if query.is_empty() {\n            path\n        } else {\n            format!(\"{path}?{query}\")\n        }\n    }\n\n",
    );
    output.push_str("    pub fn from_path(raw: &str) -> Option<Self> {\n");
    if specs.is_empty() {
        output.push_str("        let _ = raw;\n        None\n    }\n");
    } else {
        output.push_str("        let normalized = ::gpui_pages::normalize_route_path(raw)?;\n");
        let mut sorted: Vec<&RouteSpec<'_>> = specs.iter().collect();
        sorted.sort_by(|left, right| {
            let spec_cmp = |s: &RouteSpec<'_>| {
                s.segments
                    .iter()
                    .map(|seg| matches!(seg, SegmentKind::Static(_)))
                    .collect::<Vec<_>>()
            };
            spec_cmp(right)
                .cmp(&spec_cmp(left))
                .then_with(|| left.path.cmp(right.path))
        });

        for spec in sorted {
            if !spec.has_params() {
                output.push_str(&format!(
                    "        if normalized == {:?} {{\n            return Some(Self::{});\n        }}\n",
                    spec.path, spec.variant
                ));
            } else {
                output.push_str("        {\n            let mut segments = normalized.trim_start_matches('/').split('/');\n            if let Some(matched) = (|| -> Option<Self> {\n");
                let mut assignments = Vec::new();
                for seg in &spec.segments {
                    match seg {
                        SegmentKind::Static(s) => {
                            output.push_str(&format!(
                                "                if segments.next()? != {:?} {{ return None; }}\n",
                                s
                            ));
                        }
                        SegmentKind::Param(p) => {
                            let ident = field_ident(p);
                            let temp = format!("__param_{p}");
                            output.push_str(&format!(
                                "                let {temp} = segments.next().filter(|s| !s.is_empty())?;\n"
                            ));
                            assignments.push(format!(
                                "{ident}: ::gpui_pages::percent_decode({temp}).into_owned()"
                            ));
                        }
                    }
                }
                output.push_str(&format!(
                    "                if segments.next().is_some() {{ return None; }}\n                Some(Self::{} {{ {} }})\n            }})() {{\n                return Some(matched);\n            }}\n        }}\n",
                    spec.variant,
                    assignments.join(", ")
                ));
            }
        }
        output.push_str("        None\n    }\n");
    }
    output.push_str(
        "}\n\nimpl ::std::fmt::Display for AppRoute {\n    fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {\n        f.write_str(&self.to_path())\n    }\n}\n\nimpl ::gpui_pages::IntoRoutePath for AppRoute {\n    fn to_route_path(&self) -> ::std::borrow::Cow<'_, str> {\n        ::std::borrow::Cow::Owned(self.to_path())\n    }\n}\n",
    );
    Ok(())
}

fn component_type(
    path: &Path,
    allowed_traits: &[&'static str],
) -> Result<(String, &'static str, &'static str), GenerateError> {
    use syn::{Item, PathArguments, Type, Visibility};
    let invalid = |reason| GenerateError::InvalidComponent {
        path: path.to_owned(),
        reason,
    };
    let source = fs::read_to_string(path).map_err(|error| invalid(error.to_string()))?;
    let file = syn::parse_file(&source).map_err(|error| invalid(error.to_string()))?;
    let mut implementations = file.items.iter().filter_map(|item| {
        let Item::Impl(implementation) = item else {
            return None;
        };
        let (_, trait_path, _) = implementation.trait_.as_ref()?;
        let matched = trait_path
            .segments
            .last()
            .and_then(|segment| {
                allowed_traits
                    .iter()
                    .find(|&&allowed| segment.ident == allowed)
                    .copied()
            })?;
        Some((implementation, matched))
    });
    let Some((implementation, matched_trait)) = implementations.next() else {
        return Err(invalid(format!(
            "expected one top-level impl {} for a local struct",
            allowed_traits.join(" or impl ")
        )));
    };
    if implementations.next().is_some() {
        return Err(invalid(format!(
            "multiple impl {} declarations",
            allowed_traits.join("/")
        )));
    }
    if let Type::Path(target) = implementation.self_ty.as_ref()
        && target.qself.is_none()
        && target.path.leading_colon.is_none()
        && target.path.segments.len() == 1
        && let Some(segment) = target.path.segments.first()
        && matches!(segment.arguments, PathArguments::None)
        && implementation.generics.params.is_empty()
        && implementation.generics.where_clause.is_none()
        && let Some(Item::Struct(component)) = file.items.iter().find(
            |item| matches!(item, Item::Struct(component) if component.ident == segment.ident),
        )
        && component.generics.params.is_empty()
        && matches!(
            &component.vis,
            Visibility::Public(_) | Visibility::Restricted(_)
        )
        && !matches!(&component.vis, Visibility::Restricted(vis) if !vis.path.is_ident("crate"))
    {
        let visibility = if matches!(component.vis, Visibility::Public(_)) {
            "pub"
        } else {
            "pub(crate)"
        };
        return Ok((segment.ident.to_string(), visibility, matched_trait));
    }
    Err(invalid(format!(
        "impl {matched_trait} must target a non-generic pub or pub(crate) struct declared in this file"
    )))
}

fn rust_module(module: &str) -> String {
    module
        .split("::")
        .map(|segment| format!("r#{segment}"))
        .collect::<Vec<_>>()
        .join("::")
}

struct Module {
    name: String,
    component: String,
    trait_name: &'static str,
}

fn module_entry<'a>(
    modules: &'a BTreeMap<&Path, Module>,
    source: &Path,
) -> Result<&'a Module, GenerateError> {
    modules
        .get(source)
        .ok_or_else(|| GenerateError::MissingModule(source.to_owned()))
}

fn module_for<'a>(
    modules: &'a BTreeMap<&Path, Module>,
    source: &Path,
) -> Result<&'a str, GenerateError> {
    module_entry(modules, source).map(|module| module.name.as_str())
}

fn component_for<'a>(
    modules: &'a BTreeMap<&Path, Module>,
    source: &Path,
) -> Result<&'a str, GenerateError> {
    module_entry(modules, source).map(|module| module.component.as_str())
}

enum SpecialFileKind {
    Page,
    Layout,
    NotFound,
    Loading,
    Error,
}

impl SpecialFileKind {
    fn module_name(&self) -> &'static str {
        match self {
            Self::Page => INDEX,
            Self::Layout => "layout",
            Self::NotFound => "not_found",
            Self::Loading => "loading",
            Self::Error => "error",
        }
    }

    fn file_name(&self) -> &'static str {
        match self {
            Self::Page => "mod.rs",
            Self::Layout => "layout.rs",
            Self::NotFound => "not_found.rs",
            Self::Loading => "loading.rs",
            Self::Error => "error.rs",
        }
    }

    fn allowed_traits(&self) -> &'static [&'static str] {
        match self {
            Self::Page => &["Page", "AsyncPage"],
            Self::Layout => &["PageLayout"],
            Self::NotFound | Self::Loading => &["Page"],
            Self::Error => &["ErrorPage"],
        }
    }
}

fn emit_node<'a>(
    node: &'a RouteNode,
    module: &str,
    relative_directory: Option<&str>,
    modules: &mut BTreeMap<&'a Path, Module>,
    output: &mut String,
) -> Result<(), GenerateError> {
    if let Some(page) = &node.page {
        if node.children.contains_key(INDEX) {
            return Err(GenerateError::IndexCollision(page.source.clone()));
        }
        emit_file(
            SpecialFileKind::Page,
            &page.source,
            module,
            relative_directory,
            modules,
            output,
        )?;
        let component = component_for(modules, &page.source)?;
        let name = component.trim_start_matches("r#");
        if name == INDEX
            || name == MIDDLEWARE_MOD
            || name == "layout" && node.layout.is_some()
            || name == "not_found" && node.not_found.is_some()
            || name == "loading" && node.loading.is_some()
            || name == "error" && node.error.is_some()
            || node
                .children
                .keys()
                .any(|segment| module_ident(segment) == name)
        {
            return Err(GenerateError::InvalidComponent {
                path: page.source.clone(),
                reason: format!(
                    "page type {component} conflicts with a generated module in {module}"
                ),
            });
        }
    }
    if let Some(layout) = &node.layout {
        emit_file(
            SpecialFileKind::Layout,
            &layout.source,
            module,
            relative_directory,
            modules,
            output,
        )?;
    }
    if let Some(not_found) = &node.not_found {
        emit_file(
            SpecialFileKind::NotFound,
            &not_found.source,
            module,
            relative_directory,
            modules,
            output,
        )?;
    }
    if let Some(loading) = &node.loading {
        emit_file(
            SpecialFileKind::Loading,
            &loading.source,
            module,
            relative_directory,
            modules,
            output,
        )?;
    }
    if let Some(error) = &node.error {
        emit_file(
            SpecialFileKind::Error,
            &error.source,
            module,
            relative_directory,
            modules,
            output,
        )?;
    }
    let indent = "    ".repeat(module.matches("::").count());
    for (segment, child) in &node.children {
        let ident = module_ident(segment);
        if let Some(directory) = relative_directory {
            let child_directory = format!("{directory}{segment}");
            output.push_str(&format!("{indent}#[path = {child_directory:?}]\n"));
        }
        output.push_str(&format!("{indent}pub mod r#{ident} {{\n"));
        emit_node(
            child,
            &format!("{module}::{ident}"),
            relative_directory.map(|_| ""),
            modules,
            output,
        )?;
        output.push_str(&format!("{indent}}}\n"));
    }
    Ok(())
}

fn emit_file<'a>(
    kind: SpecialFileKind,
    source: &'a Path,
    parent: &str,
    relative_directory: Option<&str>,
    modules: &mut BTreeMap<&'a Path, Module>,
    output: &mut String,
) -> Result<(), GenerateError> {
    let name = kind.module_name();
    let file = kind.file_name();
    let source_path = match relative_directory {
        Some(directory) => format!("{directory}{file}"),
        None => source
            .to_str()
            .ok_or_else(|| GenerateError::NonUtf8Path(source.to_owned()))?
            .to_owned(),
    };
    let indent = "    ".repeat(parent.matches("::").count());
    let (component, visibility, trait_name) = component_type(source, kind.allowed_traits())?;
    let module = if matches!(kind, SpecialFileKind::Page) {
        output.push_str(&format!(
            "{indent}#[path = {source_path:?}]\n{indent}mod {name};\n{indent}{visibility} use self::{name}::{component};\n"
        ));
        parent.to_owned()
    } else {
        output.push_str(&format!(
            "{indent}#[path = {source_path:?}]\n{indent}pub mod r#{name};\n"
        ));
        format!("{parent}::{name}")
    };
    modules.insert(
        source,
        Module {
            name: module,
            component,
            trait_name,
        },
    );
    Ok(())
}
