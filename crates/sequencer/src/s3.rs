//! `ObjectStore` on Cloudflare R2, or any S3-compatible store, signed with AWS Signature Version 4.
//! Path-style requests (`{endpoint}/{bucket}/{key}`); the secret key never leaves this struct.
use hmac::{Hmac, KeyInit, Mac};
use library_core::{BoxFuture, ErrorCode, LibraryError, ObjectStore};
use sha2::{Digest, Sha256};
use std::time::Duration;
use zeroize::Zeroizing;

pub struct S3Store {
    endpoint: String,
    bucket: String,
    region: String,
    access_key: String,
    secret_key: Zeroizing<String>,
}

impl std::fmt::Debug for S3Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "S3Store({}/{})", self.endpoint, self.bucket)
    }
}

fn hmac(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key)
        .unwrap_or_else(|_| unreachable!("HMAC takes any key length"));
    m.update(msg);
    m.finalize().into_bytes().to_vec()
}

/// RFC 3986 encoding as SigV4 wants it; `/` kept in paths.
fn enc(s: &str, keep_slash: bool) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (keep_slash && b == b'/')
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn stamp(now: time::OffsetDateTime) -> (String, String) {
    let fmt = time::macros::format_description!("[year][month][day]T[hour][minute][second]Z");
    let full = now.format(&fmt).unwrap_or_default();
    (full.clone(), full[..8].to_string())
}

impl S3Store {
    /// R2: `endpoint` is `https://<account>.r2.cloudflarestorage.com`, region `auto`.
    pub fn new(
        endpoint: &str,
        bucket: &str,
        region: &str,
        access_key: &str,
        secret_key: String,
    ) -> Self {
        Self {
            endpoint: endpoint.trim_end_matches('/').into(),
            bucket: bucket.into(),
            region: region.into(),
            access_key: access_key.into(),
            secret_key: Zeroizing::new(secret_key),
        }
    }

    fn host(&self) -> String {
        self.endpoint
            .split("://")
            .nth(1)
            .unwrap_or(&self.endpoint)
            .split('/')
            .next()
            .unwrap_or_default()
            .to_string()
    }

    fn path(&self, key: &str) -> String {
        format!("/{}/{}", enc(&self.bucket, false), enc(key, true))
    }

    fn signing_key(&self, date: &str) -> Vec<u8> {
        let k = hmac(
            format!("AWS4{}", self.secret_key.as_str()).as_bytes(),
            date.as_bytes(),
        );
        let k = hmac(&k, self.region.as_bytes());
        let k = hmac(&k, b"s3");
        hmac(&k, b"aws4_request")
    }

    /// Headers for one signed request: (authorization, x-amz-date, x-amz-content-sha256).
    pub fn sign(
        &self,
        method: &str,
        key: &str,
        payload_sha: &str,
        now: time::OffsetDateTime,
    ) -> (String, String, String) {
        let (amz_date, date) = stamp(now);
        let host = self.host();
        let canonical = format!(
            "{method}\n{}\n\nhost:{host}\nx-amz-content-sha256:{payload_sha}\nx-amz-date:{amz_date}\n\nhost;x-amz-content-sha256;x-amz-date\n{payload_sha}",
            self.path(key)
        );
        let scope = format!("{date}/{}/s3/aws4_request", self.region);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            hex::encode(Sha256::digest(canonical.as_bytes()))
        );
        let sig = hex::encode(hmac(&self.signing_key(&date), to_sign.as_bytes()));
        (
            format!(
                "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={sig}",
                self.access_key
            ),
            amz_date,
            payload_sha.to_string(),
        )
    }

    /// A GET URL that works without credentials until it expires (`sync.snapshot` hands these to nodes).
    pub fn presign_get(&self, key: &str, expires_secs: u32, now: time::OffsetDateTime) -> String {
        let (amz_date, date) = stamp(now);
        let scope = format!("{date}/{}/s3/aws4_request", self.region);
        let q = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={}&X-Amz-Date={amz_date}&X-Amz-Expires={}&X-Amz-SignedHeaders=host",
            enc(&format!("{}/{scope}", self.access_key), false),
            expires_secs.clamp(1, 3600)
        );
        let canonical = format!(
            "GET\n{}\n{q}\nhost:{}\n\nhost\nUNSIGNED-PAYLOAD",
            self.path(key),
            self.host()
        );
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            hex::encode(Sha256::digest(canonical.as_bytes()))
        );
        let sig = hex::encode(hmac(&self.signing_key(&date), to_sign.as_bytes()));
        format!(
            "{}{}?{q}&X-Amz-Signature={sig}",
            self.endpoint,
            self.path(key)
        )
    }

    /// Signs a PUT on the bucket itself (create bucket). Tests only.
    #[doc(hidden)]
    pub fn sign_bucket_for_test(&self, now: time::OffsetDateTime) -> (String, String, String) {
        let (amz_date, date) = stamp(now);
        let sha = hex::encode(Sha256::digest(b""));
        let canonical = format!(
            "PUT\n/{}\n\nhost:{}\nx-amz-content-sha256:{sha}\nx-amz-date:{amz_date}\n\nhost;x-amz-content-sha256;x-amz-date\n{sha}",
            enc(&self.bucket, false),
            self.host()
        );
        let scope = format!("{date}/{}/s3/aws4_request", self.region);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            hex::encode(Sha256::digest(canonical.as_bytes()))
        );
        let sig = hex::encode(hmac(&self.signing_key(&date), to_sign.as_bytes()));
        (
            format!(
                "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={sig}",
                self.access_key
            ),
            amz_date,
            sha,
        )
    }

    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .new_agent()
    }
}

fn unavailable() -> LibraryError {
    LibraryError::new(ErrorCode::Unavailable, "Storage is unavailable.")
}

impl ObjectStore for S3Store {
    fn download_url(&self, key: &str, expires_secs: u32) -> Option<String> {
        Some(self.presign_get(key, expires_secs, time::OffsetDateTime::now_utc()))
    }

    fn put<'a>(&'a self, key: &'a str, bytes: Vec<u8>) -> BoxFuture<'a, Result<(), LibraryError>> {
        Box::pin(async move {
            let sha = hex::encode(Sha256::digest(&bytes));
            let (auth, date, content) =
                self.sign("PUT", key, &sha, time::OffsetDateTime::now_utc());
            let url = format!("{}{}", self.endpoint, self.path(key));
            let status = tokio::task::spawn_blocking(move || {
                Self::agent()
                    .put(&url)
                    .header("authorization", &auth)
                    .header("x-amz-date", &date)
                    .header("x-amz-content-sha256", &content)
                    .send(&bytes[..])
                    .map(|r| r.status().as_u16())
            })
            .await
            .map_err(|_| unavailable())?
            .map_err(|_| unavailable())?;
            if (200..300).contains(&status) {
                Ok(())
            } else {
                Err(unavailable())
            }
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<u8>, LibraryError>> {
        Box::pin(async move {
            let empty = hex::encode(Sha256::digest(b""));
            let (auth, date, content) =
                self.sign("GET", key, &empty, time::OffsetDateTime::now_utc());
            let url = format!("{}{}", self.endpoint, self.path(key));
            tokio::task::spawn_blocking(move || {
                let mut r = Self::agent()
                    .get(&url)
                    .header("authorization", &auth)
                    .header("x-amz-date", &date)
                    .header("x-amz-content-sha256", &content)
                    .call()
                    .map_err(|_| unavailable())?;
                match r.status().as_u16() {
                    200 => r
                        .body_mut()
                        .with_config()
                        .limit(512 * 1024 * 1024)
                        .read_to_vec()
                        .map_err(|_| unavailable()),
                    404 => Err(LibraryError::new(ErrorCode::NotFound, "No such object.")),
                    _ => Err(unavailable()),
                }
            })
            .await
            .map_err(|_| unavailable())?
        })
    }
}
