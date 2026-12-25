use std::ops::Range;

const SCHEMES: [&str; 2] = ["https://", "http://"];
const INVITE_HOST: &str = "chat.whatsapp.com";
const TRAILING: &[char] = &['.', ',', ';', ':', '!', '?', '\'', '"', '*', '~'];

/**
 * @name find_links
 * @description Finds the http and https links in a message, leaving out punctuation that follows a link.
 *
 * @example
 * assert_eq!(find_links("See https://example.com."), vec![4..23]);
 */
pub fn find_links(text: &str) -> Vec<Range<usize>> {
    let mut links = Vec::new();
    let mut ix = 0;
    while ix < text.len() {
        let rest = &text[ix..];
        let scheme = SCHEMES.iter().find(|scheme| {
            rest.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        });
        let starts_word = text[..ix]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        if let Some(scheme) = scheme
            && starts_word
        {
            let end = ix
                + rest
                    .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
                    .unwrap_or(rest.len());
            let end = ix + trim_end(&text[ix..end]).len();
            if end > ix + scheme.len()
                && text[ix + scheme.len()..end]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric)
            {
                links.push(ix..end);
                ix = end;
                continue;
            }
        }
        ix += rest.chars().next().map_or(1, char::len_utf8);
    }
    links
}

/**
 * @name invite_code
 * @description The code in a link that invites you to a group, or nothing when it is another link.
 *
 * @example
 * assert_eq!(invite_code("https://chat.whatsapp.com/AbC123"), Some("AbC123"));
 */
pub fn invite_code(link: &str) -> Option<&str> {
    let (scheme, rest) = link.split_once("://")?;
    let web = ["https", "http"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web));
    let (host, path) = rest.split_once('/')?;
    if !web || !host.eq_ignore_ascii_case(INVITE_HOST) {
        return None;
    }
    let path = path.strip_prefix("invite/").unwrap_or(path);
    let code = path.split(['?', '#']).next()?.trim_end_matches('/');
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    (!code.is_empty() && code.chars().all(plain)).then_some(code)
}

fn trim_end(link: &str) -> &str {
    let mut link = link;
    loop {
        let Some(last) = link.chars().next_back() else {
            return link;
        };
        let open = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        let unbalanced =
            open.is_some_and(|open| link.matches(open).count() < link.matches(last).count());
        if TRAILING.contains(&last) || unbalanced {
            link = &link[..link.len() - last.len_utf8()];
        } else {
            return link;
        }
    }
}
