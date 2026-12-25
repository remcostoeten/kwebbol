use std::time::Duration;

use kwebbol::connection::{Failure, failure, link_code_problem};
use whatsapp_rust::pair_code::PairCodeRejection;
use whatsapp_rust::types::events::{
    ConnectFailure, ConnectFailureReason, Event, StreamError, StreamReplaced, TempBanReason, TemporaryBan,
};

fn stops(event: Event) -> String {
    match failure(&event) {
        Some(Failure::Stops(message)) => message,
        other => panic!("expected the connection to stop, got {other:?}"),
    }
}

fn passes(event: Event) -> String {
    match failure(&event) {
        Some(Failure::Passes(message)) => message,
        other => panic!("expected a passing problem, got {other:?}"),
    }
}

fn ban(seconds: u64) -> Event {
    Event::TemporaryBan(Box::new(
        TemporaryBan::builder()
            .code(TempBanReason::BlockedByUsers)
            .expire(Duration::from_secs(seconds))
            .build(),
    ))
}

fn refused(reason: ConnectFailureReason) -> Event {
    Event::ConnectFailure(ConnectFailure::builder().reason(reason).build())
}

#[test]
fn a_replaced_session_stops_reconnecting() {
    assert!(stops(Event::StreamReplaced(StreamReplaced::builder().build())).contains("try again"));
}

#[test]
fn a_ban_says_how_long_it_lasts_and_why() {
    let message = stops(ban(3 * 86_400));
    assert!(message.contains("3 days"), "{message}");
    assert!(message.contains("too many people blocked you"), "{message}");
    assert!(stops(ban(90)).contains("2 minutes"));
    assert!(stops(ban(3 * 3_600)).contains("3 hours"));
}

#[test]
fn a_refused_connection_stops_unless_the_server_is_at_fault() {
    assert!(stops(refused(ConnectFailureReason::Generic)).contains("code 400"));
    assert!(stops(refused(ConnectFailureReason::BadUserAgent)).contains("newest version"));
    passes(refused(ConnectFailureReason::ServiceUnavailable));
    passes(refused(ConnectFailureReason::InternalServerError));
}

#[test]
fn a_rate_limit_passes_by_itself() {
    let event = Event::StreamError(StreamError::builder().code("429".to_string()).build());
    assert!(passes(event).contains("slow down"));
}

#[test]
fn a_refused_linking_code_says_what_to_do() {
    assert!(link_code_problem(Some(PairCodeRejection::FeatureNotAvailable)).contains("QR code"));
    assert!(link_code_problem(Some(PairCodeRejection::RateOverlimit)).contains("wait a few minutes"));
    assert!(link_code_problem(None).contains("try again"));
}
