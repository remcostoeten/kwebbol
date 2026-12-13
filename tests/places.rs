use kwebbol::places::{Place, PlaceProblem, parse_place};

fn place(lat: f64, lng: f64) -> Result<Place, PlaceProblem> {
    Ok(Place { lat, lng })
}

#[test]
fn coordinates_are_read_in_the_ways_people_write_them() {
    for text in ["52.37, 4.89", "52.37,4.89", " 52.37 4.89 ", "52.37; 4.89", "(52.37, 4.89)", "52,37 4,89", "52,37, 4,89"] {
        assert_eq!(parse_place(text), place(52.37, 4.89), "{text}");
    }
    assert_eq!(parse_place("-33.86, +151.21"), place(-33.86, 151.21));
    assert_eq!(parse_place("52, 4"), place(52., 4.));
}

#[test]
fn geo_links_use_the_named_point_first() {
    assert_eq!(parse_place("geo:52.37,4.89"), place(52.37, 4.89));
    assert_eq!(parse_place("GEO:52.37,4.89,12;u=35?z=16"), place(52.37, 4.89));
    assert_eq!(parse_place("geo:0,0?q=52.37,4.89(Dam%20Square)"), place(52.37, 4.89));
}

#[test]
fn google_links_prefer_the_place_over_the_view() {
    for link in [
        "https://www.google.com/maps/@52.37,4.89,15z",
        "https://www.google.com/maps/place/Dam/@52.3,4.8,17z/data=!3m1!4b1!4m6!3m5!1s0x47:0x1!8m2!3d52.37!4d4.89!16s",
        "https://maps.google.com/?q=52.37,4.89",
        "https://maps.google.nl/maps?q=loc:52.37%2C4.89&z=15",
        "https://www.google.com/maps/search/?api=1&query=52.37%2C4.89",
        "https://www.google.com/maps/search/52.37,+4.89?entry=tts",
        "google.com/maps/place/52.37,4.89",
    ] {
        assert_eq!(parse_place(link), place(52.37, 4.89), "{link}");
    }
}

#[test]
fn apple_and_openstreetmap_links_are_read() {
    for link in [
        "https://maps.apple.com/?ll=52.37,4.89&q=Dam%20Square",
        "https://maps.apple.com/place?address=Dam&coordinate=52.37,4.89&name=Dam",
        "https://www.openstreetmap.org/?mlat=52.37&mlon=4.89#map=16/52.3/4.8",
        "https://www.openstreetmap.org/#map=16/52.37/4.89",
        "https://www.openstreetmap.org/node/1#map=16/52.37/4.89&layers=N",
        "See https://www.openstreetmap.org/#map=16/52.37/4.89.",
    ] {
        assert_eq!(parse_place(link), place(52.37, 4.89), "{link}");
    }
}

#[test]
fn every_problem_is_explained() {
    assert_eq!(parse_place(""), Err(PlaceProblem::Unreadable));
    assert_eq!(parse_place("Amsterdam"), Err(PlaceProblem::Unreadable));
    assert_eq!(parse_place("1, 2, 3"), Err(PlaceProblem::Unreadable));
    assert_eq!(parse_place("nan, inf"), Err(PlaceProblem::Unreadable));
    assert_eq!(parse_place("https://example.com/?q=52.37,4.89"), Err(PlaceProblem::Unreadable));
    assert_eq!(parse_place("https://maps.app.goo.gl/AbC123"), Err(PlaceProblem::ShortLink));
    assert_eq!(parse_place("https://maps.apple/p/AbC123"), Err(PlaceProblem::ShortLink));
    assert_eq!(parse_place("https://osm.org/go/0E6"), Err(PlaceProblem::ShortLink));
    assert_eq!(parse_place("https://www.google.com/maps/place/Dam"), Err(PlaceProblem::NoCoordinates));
    assert_eq!(parse_place("geo:here"), Err(PlaceProblem::NoCoordinates));
    assert_eq!(parse_place("91, 4"), Err(PlaceProblem::OutOfRange));
    assert_eq!(parse_place("52, 181"), Err(PlaceProblem::OutOfRange));
}
