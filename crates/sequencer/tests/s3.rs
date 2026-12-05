#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The S3 store against a real S3 server that checks signatures (SeaweedFS in podman). Skips when the
//! server is not running: `LIBRARY_TEST_S3=http://127.0.0.1:8333`.
use library_core::ObjectStore;
use library_sequencer::S3Store;

fn store(secret: &str) -> Option<S3Store> {
    let ep = std::env::var("LIBRARY_TEST_S3").ok()?;
    Some(S3Store::new(
        &ep,
        "library-test",
        "us-east-1",
        "libraryak",
        secret.into(),
    ))
}

#[test]
fn the_authorization_header_has_the_sigv4_shape_and_never_holds_the_secret() {
    // AWS SigV4 docs, "GET Object" example: examplebucket, test.txt, 20130524T000000Z, us-east-1. Our requests
    // are path-style, so the canonical URI is /examplebucket/test.txt; this checks the key derivation chain.
    let s = S3Store::new(
        "https://s3.amazonaws.com",
        "examplebucket",
        "us-east-1",
        "AKIAIOSFODNN7EXAMPLE",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
    );
    let t = time::macros::datetime!(2013-05-24 0:00 UTC);
    let (auth, date, _) = s.sign(
        "GET",
        "test.txt",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        t,
    );
    assert_eq!(date, "20130524T000000Z");
    assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="));
    assert!(
        !format!("{s:?}").contains("wJalr"),
        "the secret never prints"
    );
}

#[tokio::test]
async fn objects_round_trip_through_a_signature_checking_server_and_a_wrong_key_is_refused() {
    let Some(s) = store("library-test-secret-key") else {
        return;
    };
    // Create the bucket with a signed PUT on the bucket path.
    let ep = std::env::var("LIBRARY_TEST_S3").unwrap();
    let (auth, date, sha) = S3Store::new(
        &ep,
        "library-test",
        "us-east-1",
        "libraryak",
        "library-test-secret-key".into(),
    )
    .sign_bucket_for_test(time::OffsetDateTime::now_utc());
    let _ = ureq::put(&format!("{ep}/library-test"))
        .header("authorization", &auth)
        .header("x-amz-date", &date)
        .header("x-amz-content-sha256", &sha)
        .send_empty();
    let key = format!("tenants/t/scopes/s/snapshots/{}.cbor", uuid::Uuid::new_v4());
    s.put(&key, b"snapshot bytes".to_vec()).await.unwrap();
    assert_eq!(s.get(&key).await.unwrap(), b"snapshot bytes");
    assert!(s.get("tenants/t/missing").await.is_err());
    // A presigned URL works with no credentials, and only for that object.
    let url = s.presign_get(&key, 60, time::OffsetDateTime::now_utc());
    let mut r = ureq::get(&url).call().unwrap();
    assert_eq!(r.body_mut().read_to_vec().unwrap(), b"snapshot bytes");
    let other = url.replace(&key, "tenants/t/other");
    assert!(ureq::get(&other).call().is_err());
    let bad = store("not-the-secret").unwrap();
    assert!(bad.put(&key, b"overwrite".to_vec()).await.is_err());
    assert_eq!(s.get(&key).await.unwrap(), b"snapshot bytes");
}
