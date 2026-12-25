use std::time::Duration;

use whatsapp_rust::pair_code::PairCodeRejection;
use whatsapp_rust::types::events::{ConnectFailureReason, Event, TempBanReason};

const OUTDATED: &str =
    "WhatsApp no longer accepts this version of Kwebbol. Install the newest version of Kwebbol, then open it again.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Stops(String),
    Passes(String),
}

/**
 * @name failure
 * @description Says what to tell the user about a connection event, and whether reconnecting can still help.
 *
 * @example
 * if let Some(Failure::Stops(message)) = failure(&event) { println!("{message}"); }
 */
pub fn failure(event: &Event) -> Option<Failure> {
    let failure = match event {
        Event::StreamReplaced(_) => Failure::Stops(
            "Another app or computer took over this link, so Kwebbol stopped. Close it there, then try again."
                .to_string(),
        ),
        Event::TemporaryBan(ban) => Failure::Stops(format!(
            "WhatsApp blocked your account for {} because {}. Wait until then, then try again.",
            wait_time(ban.expire),
            ban_cause(&ban.code)
        )),
        Event::ClientOutdated(_) => Failure::Stops(OUTDATED.to_string()),
        Event::ConnectFailure(failed) if failed.reason.should_reconnect() => Failure::Passes(
            "WhatsApp has a problem on its side. Kwebbol keeps trying, you do not need to do anything.".to_string(),
        ),
        Event::ConnectFailure(failed) => Failure::Stops(refusal(failed.reason)),
        Event::StreamError(error) if error.code == "429" => {
            Failure::Passes("WhatsApp asked Kwebbol to slow down. It reconnects by itself after a wait.".to_string())
        }
        Event::StreamError(_) => Failure::Passes(
            "WhatsApp reported a problem with the connection. Kwebbol reconnects by itself if needed.".to_string(),
        ),
        Event::PairError(_) => Failure::Passes(
            "Linking did not work. Check that your phone is online, then try linking again.".to_string(),
        ),
        Event::QrScannedWithoutMultidevice(_) => Failure::Passes(
            "Your phone cannot link devices yet. Update WhatsApp on your phone, then scan the code again.".to_string(),
        ),
        _ => return None,
    };
    Some(failure)
}

/**
 * @name link_code_problem
 * @description Says why there is no code to link with a phone number, and what to do about it.
 *
 * @example
 * let shown = link_code_problem(None);
 */
pub fn link_code_problem(rejection: Option<PairCodeRejection>) -> &'static str {
    match rejection {
        Some(PairCodeRejection::FeatureNotAvailable) => {
            "Linking with a phone number is not available for this account. Use the QR code instead."
        }
        Some(rejection) if rejection.is_throttled() => {
            "WhatsApp did not give a code. Check the number, wait a few minutes, then try again."
        }
        _ => "Could not get a code. Check the number and your internet connection, then try again.",
    }
}

fn wait_time(wait: Duration) -> String {
    let minutes = wait.as_secs().div_ceil(60).max(1);
    let (count, unit) = match minutes {
        0..=119 => (minutes, "minute"),
        120..=2879 => (minutes.div_ceil(60), "hour"),
        _ => (minutes.div_ceil(24 * 60), "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural}")
}

fn ban_cause(code: &TempBanReason) -> &'static str {
    match code {
        TempBanReason::SentToTooManyPeople => "too many messages went to people who do not have your number saved",
        TempBanReason::BlockedByUsers => "too many people blocked you",
        TempBanReason::CreatedTooManyGroups => {
            "too many groups were made with people who do not have your number saved"
        }
        TempBanReason::SentTooManySameMessage => "the same message went to too many people",
        TempBanReason::BroadcastList => "too many messages went to a broadcast list",
        _ => "it saw use that breaks its terms",
    }
}

fn refusal(reason: ConnectFailureReason) -> String {
    match reason {
        ConnectFailureReason::TempBanned => {
            "WhatsApp blocked your account for a while. Wait a few hours, then try again.".to_string()
        }
        ConnectFailureReason::BadUserAgent | ConnectFailureReason::ClientUnknown => OUTDATED.to_string(),
        other => format!(
            "WhatsApp refused the connection (code {}). Try again later, and update Kwebbol if it keeps happening.",
            other.code()
        ),
    }
}
