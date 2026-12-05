//! Signature checks for the three schemes ingest accepts. Each returns only a reason code, never the
//! signature, the secret or any of the body. Comparisons are constant time (`Mac::verify_slice`).
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// How far a signed timestamp may be from our clock, in seconds. Slack and Standard Webhooks both use five minutes.
pub const WINDOW_SECS: i64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyError {
    /// A required header is missing or not in the expected format.
    Malformed,
    BadSignature,
    /// The signature is valid but the timestamp is outside the window (a replay, or a clock far off).
    Stale,
}

fn mac(key: &[u8]) -> Result<HmacSha256, VerifyError> {
    HmacSha256::new_from_slice(key).map_err(|_| VerifyError::Malformed)
}

/// GitHub: `X-Hub-Signature-256: sha256=<hex of HMAC-SHA256(secret, body)>`. GitHub sends no timestamp,
/// so replays are stopped by the dedupe key (`X-GitHub-Delivery`), not here.
pub fn github(secret: &[u8], body: &[u8], header: Option<&str>) -> Result<(), VerifyError> {
    let hex_sig = header
        .and_then(|h| h.strip_prefix("sha256="))
        .ok_or(VerifyError::Malformed)?;
    let sig = hex::decode(hex_sig).map_err(|_| VerifyError::Malformed)?;
    let mut m = mac(secret)?;
    m.update(body);
    m.verify_slice(&sig).map_err(|_| VerifyError::BadSignature)
}

fn within_window(ts: i64, now: i64) -> bool {
    ts.checked_sub(now).is_some_and(|d| d.abs() <= WINDOW_SECS)
}

/// Slack: `v0=<hex of HMAC-SHA256(signing_secret, "v0:{timestamp}:{body}")>` with the timestamp in
/// `X-Slack-Request-Timestamp`. The signature is checked before the window, so a stale request with a bad
/// signature is a forgery, not merely old.
pub fn slack(
    secret: &[u8],
    timestamp: Option<&str>,
    signature: Option<&str>,
    body: &[u8],
    now: i64,
) -> Result<(), VerifyError> {
    let ts_str = timestamp.ok_or(VerifyError::Malformed)?;
    let ts: i64 = ts_str.parse().map_err(|_| VerifyError::Malformed)?;
    let hex_sig = signature
        .and_then(|h| h.strip_prefix("v0="))
        .ok_or(VerifyError::Malformed)?;
    let sig = hex::decode(hex_sig).map_err(|_| VerifyError::Malformed)?;
    let mut m = mac(secret)?;
    m.update(b"v0:");
    m.update(ts_str.as_bytes());
    m.update(b":");
    m.update(body);
    m.verify_slice(&sig)
        .map_err(|_| VerifyError::BadSignature)?;
    if within_window(ts, now) {
        Ok(())
    } else {
        Err(VerifyError::Stale)
    }
}

/// Standard Webhooks: `webhook-signature: v1,<base64>` (several, space separated, during key rotation) over
/// `"{webhook-id}.{webhook-timestamp}.{body}"`. A secret stored as `whsec_<base64>` is decoded first.
pub fn standard_webhooks(
    secret: &[u8],
    id: Option<&str>,
    timestamp: Option<&str>,
    signature_header: Option<&str>,
    body: &[u8],
    now: i64,
) -> Result<(), VerifyError> {
    let (id, ts_str, header) = match (id, timestamp, signature_header) {
        (Some(i), Some(t), Some(s)) => (i, t, s),
        _ => return Err(VerifyError::Malformed),
    };
    let ts: i64 = ts_str.parse().map_err(|_| VerifyError::Malformed)?;
    let key: Vec<u8> = match secret.strip_prefix(b"whsec_") {
        Some(b64) => STANDARD.decode(b64).map_err(|_| VerifyError::Malformed)?,
        None => secret.to_vec(),
    };
    let mut matched = false;
    for part in header.split(' ') {
        let Some(b64) = part.strip_prefix("v1,") else {
            continue;
        };
        let Ok(sig) = STANDARD.decode(b64) else {
            continue;
        };
        let mut m = mac(&key)?;
        m.update(id.as_bytes());
        m.update(b".");
        m.update(ts_str.as_bytes());
        m.update(b".");
        m.update(body);
        matched |= m.verify_slice(&sig).is_ok();
    }
    if !matched {
        return Err(VerifyError::BadSignature);
    }
    if within_window(ts, now) {
        Ok(())
    } else {
        Err(VerifyError::Stale)
    }
}
