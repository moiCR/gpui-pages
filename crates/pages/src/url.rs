use gpui::SharedString;
use std::{borrow::Cow, rc::Rc, str::FromStr};

pub trait IntoRoutePath {
    fn to_route_path(&self) -> Cow<'_, str>;
}

impl IntoRoutePath for str {
    fn to_route_path(&self) -> Cow<'_, str> {
        Cow::Borrowed(self)
    }
}

impl IntoRoutePath for String {
    fn to_route_path(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.as_str())
    }
}

impl IntoRoutePath for SharedString {
    fn to_route_path(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.as_ref())
    }
}

impl IntoRoutePath for Cow<'_, str> {
    fn to_route_path(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.as_ref())
    }
}

impl<T: IntoRoutePath + ?Sized> IntoRoutePath for &T {
    fn to_route_path(&self) -> Cow<'_, str> {
        (*self).to_route_path()
    }
}

pub fn percent_decode(input: &str) -> Cow<'_, str> {
    if !input.as_bytes().contains(&b'%') {
        return Cow::Borrowed(input);
    }
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            decoded.push((high << 4) | low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    match String::from_utf8(decoded) {
        Ok(text) => Cow::Owned(text),
        Err(error) => Cow::Owned(String::from_utf8_lossy(error.as_bytes()).into_owned()),
    }
}

pub fn percent_encode_segment(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~'
        ) {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    encoded
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedLocation {
    pub(crate) path: SharedString,
    pub(crate) query: Option<SharedString>,
    pub(crate) fragment: Option<SharedString>,
}

impl ParsedLocation {
    pub(crate) fn to_raw_url(&self) -> SharedString {
        if self.query.is_none() && self.fragment.is_none() {
            return self.path.clone();
        }
        let mut url = self.path.to_string();
        if let Some(query) = &self.query {
            url.push('?');
            url.push_str(query);
        }
        if let Some(fragment) = &self.fragment {
            url.push('#');
            url.push_str(fragment);
        }
        SharedString::from(url)
    }
}

pub(crate) fn parse_location(raw: &str) -> Option<ParsedLocation> {
    let (before_fragment, fragment) = match raw.split_once('#') {
        Some((rest, frag)) => (rest, (!frag.is_empty()).then(|| SharedString::from(frag.to_owned()))),
        None => (raw, None),
    };
    let (raw_path, query) = match before_fragment.split_once('?') {
        Some((path, query)) => (
            path,
            (!query.is_empty()).then(|| SharedString::from(query.to_owned())),
        ),
        None => (before_fragment, None),
    };
    if !raw_path.starts_with('/') || raw_path.contains("//") {
        return None;
    }
    let normalized_path = if raw_path.len() > 1 {
        raw_path.trim_end_matches('/')
    } else {
        raw_path
    };
    if normalized_path.is_empty() {
        return None;
    }
    Some(ParsedLocation {
        path: SharedString::from(normalized_path.to_owned()),
        query,
        fragment,
    })
}

pub fn normalize_route_path(raw: &str) -> Option<String> {
    parse_location(raw).map(|location| location.path.to_string())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteParams {
    path: SharedString,
    params: Rc<[(SharedString, SharedString)]>,
    query: Option<SharedString>,
    fragment: Option<SharedString>,
}

impl RouteParams {
    pub(crate) fn new(
        pattern: &str,
        location: &ParsedLocation,
    ) -> Self {
        let params: Vec<(SharedString, SharedString)> = pattern
            .split('/')
            .zip(location.path.split('/'))
            .filter_map(|(segment, value)| {
                let name = segment.strip_prefix(':')?;
                Some((
                    SharedString::from(name.to_owned()),
                    SharedString::from(percent_decode(value).into_owned()),
                ))
            })
            .collect();
        Self {
            path: location.path.clone(),
            params: Rc::from(params),
            query: location.query.clone(),
            fragment: location.fragment.clone(),
        }
    }

    pub(crate) fn empty(location: &ParsedLocation) -> Self {
        Self {
            path: location.path.clone(),
            params: Rc::from([]),
            query: location.query.clone(),
            fragment: location.fragment.clone(),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find_map(|(key, value)| (key.as_ref() == name).then_some(value.as_ref()))
    }

    pub fn parse<T: FromStr>(&self, name: &str) -> Option<Result<T, T::Err>> {
        self.get(name).map(str::parse)
    }

    pub fn query(&self, name: &str) -> Option<Cow<'_, str>> {
        self.query
            .as_deref()?
            .split('&')
            .filter(|pair| !pair.is_empty())
            .find_map(|pair| {
                let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
                (percent_decode(raw_key) == name).then(|| percent_decode(raw_value))
            })
    }

    pub fn query_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Cow<'a, str>> + 'a {
        self.query
            .as_deref()
            .into_iter()
            .flat_map(|query| query.split('&'))
            .filter(|pair| !pair.is_empty())
            .filter_map(move |pair| {
                let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
                (percent_decode(raw_key) == name).then(|| percent_decode(raw_value))
            })
    }

    pub fn query_string(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_trailing_slashes_queries_and_fragments() {
        let loc = parse_location("/dashboard/42/?tab=logs#section-2").expect("valid location");
        assert_eq!(loc.path.as_ref(), "/dashboard/42");
        assert_eq!(loc.query.as_deref(), Some("tab=logs"));
        assert_eq!(loc.fragment.as_deref(), Some("section-2"));

        let root = parse_location("/#top").expect("valid root");
        assert_eq!(root.path.as_ref(), "/");
        assert_eq!(root.query, None);
        assert_eq!(root.fragment.as_deref(), Some("top"));

        assert!(parse_location("relative").is_none());
        assert!(parse_location("/bad//path").is_none());
    }

    #[test]
    fn decodes_and_encodes_percent_values_and_multi_queries() {
        let encoded = percent_encode_segment("hello world/ñ");
        assert_eq!(encoded, "hello%20world%2F%C3%B1");
        assert_eq!(percent_decode(&encoded), "hello world/ñ");
        assert_eq!(percent_decode("plain-text"), "plain-text");
        assert_eq!(percent_decode("bad%ZZ"), "bad%ZZ");

        let loc = parse_location("/users/juan%20perez?tag=rust&tag=gpui%20ui&flag")
            .expect("valid location");
        let params = RouteParams::new("/users/:id", &loc);
        assert_eq!(params.get("id"), Some("juan perez"));
        assert_eq!(params.query("flag").as_deref(), Some(""));
        let tags: Vec<_> = params.query_all("tag").collect();
        assert_eq!(tags, ["rust", "gpui ui"]);
        assert_eq!(params.query("missing"), None);

        let num_loc = parse_location("/items/42").expect("valid");
        let num_params = RouteParams::new("/items/:id", &num_loc);
        assert_eq!(num_params.parse::<u64>("id"), Some(Ok(42)));
    }
}
