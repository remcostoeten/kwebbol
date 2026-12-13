use crate::links::find_links;

const SHORT_HOSTS: [&str; 4] = ["maps.app.goo.gl", "goo.gl", "g.co", "maps.apple"];
const PLACE_KEYS: [&str; 8] = ["query", "q", "coordinate", "ll", "destination", "daddr", "center", "sll"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub lat: f64,
    pub lng: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlaceProblem {
    Unreadable,
    ShortLink,
    NoCoordinates,
    OutOfRange,
}

impl PlaceProblem {
    /**
     * @name message
     * @description Says what is wrong with the typed location and what to do about it.
     *
     * @example
     * let help = PlaceProblem::ShortLink.message();
     */
    pub fn message(self) -> &'static str {
        match self {
            Self::Unreadable => {
                "Type coordinates such as 52.37, 4.89, or paste a link from Google Maps, Apple Maps or OpenStreetMap."
            }
            Self::ShortLink => {
                "This short link does not contain the coordinates. Open it in your browser and paste the long link from the address bar."
            }
            Self::NoCoordinates => {
                "This link does not contain coordinates. Choose the place on the map and copy the link again."
            }
            Self::OutOfRange => {
                "These coordinates do not exist. Latitude goes from -90 to 90 and longitude from -180 to 180."
            }
        }
    }
}

/**
 * @name parse_place
 * @description Reads the coordinates from typed text, a geo: link or a map link, without going online.
 *
 * @example
 * assert_eq!(parse_place("52.37, 4.89"), Ok(Place { lat: 52.37, lng: 4.89 }));
 */
pub fn parse_place(text: &str) -> Result<Place, PlaceProblem> {
    let text = text.trim();
    let links = find_links(text);
    let (lat, lng) = if let Some(link) = links.first() {
        from_link(&text[link.clone()])?
    } else if let Some(geo) = text.get(..4).filter(|start| start.eq_ignore_ascii_case("geo:")) {
        from_geo(&text[geo.len()..]).ok_or(PlaceProblem::NoCoordinates)?
    } else if let Some(pair) = pair(text) {
        pair
    } else {
        from_link(text)?
    };
    if (-90. ..=90.).contains(&lat) && (-180. ..=180.).contains(&lng) {
        Ok(Place { lat, lng })
    } else {
        Err(PlaceProblem::OutOfRange)
    }
}

fn from_geo(body: &str) -> Option<(f64, f64)> {
    let (coordinates, query) = body.split_once('?').unwrap_or((body, ""));
    let shown = first_two(coordinates.split(';').next().unwrap_or_default());
    let named = parameters(query)
        .into_iter()
        .find(|(key, _)| *key == "q")
        .and_then(|(_, value)| pair(value.split('(').next().unwrap_or_default()));
    named.or(shown)
}

fn from_link(link: &str) -> Result<(f64, f64), PlaceProblem> {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(end);
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if SHORT_HOSTS.contains(&host) || (host == "osm.org" && tail.starts_with("/go/")) {
        return Err(PlaceProblem::ShortLink);
    }
    let google = host.strip_prefix("maps.").unwrap_or(host).starts_with("google.");
    if !google && !matches!(host, "maps.apple.com" | "openstreetmap.org" | "osm.org") {
        return Err(PlaceProblem::Unreadable);
    }
    let (address, fragment) = tail.split_once('#').unwrap_or((tail, ""));
    let (path, query) = address.split_once('?').unwrap_or((address, ""));
    let path = decode(path);
    let parameters = parameters(query);
    pin(&path)
        .or_else(|| marker(&parameters))
        .or_else(|| {
            PLACE_KEYS.iter().find_map(|name| {
                let (_, value) = parameters.iter().find(|(key, _)| key == name)?;
                pair(value.strip_prefix("loc:").unwrap_or(value))
            })
        })
        .or_else(|| path.split('/').find_map(pair))
        .or_else(|| first_two(path.split_once("/@")?.1))
        .or_else(|| map_view(fragment))
        .ok_or(PlaceProblem::NoCoordinates)
}

fn pin(path: &str) -> Option<(f64, f64)> {
    let (_, rest) = path.rsplit_once("!3d")?;
    let (lat, rest) = rest.split_once("!4d")?;
    let lng = rest.split(['!', '/']).next()?;
    Some((number(lat)?, number(lng)?))
}

fn marker(parameters: &[(&str, String)]) -> Option<(f64, f64)> {
    let find = |name: &str| parameters.iter().find(|(key, _)| *key == name).and_then(|(_, value)| number(value));
    Some((find("mlat")?, find("mlon")?))
}

fn map_view(fragment: &str) -> Option<(f64, f64)> {
    let map = parameters(fragment).into_iter().find(|(key, _)| *key == "map")?.1;
    let mut parts = map.split('/').skip(1);
    Some((number(parts.next()?)?, number(parts.next()?)?))
}

fn parameters(query: &str) -> Vec<(&str, String)> {
    query
        .split('&')
        .filter_map(|part| part.split_once('='))
        .map(|(key, value)| (key, decode(value)))
        .collect()
}

fn first_two(text: &str) -> Option<(f64, f64)> {
    let mut parts = text.split([',', '/']);
    Some((number(parts.next()?)?, number(parts.next()?)?))
}

fn pair(text: &str) -> Option<(f64, f64)> {
    let text = text.trim().trim_start_matches('(').trim_end_matches(')');
    let parts: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ';')
        .map(|part| part.trim_matches(','))
        .filter(|part| !part.is_empty())
        .collect();
    match parts.as_slice() {
        [both] => {
            let (lat, lng) = both.split_once(',')?;
            Some((number(lat)?, number(lng)?))
        }
        [lat, lng] => Some((decimal(lat)?, decimal(lng)?)),
        _ => None,
    }
}

fn decimal(text: &str) -> Option<f64> {
    if text.contains('.') { number(text) } else { number(&text.replacen(',', ".", 1)) }
}

fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let plain = digits.starts_with(|c: char| c.is_ascii_digit()) && digits.chars().all(|c| c.is_ascii_digit() || c == '.');
    plain.then(|| text.parse().ok()).flatten()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        let escaped = (bytes[ix] == b'%')
            .then(|| text.get(ix + 1..ix + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                ix += 3;
            }
            None => {
                decoded.push(if bytes[ix] == b'+' { b' ' } else { bytes[ix] });
                ix += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}
