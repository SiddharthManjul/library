#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Signature schemes against published or independently computed vectors.
use library_ingest::verify::{self, VerifyError, WINDOW_SECS};

// GitHub's documented example.
const GH_SECRET: &[u8] = b"It's a Secret to Everybody";
const GH_BODY: &[u8] = b"Hello, World!";
const GH_SIG: &str = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";

#[test]
fn github_accepts_the_documented_vector() {
    assert_eq!(verify::github(GH_SECRET, GH_BODY, Some(GH_SIG)), Ok(()));
}

#[test]
fn github_rejects_a_changed_body_secret_or_signature() {
    let bad = Err(VerifyError::BadSignature);
    assert_eq!(
        verify::github(GH_SECRET, b"Hello, World?", Some(GH_SIG)),
        bad
    );
    assert_eq!(
        verify::github(b"another secret", GH_BODY, Some(GH_SIG)),
        bad
    );
    let mut flipped = GH_SIG.to_string();
    flipped.replace_range(flipped.len() - 1.., "6");
    assert_eq!(verify::github(GH_SECRET, GH_BODY, Some(&flipped)), bad);
}

#[test]
fn github_rejects_missing_or_malformed_headers() {
    let m = Err(VerifyError::Malformed);
    assert_eq!(verify::github(GH_SECRET, GH_BODY, None), m);
    assert_eq!(verify::github(GH_SECRET, GH_BODY, Some("sha1=abcd")), m);
    assert_eq!(verify::github(GH_SECRET, GH_BODY, Some("sha256=zz")), m);
    assert_eq!(
        verify::github(GH_SECRET, GH_BODY, Some("sha256=")),
        Err(VerifyError::BadSignature)
    );
}

// Computed independently with Python's hmac module.
const SL_SECRET: &[u8] = b"8f742231b10e8888abcd99yyyzzz85a5";
const SL_BODY: &[u8] = br#"{"type":"event_callback"}"#;
const SL_TS: &str = "1531420618";
const SL_SIG: &str = "v0=5025a102182f11161096c0dc2fc26d579158446c928c56fabda14fecd7be4a08";
const SL_NOW: i64 = 1_531_420_618;

#[test]
fn slack_accepts_a_fresh_signed_request() {
    assert_eq!(
        verify::slack(SL_SECRET, Some(SL_TS), Some(SL_SIG), SL_BODY, SL_NOW),
        Ok(())
    );
    assert_eq!(
        verify::slack(
            SL_SECRET,
            Some(SL_TS),
            Some(SL_SIG),
            SL_BODY,
            SL_NOW + WINDOW_SECS
        ),
        Ok(()),
        "the edge of the window is inside it"
    );
}

#[test]
fn slack_rejects_old_and_future_timestamps_even_with_a_valid_signature() {
    for now in [SL_NOW + WINDOW_SECS + 1, SL_NOW - WINDOW_SECS - 1] {
        assert_eq!(
            verify::slack(SL_SECRET, Some(SL_TS), Some(SL_SIG), SL_BODY, now),
            Err(VerifyError::Stale)
        );
    }
}

#[test]
fn slack_signature_covers_the_timestamp_and_the_body() {
    let bad = Err(VerifyError::BadSignature);
    // Moving the timestamp forward to look fresh breaks the signature.
    assert_eq!(
        verify::slack(SL_SECRET, Some("1531420619"), Some(SL_SIG), SL_BODY, SL_NOW),
        bad
    );
    assert_eq!(
        verify::slack(SL_SECRET, Some(SL_TS), Some(SL_SIG), b"{}", SL_NOW),
        bad
    );
    assert_eq!(
        verify::slack(b"other", Some(SL_TS), Some(SL_SIG), SL_BODY, SL_NOW),
        bad
    );
}

#[test]
fn slack_rejects_missing_headers_and_extreme_timestamps() {
    let m = Err(VerifyError::Malformed);
    assert_eq!(
        verify::slack(SL_SECRET, None, Some(SL_SIG), SL_BODY, SL_NOW),
        m
    );
    assert_eq!(
        verify::slack(SL_SECRET, Some(SL_TS), None, SL_BODY, SL_NOW),
        m
    );
    assert_eq!(
        verify::slack(SL_SECRET, Some("soon"), Some(SL_SIG), SL_BODY, SL_NOW),
        m
    );
    // An absurd timestamp must not overflow the window arithmetic.
    let huge = i64::MIN.to_string();
    assert!(verify::slack(SL_SECRET, Some(&huge), Some(SL_SIG), SL_BODY, SL_NOW).is_err());
}

// The Standard Webhooks reference example.
const SW_SECRET: &[u8] = b"whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
const SW_ID: &str = "msg_p5jXN8AQM9LWM0D4loKWxJek";
const SW_TS: &str = "1614265330";
const SW_BODY: &[u8] = br#"{"test": 2432232314}"#;
const SW_SIG: &str = "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=";
const SW_NOW: i64 = 1_614_265_330;

#[test]
fn standard_webhooks_accepts_the_reference_vector() {
    assert_eq!(
        verify::standard_webhooks(
            SW_SECRET,
            Some(SW_ID),
            Some(SW_TS),
            Some(SW_SIG),
            SW_BODY,
            SW_NOW
        ),
        Ok(())
    );
}

#[test]
fn standard_webhooks_accepts_any_listed_signature_during_rotation() {
    let two = format!("v1,AAAA {SW_SIG}");
    assert_eq!(
        verify::standard_webhooks(
            SW_SECRET,
            Some(SW_ID),
            Some(SW_TS),
            Some(&two),
            SW_BODY,
            SW_NOW
        ),
        Ok(())
    );
}

#[test]
fn standard_webhooks_rejects_forgeries_stale_and_missing() {
    let f = |id, ts, sig, body: &[u8], now| {
        verify::standard_webhooks(SW_SECRET, id, ts, sig, body, now)
    };
    assert_eq!(
        f(Some(SW_ID), Some(SW_TS), Some(SW_SIG), b"{}", SW_NOW),
        Err(VerifyError::BadSignature)
    );
    assert_eq!(
        f(
            Some("msg_other"),
            Some(SW_TS),
            Some(SW_SIG),
            SW_BODY,
            SW_NOW
        ),
        Err(VerifyError::BadSignature)
    );
    assert_eq!(
        f(Some(SW_ID), Some(SW_TS), Some("v2,abc"), SW_BODY, SW_NOW),
        Err(VerifyError::BadSignature)
    );
    assert_eq!(
        f(
            Some(SW_ID),
            Some(SW_TS),
            Some(SW_SIG),
            SW_BODY,
            SW_NOW + WINDOW_SECS + 1
        ),
        Err(VerifyError::Stale)
    );
    assert_eq!(
        f(None, Some(SW_TS), Some(SW_SIG), SW_BODY, SW_NOW),
        Err(VerifyError::Malformed)
    );
    assert_eq!(
        f(Some(SW_ID), Some("x"), Some(SW_SIG), SW_BODY, SW_NOW),
        Err(VerifyError::Malformed)
    );
}
