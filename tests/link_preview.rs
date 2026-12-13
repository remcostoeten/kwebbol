use std::net::IpAddr;

use kwebbol::link_preview::{decode_entities, first_link, is_public, read_page, resolve_address};

fn public(address: &str) -> bool {
    is_public(address.parse::<IpAddr>().expect("a valid address"))
}

#[test]
fn only_the_first_link_gets_a_preview() {
    assert_eq!(
        first_link("See https://a.example/x, or http://b.example"),
        Some("https://a.example/x")
    );
    assert_eq!(first_link("no link, only ftp://example.com"), None);
}

#[test]
fn reads_tags_in_any_order_and_quoting() {
    let page = read_page(
        "<html><head><title>Page title</title>
        <meta content='It&#39;s \"here\"' property='og:title'>
        <META NAME=description CONTENT=Short>
        <meta data-x property = \"og:image\" content = \"/a.jpg?w=1&amp;h=2\" />
        </head>",
    )
    .expect("the page has a title");
    assert_eq!(page.title, "It's \"here\"");
    assert_eq!(page.description, "Short");
    assert_eq!(page.picture.as_deref(), Some("/a.jpg?w=1&h=2"));
}

#[test]
fn falls_back_to_twitter_tags_and_the_page_title() {
    let page = read_page(
        "<title>\n  Plain &amp;\n simple </title>
        <meta property=\"og:title\" content=\"  \">
        <meta name=\"twitter:description\" content=\"From twitter\">
        <meta name=\"twitter:image\" content=\"https://example.com/b.png\">",
    )
    .expect("the page has a title");
    assert_eq!(page.title, "Plain & simple");
    assert_eq!(page.description, "From twitter");
    assert_eq!(page.picture.as_deref(), Some("https://example.com/b.png"));
}

#[test]
fn comments_scripts_and_drawings_are_not_read() {
    let page = read_page(
        "<!-- <title>Comment</title> -->
        <script>var a = '<meta property=\"og:title\" content=\"Script\">';</script>
        <body><svg><title>Icon</title></svg>
        <meta property=\"og:title\" content=\"Real\"></body>",
    )
    .expect("the page has a title");
    assert_eq!(page.title, "Real");
    assert_eq!(
        read_page("<body><svg><title>Icon</title></svg></body>"),
        None
    );
}

#[test]
fn broken_pages_do_not_fail() {
    for html in [
        "",
        "<",
        "<meta",
        "<meta content",
        "<meta content=",
        "<meta content=\"é",
        "<!--",
        "<é>",
        "<title",
        "<script>",
        "<meta =é '>",
    ] {
        assert_eq!(read_page(html), None, "{html}");
    }
    assert_eq!(
        read_page("<title>Open é").map(|page| page.title).as_deref(),
        Some("Open é")
    );
    assert_eq!(read_page("<title>caf\u{fffd}</title>"), None);
}

#[test]
fn long_titles_are_shortened() {
    let page =
        read_page(&format!("<title>{}</title>", "é".repeat(500))).expect("the page has a title");
    assert_eq!(page.title.chars().count(), 200);
    assert!(page.title.ends_with('…'));
}

#[test]
fn entities_become_characters_once() {
    assert_eq!(
        decode_entities("&lt;b&gt; &euro;5 caf&eacute; &#233;&#xE9;"),
        "<b> €5 café éé"
    );
    assert_eq!(decode_entities("&amp;lt;"), "&lt;");
    assert_eq!(
        decode_entities("a & b &unknown; &#0; &#xD800; &"),
        "a & b &unknown; &#0; &#xD800; &"
    );
    assert_eq!(decode_entities("&é;&"), "&é;&");
}

#[test]
fn picture_links_follow_the_page() {
    let page = "https://example.com/news/today/index.html?x=/1";
    for (target, expected) in [
        ("http://other.org/a.jpg", "http://other.org/a.jpg"),
        ("//cdn.example.com/a.jpg", "https://cdn.example.com/a.jpg"),
        ("/a.jpg", "https://example.com/a.jpg"),
        ("a.jpg?v=1:2", "https://example.com/news/today/a.jpg?v=1:2"),
        (" ../a.jpg ", "https://example.com/news/a.jpg"),
        ("../../../../a.jpg", "https://example.com/a.jpg"),
        ("?photo", "https://example.com/news/today/index.html?photo"),
    ] {
        assert_eq!(resolve_address(page, target).as_deref(), Some(expected));
    }
    assert_eq!(
        resolve_address("https://example.com", "a.jpg").as_deref(),
        Some("https://example.com/a.jpg")
    );
    for target in ["", "data:image/png;base64,AAAA", "file:///etc/passwd"] {
        assert_eq!(resolve_address(page, target), None);
    }
}

#[test]
fn public_addresses_are_allowed() {
    for address in [
        "93.184.215.14",
        "100.63.0.1",
        "172.32.0.1",
        "2606:4700::1111",
        "::ffff:8.8.8.8",
        "64:ff9b::808:808",
    ] {
        assert!(public(address), "{address}");
    }
}

#[test]
fn local_addresses_are_refused() {
    for address in [
        "0.0.0.0",
        "0.1.2.3",
        "10.0.0.1",
        "100.64.0.1",
        "100.127.255.255",
        "127.0.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "192.168.1.1",
        "198.18.0.1",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::127.0.0.1",
        "::ffff:127.0.0.1",
        "::ffff:192.168.1.1",
        "64:ff9b::a00:1",
        "64:ff9b:1::1",
        "2002:7f00:1::",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "fec0::1",
        "ff02::1",
    ] {
        assert!(!public(address), "{address}");
    }
}
