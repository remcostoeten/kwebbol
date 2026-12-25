use kwebbol::links::{find_links, invite_code};

fn links(text: &str) -> Vec<&str> {
    find_links(text)
        .into_iter()
        .map(|range| &text[range])
        .collect()
}

#[test]
fn finds_http_and_https_links() {
    assert_eq!(
        links("Look at https://example.com/a?b=1 and http://test.org"),
        ["https://example.com/a?b=1", "http://test.org"]
    );
    assert_eq!(links("HTTPS://Example.com"), ["HTTPS://Example.com"]);
}

#[test]
fn punctuation_after_a_link_is_left_out() {
    assert_eq!(links("Go to https://example.com."), ["https://example.com"]);
    assert_eq!(links("https://example.com, then"), ["https://example.com"]);
    assert_eq!(
        links("Really? https://example.com/x?!"),
        ["https://example.com/x"]
    );
    assert_eq!(links("\"https://example.com\""), ["https://example.com"]);
    assert_eq!(links("(see https://example.com)"), ["https://example.com"]);
    assert_eq!(links("*https://example.com*"), ["https://example.com"]);
}

#[test]
fn brackets_that_belong_to_the_link_stay() {
    assert_eq!(
        links("https://en.wikipedia.org/wiki/Rust_(programming_language)."),
        ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
    );
}

#[test]
fn text_that_is_not_a_link_is_skipped() {
    assert!(links("no links here").is_empty());
    assert!(links("https:// alone").is_empty());
    assert!(links("ftp://example.com").is_empty());
    assert!(links("xhttps://example.com").is_empty());
    assert!(links("https://.").is_empty());
}

#[test]
fn links_next_to_emoji_and_accents_keep_their_bounds() {
    let text = "Café 😀https://example.com/é 👍";
    assert_eq!(links(text), ["https://example.com/é"]);
}

#[test]
fn a_group_invite_link_gives_its_code() {
    for link in [
        "https://chat.whatsapp.com/AbC123xyz",
        "http://chat.whatsapp.com/AbC123xyz/",
        "https://Chat.WhatsApp.com/invite/AbC123xyz?mode=wwt",
    ] {
        assert_eq!(invite_code(link), Some("AbC123xyz"), "{link}");
    }
}

#[test]
fn other_links_are_no_group_invite() {
    for link in [
        "https://chat.whatsapp.com/",
        "https://chat.whatsapp.com/channel/AbC123",
        "https://example.com/chat.whatsapp.com/AbC123",
        "https://chat.whatsapp.com.example.com/AbC123",
        "/home/me/chat.whatsapp.com",
    ] {
        assert_eq!(invite_code(link), None, "{link}");
    }
}
