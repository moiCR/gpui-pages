use crate::layout::NodeLayout;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, HashMap},
    fmt, fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct Route {
    pub path: String,
    pub source: PathBuf,
}

#[derive(Debug)]
pub struct RouteEntry<'a> {
    pub page: &'a Route,
    pub layouts: Vec<&'a NodeLayout>,
    pub loading: Option<&'a NodeLayout>,
    pub error: Option<&'a NodeLayout>,
}

#[derive(Debug)]
pub struct NotFoundEntry<'a> {
    pub prefix: String,
    pub page: &'a NodeLayout,
    pub layouts: Vec<&'a NodeLayout>,
}

pub fn discover_middleware(crate_root: impl AsRef<Path>) -> Option<PathBuf> {
    let path = crate_root.as_ref().join(crate::MIDDLEWARE_FILE);
    path.is_file().then_some(path)
}

#[derive(Debug, Default)]
pub struct RouteNode {
    pub directory: PathBuf,
    pub page: Option<Route>,
    pub layout: Option<NodeLayout>,
    pub not_found: Option<NodeLayout>,
    pub loading: Option<NodeLayout>,
    pub error: Option<NodeLayout>,
    pub children: BTreeMap<String, RouteNode>,
}

impl RouteNode {
    pub fn discover(crate_root: impl AsRef<Path>) -> Result<Self, DiscoveryError> {
        let views_dir = crate_root.as_ref().join(crate::VIEWS_DIR);
        let mut root = Self {
            directory: views_dir.clone(),
            ..Self::default()
        };
        root.scan(&views_dir, "/")?;
        root.validate_unique_routes()?;
        Ok(root)
    }

    pub fn directories(&self) -> Vec<&Path> {
        let mut dirs = Vec::new();
        self.collect_directories(&mut dirs);
        dirs
    }

    fn collect_directories<'a>(&'a self, dirs: &mut Vec<&'a Path>) {
        if !self.directory.as_os_str().is_empty() {
            dirs.push(self.directory.as_path());
        }
        for child in self.children.values() {
            child.collect_directories(dirs);
        }
    }

    fn validate_unique_routes(&self) -> Result<(), DiscoveryError> {
        let mut seen: HashMap<String, &Route> = HashMap::new();
        for entry in self.route_table() {
            let normalized = normalize_route(&entry.page.path);
            if let Some(first) = seen.insert(normalized, entry.page) {
                if first.path == entry.page.path {
                    return Err(DiscoveryError::DuplicateRoute {
                        path: entry.page.path.clone(),
                        first: first.source.clone(),
                        second: entry.page.source.clone(),
                    });
                }
                return Err(DiscoveryError::AmbiguousParameters {
                    first: first.source.clone(),
                    second: entry.page.source.clone(),
                });
            }
        }
        let mut seen_not_found: HashMap<String, &PathBuf> = HashMap::new();
        for entry in self.not_found_table() {
            let normalized = normalize_route(&entry.prefix);
            if let Some(first) = seen_not_found.insert(normalized, &entry.page.source) {
                return Err(DiscoveryError::DuplicateRoute {
                    path: format!("{} (not_found)", entry.prefix),
                    first: (*first).clone(),
                    second: entry.page.source.clone(),
                });
            }
        }
        Ok(())
    }

    pub fn route_table(&self) -> Vec<RouteEntry<'_>> {
        let mut routes = Vec::new();
        self.collect_routes(&mut Vec::new(), None, None, &mut routes);
        routes
    }

    fn collect_routes<'a>(
        &'a self,
        layouts: &mut Vec<&'a NodeLayout>,
        inherited_loading: Option<&'a NodeLayout>,
        inherited_error: Option<&'a NodeLayout>,
        routes: &mut Vec<RouteEntry<'a>>,
    ) {
        let inherited_count = layouts.len();
        layouts.extend(self.layout.as_ref());
        let loading = self.loading.as_ref().or(inherited_loading);
        let error = self.error.as_ref().or(inherited_error);

        if let Some(page) = &self.page {
            routes.push(RouteEntry {
                page,
                layouts: layouts.clone(),
                loading,
                error,
            });
        }

        for child in self.children.values() {
            child.collect_routes(layouts, loading, error, routes);
        }

        layouts.truncate(inherited_count);
    }

    pub fn not_found_table(&self) -> Vec<NotFoundEntry<'_>> {
        let mut entries = Vec::new();
        self.collect_not_found("/", &mut Vec::new(), &mut entries);
        entries.sort_by(|left, right| {
            prefix_specificity(&right.prefix)
                .cmp(&prefix_specificity(&left.prefix))
                .then_with(|| left.prefix.cmp(&right.prefix))
        });
        entries
    }

    fn collect_not_found<'a>(
        &'a self,
        route: &str,
        layouts: &mut Vec<&'a NodeLayout>,
        entries: &mut Vec<NotFoundEntry<'a>>,
    ) {
        let inherited_count = layouts.len();
        layouts.extend(self.layout.as_ref());

        if let Some(page) = &self.not_found {
            entries.push(NotFoundEntry {
                prefix: route.to_owned(),
                page,
                layouts: layouts.clone(),
            });
        }

        for (segment, child) in &self.children {
            let child_route = if is_route_group(segment) {
                route.to_owned()
            } else if let Some(parameter) = segment.strip_prefix('_') {
                join_route(route, &format!(":{parameter}"))
            } else {
                join_route(route, segment)
            };
            child.collect_not_found(&child_route, layouts, entries);
        }

        layouts.truncate(inherited_count);
    }

    fn scan(&mut self, directory: &Path, route: &str) -> Result<(), DiscoveryError> {
        let directory_error = |source| DiscoveryError::Read {
            path: directory.to_owned(),
            source,
        };
        let mut entries = fs::read_dir(directory)
            .map_err(directory_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(directory_error)?;
        entries.sort_by_cached_key(fs::DirEntry::file_name);
        let mut dynamic_directory = None;
        let mut module_idents: HashMap<String, PathBuf> = HashMap::new();

        for entry in entries {
            let path = entry.path();
            let kind = entry.file_type().map_err(|source| DiscoveryError::Read {
                path: path.clone(),
                source,
            })?;

            if kind.is_dir() {
                let segment = route_segment(&path, path.file_name())?;
                let ident = module_ident(segment);
                if let Some(first) = module_idents.insert(ident.clone(), path.clone()) {
                    return Err(DiscoveryError::ModuleCollision {
                        first,
                        second: path,
                        ident,
                    });
                }
                let child_route = if is_route_group(segment) {
                    route.to_owned()
                } else if let Some(parameter) = segment.strip_prefix('_') {
                    if !parameter.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                        return Err(DiscoveryError::InvalidName(path));
                    }
                    if route
                        .split('/')
                        .any(|part| part.strip_prefix(':') == Some(parameter))
                    {
                        return Err(DiscoveryError::RepeatedParameter {
                            parameter: parameter.to_owned(),
                            path,
                        });
                    }
                    if let Some(first) = dynamic_directory.replace(path.clone()) {
                        return Err(DiscoveryError::AmbiguousParameters {
                            first,
                            second: path,
                        });
                    }
                    join_route(route, &format!(":{parameter}"))
                } else {
                    join_route(route, segment)
                };
                let child_node = self
                    .children
                    .entry(segment.to_owned())
                    .or_insert_with(|| RouteNode {
                        directory: path.clone(),
                        ..Self::default()
                    });
                child_node.directory = path.clone();
                child_node.scan(&path, &child_route)?;
            } else if kind.is_file() {
                match path.file_name().and_then(|name| name.to_str()) {
                    Some("mod.rs") => {
                        self.page = Some(Route {
                            path: route.to_owned(),
                            source: path,
                        })
                    }
                    Some("layout.rs") => self.layout = Some(NodeLayout { source: path }),
                    Some("not_found.rs") => self.not_found = Some(NodeLayout { source: path }),
                    Some("loading.rs") => self.loading = Some(NodeLayout { source: path }),
                    Some("error.rs") => self.error = Some(NodeLayout { source: path }),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

pub(crate) const GROUP_PREFIX: &str = "__gpui_pages_group_";

pub(crate) fn group_name(segment: &str) -> Option<&str> {
    segment.strip_prefix('(')?.strip_suffix(')')
}

pub(crate) fn module_ident(segment: &str) -> String {
    match group_name(segment) {
        Some(group) => format!("{GROUP_PREFIX}{group}"),
        None => segment.replace('-', "_"),
    }
}

fn is_route_group(segment: &str) -> bool {
    group_name(segment).is_some()
}

fn is_reserved_segment(name: &str) -> bool {
    matches!(
        name,
        "_" | "self"
            | "Self"
            | "super"
            | "crate"
            | "mod"
            | "layout"
            | "not_found"
            | "loading"
            | "error"
    )
}

fn is_valid_segment_ident(name: &str) -> bool {
    let Some((&first, rest)) = name.as_bytes().split_first() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && rest
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !is_reserved_segment(name)
}

fn is_valid_static_segment(name: &str) -> bool {
    let Some((&first, rest)) = name.as_bytes().split_first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    if rest.last() == Some(&b'-') || name.contains("--") {
        return false;
    }
    rest.iter()
        .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        && !is_reserved_segment(name)
        && !is_reserved_segment(&name.replace('-', "_"))
}

fn route_segment<'a>(
    path: &Path,
    name: Option<&'a std::ffi::OsStr>,
) -> Result<&'a str, DiscoveryError> {
    if let Some(name) = name.and_then(|name| name.to_str()) {
        if let Some(group) = group_name(name)
            && is_valid_segment_ident(group)
        {
            return Ok(name);
        }
        if name.starts_with('_') {
            if is_valid_segment_ident(name) {
                return Ok(name);
            }
        } else if is_valid_static_segment(name) {
            return Ok(name);
        }
    }
    Err(DiscoveryError::InvalidName(path.to_owned()))
}

fn normalize_route(route: &str) -> String {
    route
        .split('/')
        .map(|segment| {
            if segment.starts_with(':') {
                ":"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn prefix_specificity(prefix: &str) -> (usize, Vec<bool>) {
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

fn join_route(parent: &str, segment: &str) -> String {
    format!("{}/{segment}", parent.trim_end_matches('/'))
}

#[derive(Debug)]
pub enum DiscoveryError {
    Read {
        path: PathBuf,
        source: io::Error,
    },
    InvalidName(PathBuf),
    RepeatedParameter {
        path: PathBuf,
        parameter: String,
    },
    AmbiguousParameters {
        first: PathBuf,
        second: PathBuf,
    },
    DuplicateRoute {
        path: String,
        first: PathBuf,
        second: PathBuf,
    },
    ModuleCollision {
        first: PathBuf,
        second: PathBuf,
        ident: String,
    },
}

impl fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => write!(f, "cannot scan {}: {source}", path.display()),
            Self::InvalidName(path) => write!(
                f,
                "invalid route directory name at {}: use an ASCII identifier or kebab-case name compatible with a Rust module",
                path.display()
            ),
            Self::RepeatedParameter { path, parameter } => {
                write!(
                    f,
                    "{} repeats the route parameter {parameter}",
                    path.display()
                )
            }
            Self::AmbiguousParameters { first, second } => write!(
                f,
                "ambiguous dynamic route directories {} and {}",
                first.display(),
                second.display()
            ),
            Self::DuplicateRoute {
                path,
                first,
                second,
            } => write!(
                f,
                "duplicate route {path} defined by {} and {}",
                first.display(),
                second.display()
            ),
            Self::ModuleCollision {
                first,
                second,
                ident,
            } => write!(
                f,
                "route directories {} and {} map to the same Rust module {ident}",
                first.display(),
                second.display()
            ),
        }
    }
}

impl std::error::Error for DiscoveryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            _ => None,
        }
    }
}
