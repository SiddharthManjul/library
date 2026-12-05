//! Development sign-in (until OAuth, P0-16): the server, started with `LIBRARY_DEV_SIGNIN=1`, makes the
//! member; this device registers its own keys with a signed proof and receives a normal session.
use crate::{
    device::DeviceKeys,
    keychain::SecretStore,
    link::{Link, Transport, now_secs},
    session::StoredSession,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use library_core::{ErrorCode, LibraryError, TenantId, UserId};
use serde_json::{Value, json};
use std::time::Duration;

fn unavailable() -> LibraryError {
    LibraryError::new(
        ErrorCode::Unavailable,
        "The server did not accept development sign-in. Is it running with LIBRARY_DEV_SIGNIN=1?",
    )
}

async fn post(url: String, body: Value) -> Result<Value, LibraryError> {
    tokio::task::spawn_blocking(move || {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .new_agent();
        let mut r = agent
            .post(&url)
            .send_json(&body)
            .map_err(|_| unavailable())?;
        if r.status().as_u16() != 200 {
            return Err(unavailable());
        }
        r.body_mut().read_json::<Value>().map_err(|_| unavailable())
    })
    .await
    .map_err(|_| unavailable())?
}

pub async fn sign_in<T: Transport>(
    link: &Link<T>,
    store: &dyn SecretStore,
    base: &str,
    email: &str,
    name: &str,
) -> Result<(), LibraryError> {
    if email.len() > 200 || !email.contains('@') || name.len() > 100 {
        return Err(LibraryError::new(
            ErrorCode::InvalidParams,
            "Enter an email address and a name.",
        ));
    }
    let base = base.trim_end_matches('/');
    let who = post(
        format!("{base}/v1/dev/sign-in"),
        json!({"email": email, "name": name}),
    )
    .await?;
    let parse = |k: &str| {
        who[k]
            .as_str()
            .and_then(|s| s.parse::<uuid::Uuid>().ok())
            .ok_or_else(unavailable)
    };
    let (tenant, user) = (TenantId(parse("tenant_id")?), UserId(parse("user_id")?));
    let keys = DeviceKeys::load_or_create(store).map_err(|_| {
        LibraryError::new(
            ErrorCode::Unavailable,
            "The secure storage on this computer could not be read or written.",
        )
    })?;
    let reg = keys.registration(tenant, user);
    let t = post(format!("{base}/v1/dev/register"), json!({
        "tenant_id": tenant.0, "user_id": user.0,
        "x25519_public": STANDARD.encode(reg.x25519_public), "ed25519_public": STANDARD.encode(reg.ed25519_public), "proof": STANDARD.encode(reg.proof),
    })).await?;
    let (Some(access), Some(refresh)) = (t["access"].as_str(), t["refresh"].as_str()) else {
        return Err(unavailable());
    };
    link.sign_in(StoredSession {
        tenant_id: tenant,
        user_id: user,
        access: access.into(),
        refresh: refresh.into(),
        access_expires_at: t["access_expires_at"].as_i64().unwrap_or(now_secs() + 600),
    })
    .await
}
