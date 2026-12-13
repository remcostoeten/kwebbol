use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

use image::ImageReader;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, Error, ResponseExt};

use crate::links::find_links;
use crate::model::{LinkPreview, thumbnail};

const TIME_LIMIT: Duration = Duration::from_secs(8);
const REDIRECTS: u32 = 5;
const PAGE_LIMIT: u64 = 1 << 20;
const PICTURE_LIMIT: u64 = 5 << 20;
const PICTURE_PIXELS: u64 = 50_000_000;
const TITLE_LENGTH: usize = 200;
const DESCRIPTION_LENGTH: usize = 400;
const ENTITY_LENGTH: usize = 12;
const USER_AGENT: &str = "Mozilla/5.0 (compatible; link preview)";
const TITLES: [&str; 2] = ["og:title", "twitter:title"];
const DESCRIPTIONS: [&str; 3] = ["og:description", "twitter:description", "description"];
const PICTURES: [&str; 5] = [
    "og:image:secure_url",
    "og:image",
    "og:image:url",
    "twitter:image",
    "twitter:image:src",
];

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PageDetails {
    pub title: String,
    pub description: String,
    pub picture: Option<String>,
}

struct Answer {
    address: String,
    charset: String,
    data: Vec<u8>,
}

#[derive(Debug)]
struct PublicAddresses(DefaultResolver);

impl Resolver for PublicAddresses {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let mut public = self.empty();
        for address in found.iter().filter(|address| is_public(address.ip())) {
            public.push(*address);
        }
        if public.is_empty() {
            return Err(Error::HostNotFound);
        }
        Ok(public)
    }
}

/**
 * @name first_link
 * @description The link in a message that gets a preview.
 *
 * @example
 * assert_eq!(first_link("See https://example.com."), Some("https://example.com"));
 */
pub fn first_link(text: &str) -> Option<&str> {
    find_links(text)
        .into_iter()
        .next()
        .map(|range| &text[range])
}

/**
 * @name load
 * @description Reads the page of a link and its picture, within a size and time limit. Blocks, so call it in the background.
 *
 * @example
 * let preview = load("https://example.com");
 */
pub fn load(link: &str) -> Option<LinkPreview> {
    let until = Instant::now() + TIME_LIMIT;
    let host = host_of(link);
    if !host.contains('.') {
        return None;
    }
    let page = fetch(link, "text/html", PAGE_LIMIT, until)?;
    let details = read_page(&page_text(page.data, &page.charset))?;
    let thumb = details
        .picture
        .and_then(|picture| resolve_address(&page.address, &picture))
        .and_then(|address| fetch(&address, "image/*", PICTURE_LIMIT + 1, until))
        .filter(|picture| picture.data.len() as u64 <= PICTURE_LIMIT)
        .and_then(|picture| small_picture(&picture.data))
        .and_then(|picture| thumbnail(&picture));
    Some(LinkPreview {
        title: details.title.into(),
        description: details.description.into(),
        domain: host.trim_start_matches("www.").to_string().into(),
        thumb,
    })
}

fn fetch(address: &str, kind: &str, limit: u64, until: Instant) -> Option<Answer> {
    if host_of(address).contains('@') {
        return None;
    }
    let time = until.checked_duration_since(Instant::now())?;
    let config = Agent::config_builder()
        .proxy(None)
        .timeout_global(Some(time))
        .max_redirects(REDIRECTS)
        .user_agent(USER_AGENT)
        .accept(kind)
        .build();
    let resolver = PublicAddresses(DefaultResolver::default());
    let agent = Agent::with_parts(config, DefaultConnector::new(), resolver);
    let mut response = agent.get(escaped(address)).call().ok()?;
    let found = response.body().mime_type()?.trim().to_ascii_lowercase();
    let expected = match kind.strip_suffix('*') {
        Some(start) => found.starts_with(start),
        None => found == kind,
    };
    if !expected {
        return None;
    }
    let address = response.get_uri().to_string();
    let charset = response
        .body()
        .charset()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut data = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit)
        .read_to_end(&mut data)
        .ok()?;
    Some(Answer {
        address,
        charset,
        data,
    })
}

fn host_of(address: &str) -> &str {
    address
        .split_once("//")
        .map_or(address, |(_, rest)| rest)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
}

fn escaped(address: &str) -> String {
    let mut safe = String::with_capacity(address.len());
    for byte in address.bytes().take_while(|byte| *byte != b'#') {
        if byte.is_ascii_graphic() {
            safe.push(char::from(byte));
        } else {
            safe.push_str(&format!("%{byte:02X}"));
        }
    }
    safe
}

fn page_text(data: Vec<u8>, charset: &str) -> String {
    let single_byte = ["iso-8859-1", "windows-1252", "latin1"]
        .iter()
        .any(|name| charset.contains(name));
    if single_byte && std::str::from_utf8(&data).is_err() {
        return data.into_iter().map(char::from).collect();
    }
    String::from_utf8_lossy(&data).into_owned()
}

fn small_picture(data: &[u8]) -> Option<Vec<u8>> {
    let (width, height) = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if u64::from(width) * u64::from(height) > PICTURE_PIXELS {
        return None;
    }
    crate::wa::photo_preview(data).map(|(picture, _, _)| picture)
}

/**
 * @name is_public
 * @description Whether an address is on the public internet, and not on this computer or a local network.
 *
 * @example
 * assert!(!is_public("192.168.1.1".parse()?));
 */
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19)))
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let parts = address.segments();
    if let Some(mapped) = address.to_ipv4_mapped() {
        return is_public_v4(mapped);
    }
    let inner = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        is_public_v4(Ipv4Addr::new(a, b, c, d))
    };
    match parts {
        [0x64, 0xff9b, 0, 0, 0, 0, high, low] => inner(high, low),
        [0x2002, high, low, ..] => inner(high, low),
        [0x2001, 0 | 0xdb8, ..] => false,
        [first, ..] => (0x2000..0x4000).contains(&first),
    }
}

/**
 * @name read_page
 * @description Finds the title, description and picture that a web page gives for its preview. A page without a readable title has none.
 *
 * @example
 * let details = read_page("<title>Hello</title>");
 */
pub fn read_page(html: &str) -> Option<PageDetails> {
    let mut metas: HashMap<String, &str> = HashMap::new();
    let mut title = None;
    let mut in_body = false;
    let mut ix = 0;
    while let Some(at) = html[ix..].find('<') {
        let start = ix + at;
        let rest = &html[start..];
        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => ix = start + end + 3,
                None => break,
            }
            continue;
        }
        let name_end = skip(html.as_bytes(), start + 1, |byte| {
            byte.is_ascii_alphanumeric()
        });
        let name = html[start + 1..name_end].to_ascii_lowercase();
        if name.is_empty() {
            ix = start + 1;
            continue;
        }
        let (attributes, end) = read_attributes(html, name_end);
        ix = end;
        match name.as_str() {
            "meta" => {
                let content = attribute(&attributes, "content").unwrap_or_default();
                if content.trim().is_empty() {
                    continue;
                }
                for kind in ["property", "name", "itemprop"] {
                    if let Some(key) = attribute(&attributes, kind) {
                        metas
                            .entry(key.trim().to_ascii_lowercase())
                            .or_insert(content);
                    }
                }
            }
            "title" if title.is_none() && !in_body => {
                let end = closing_tag(html, ix, "title").unwrap_or(html.len());
                title = Some(&html[ix..end]);
                ix = end;
            }
            "script" | "style" => match closing_tag(html, ix, &name) {
                Some(end) => ix = end,
                None => break,
            },
            "body" => in_body = true,
            _ => {}
        }
    }
    let title = first_text(&metas, &TITLES, TITLE_LENGTH).or_else(|| {
        title
            .map(|title| clean(title, TITLE_LENGTH))
            .filter(|title| is_readable(title))
    })?;
    Some(PageDetails {
        title,
        description: first_text(&metas, &DESCRIPTIONS, DESCRIPTION_LENGTH).unwrap_or_default(),
        picture: PICTURES
            .iter()
            .find_map(|key| metas.get(*key))
            .map(|picture| decode_entities(picture).trim().to_string()),
    })
}

fn first_text(metas: &HashMap<String, &str>, keys: &[&str], length: usize) -> Option<String> {
    keys.iter()
        .filter_map(|key| metas.get(*key))
        .map(|text| clean(text, length))
        .find(|text| is_readable(text))
}

fn is_readable(text: &str) -> bool {
    !text.is_empty() && !text.contains(char::REPLACEMENT_CHARACTER)
}

fn skip(bytes: &[u8], from: usize, wanted: impl Fn(u8) -> bool) -> usize {
    bytes[from..]
        .iter()
        .position(|byte| !wanted(*byte))
        .map_or(bytes.len(), |at| from + at)
}

fn read_attributes(html: &str, from: usize) -> (Vec<(&str, &str)>, usize) {
    let bytes = html.as_bytes();
    let is_space = |byte: u8| byte.is_ascii_whitespace();
    let mut found = Vec::new();
    let mut ix = from;
    loop {
        ix = skip(bytes, ix, |byte| is_space(byte) || byte == b'/');
        match bytes.get(ix) {
            None => return (found, bytes.len()),
            Some(b'>') => return (found, ix + 1),
            Some(_) => {}
        }
        let start = ix;
        ix = skip(bytes, start + 1, |byte| {
            !is_space(byte) && !matches!(byte, b'=' | b'>' | b'/')
        });
        let name = &html[start..ix];
        ix = skip(bytes, ix, is_space);
        if bytes.get(ix) != Some(&b'=') {
            found.push((name, ""));
            continue;
        }
        ix = skip(bytes, ix + 1, is_space);
        let value = match bytes.get(ix).copied() {
            Some(quote @ (b'"' | b'\'')) => {
                let start = ix + 1;
                let end = skip(bytes, start, |byte| byte != quote);
                ix = (end + 1).min(bytes.len());
                &html[start..end]
            }
            _ => {
                let start = ix;
                ix = skip(bytes, start, |byte| !is_space(byte) && byte != b'>');
                &html[start..ix]
            }
        };
        found.push((name, value));
    }
}

fn attribute<'a>(attributes: &[(&'a str, &'a str)], wanted: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
        .map(|(_, value)| *value)
}

fn closing_tag(html: &str, from: usize, name: &str) -> Option<usize> {
    let wanted = format!("</{name}");
    html.as_bytes()[from..]
        .windows(wanted.len())
        .position(|part| part.eq_ignore_ascii_case(wanted.as_bytes()))
        .map(|at| from + at)
}

fn clean(text: &str, length: usize) -> String {
    let text: String = decode_entities(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|letter| !letter.is_control())
        .collect();
    if text.chars().count() <= length {
        return text;
    }
    let short: String = text.chars().take(length - 1).collect();
    format!("{}…", short.trim_end())
}

/**
 * @name decode_entities
 * @description Turns the HTML codes for characters into those characters. Unknown codes stay as they are.
 *
 * @example
 * assert_eq!(decode_entities("Salt &amp; pepper"), "Salt & pepper");
 */
pub fn decode_entities(text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        decoded.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest
            .bytes()
            .take(ENTITY_LENGTH)
            .position(|byte| byte == b';');
        match end.and_then(|end| Some((entity(&rest[1..end])?, end + 1))) {
            Some((letter, used)) => {
                decoded.push(letter);
                rest = &rest[used..];
            }
            None => {
                decoded.push('&');
                rest = &rest[1..];
            }
        }
    }
    decoded.push_str(rest);
    decoded
}

fn entity(name: &str) -> Option<char> {
    if let Some(code) = name.strip_prefix('#') {
        let number = match code.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => code.parse::<u32>(),
        };
        return char::from_u32(number.ok()?).filter(|letter| *letter != '\0');
    }
    Some(match name {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "hellip" => '…',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "euro" => '€',
        "pound" => '£',
        "agrave" => 'à',
        "aacute" => 'á',
        "acirc" => 'â',
        "atilde" => 'ã',
        "auml" => 'ä',
        "aring" => 'å',
        "ccedil" => 'ç',
        "egrave" => 'è',
        "eacute" => 'é',
        "ecirc" => 'ê',
        "euml" => 'ë',
        "iacute" => 'í',
        "icirc" => 'î',
        "iuml" => 'ï',
        "ntilde" => 'ñ',
        "oacute" => 'ó',
        "ocirc" => 'ô',
        "ouml" => 'ö',
        "oslash" => 'ø',
        "uacute" => 'ú',
        "ucirc" => 'û',
        "uuml" => 'ü',
        "szlig" => 'ß',
        "Auml" => 'Ä',
        "Eacute" => 'É',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        _ => return None,
    })
}

/**
 * @name resolve_address
 * @description The full address of something a page points to. Returns None for anything that is not http or https.
 *
 * @example
 * let picture = resolve_address("https://example.com/news/", "../a.jpg");
 */
pub fn resolve_address(page: &str, target: &str) -> Option<String> {
    let target = target.trim();
    let is_full = ["https://", "http://"].iter().any(|scheme| {
        target
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    if is_full {
        return Some(target.to_string());
    }
    let (scheme, rest) = page.split_once("://")?;
    if let Some(target) = target.strip_prefix("//") {
        return Some(format!("{scheme}://{target}"));
    }
    let start = target.split(['/', '?', '#']).next().unwrap_or_default();
    if target.is_empty() || start.contains(':') {
        return None;
    }
    let host = host_of(page);
    let path = rest[host.len()..]
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    if target.starts_with('?') {
        let path = if path.is_empty() { "/" } else { path };
        return Some(format!("{scheme}://{host}{path}{target}"));
    }
    let (target, query) = target.split_at(target.find(['?', '#']).unwrap_or(target.len()));
    let mut folders: Vec<&str> = Vec::new();
    if !target.starts_with('/') {
        folders.extend(path.split('/').skip(1));
        folders.pop();
    }
    for part in target.trim_start_matches('/').split('/') {
        match part {
            "." => {}
            ".." => {
                folders.pop();
            }
            name => folders.push(name),
        }
    }
    Some(format!("{scheme}://{host}/{}{query}", folders.join("/")))
}
