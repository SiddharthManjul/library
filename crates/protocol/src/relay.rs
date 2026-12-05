//! Relay envelopes and results (`contracts/relay-job.schema.json`).
//! A job is sealed to the claiming device's X25519 key: ephemeral ECDH, SHA-256 key derivation over both
//! public keys and the job id, AES-256-GCM with the job id as associated data. A result is signed with the
//! device's Ed25519 key over the deterministic CBOR of every field except the signature.
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use library_core::state::canonical;
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const KDF_DOMAIN: &[u8] = b"library-relay-envelope-v1\0";
const SIG_DOMAIN: &[u8] = b"library-relay-result-v1\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeError {
    Malformed,
    /// Wrong key, wrong job id, or the bytes were changed.
    Open,
    BadSignature,
    Random,
}

fn key(shared: &[u8; 32], eph: &[u8; 32], device: &[u8; 32], job: Uuid) -> Zeroizing<[u8; 32]> {
    let mut h = Sha256::new();
    h.update(KDF_DOMAIN);
    h.update(shared);
    h.update(eph);
    h.update(device);
    h.update(job.as_bytes());
    Zeroizing::new(h.finalize().into())
}

/// Seals `plaintext` for one device. Output: ephemeral public key (32) || nonce (12) || ciphertext.
pub fn seal(
    device_public: &[u8; 32],
    job: Uuid,
    plaintext: &[u8],
) -> Result<Vec<u8>, EnvelopeError> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::fill(seed.as_mut()).map_err(|_| EnvelopeError::Random)?;
    let eph = StaticSecret::from(*seed);
    let eph_pub = PublicKey::from(&eph).to_bytes();
    let shared = Zeroizing::new(
        eph.diffie_hellman(&PublicKey::from(*device_public))
            .to_bytes(),
    );
    let k = key(&shared, &eph_pub, device_public, job);
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|_| EnvelopeError::Random)?;
    let ct = Aes256Gcm::new_from_slice(k.as_ref())
        .map_err(|_| EnvelopeError::Malformed)?
        .encrypt(
            &Nonce::try_from(nonce.as_slice()).map_err(|_| EnvelopeError::Malformed)?,
            Payload {
                msg: plaintext,
                aad: job.as_bytes(),
            },
        )
        .map_err(|_| EnvelopeError::Malformed)?;
    let mut out = Vec::with_capacity(44 + ct.len());
    out.extend(eph_pub);
    out.extend(nonce);
    out.extend(ct);
    Ok(out)
}

/// Opens an envelope with the device's X25519 secret.
pub fn open(
    device_secret: &StaticSecret,
    job: Uuid,
    envelope: &[u8],
) -> Result<Zeroizing<Vec<u8>>, EnvelopeError> {
    if envelope.len() < 44 + 16 {
        return Err(EnvelopeError::Malformed);
    }
    let eph_pub: [u8; 32] = envelope[..32]
        .try_into()
        .map_err(|_| EnvelopeError::Malformed)?;
    let device_pub = PublicKey::from(device_secret).to_bytes();
    let shared = Zeroizing::new(
        device_secret
            .diffie_hellman(&PublicKey::from(eph_pub))
            .to_bytes(),
    );
    let k = key(&shared, &eph_pub, &device_pub, job);
    Aes256Gcm::new_from_slice(k.as_ref())
        .map_err(|_| EnvelopeError::Malformed)?
        .decrypt(
            &Nonce::try_from(&envelope[32..44]).map_err(|_| EnvelopeError::Malformed)?,
            Payload {
                msg: &envelope[44..],
                aad: job.as_bytes(),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| EnvelopeError::Open)
}

/// The bytes a result's signature covers: the result object without `signature`, canonical CBOR.
pub fn result_message(result: &Value) -> Result<Vec<u8>, EnvelopeError> {
    let mut v = result.clone();
    v.as_object_mut()
        .ok_or(EnvelopeError::Malformed)?
        .remove("signature");
    let body = canonical(&v).map_err(|_| EnvelopeError::Malformed)?;
    Ok([SIG_DOMAIN, &body].concat())
}

/// Adds `signature` to a result object.
pub fn sign_result(key: &SigningKey, mut result: Value) -> Result<Value, EnvelopeError> {
    let sig = key.sign(&result_message(&result)?).to_bytes();
    result
        .as_object_mut()
        .ok_or(EnvelopeError::Malformed)?
        .insert(
            "signature".into(),
            Value::String(URL_SAFE_NO_PAD.encode(sig)),
        );
    Ok(result)
}

/// Checks a signed result against the device's Ed25519 public key.
pub fn verify_result(signing_public: &[u8; 32], result: &Value) -> Result<(), EnvelopeError> {
    let sig = result
        .get("signature")
        .and_then(Value::as_str)
        .ok_or(EnvelopeError::Malformed)?;
    let bytes: [u8; 64] = URL_SAFE_NO_PAD
        .decode(sig)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or(EnvelopeError::Malformed)?;
    let vk = VerifyingKey::from_bytes(signing_public).map_err(|_| EnvelopeError::Malformed)?;
    vk.verify(&result_message(result)?, &Signature::from_bytes(&bytes))
        .map_err(|_| EnvelopeError::BadSignature)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    fn device() -> (StaticSecret, [u8; 32]) {
        let s = StaticSecret::from([7u8; 32]);
        let p = PublicKey::from(&s).to_bytes();
        (s, p)
    }

    #[test]
    fn only_the_device_it_was_sealed_to_opens_it_and_only_for_that_job() {
        let (s, p) = device();
        let job = Uuid::new_v4();
        let env = seal(&p, job, b"event text").unwrap();
        assert_eq!(&**open(&s, job, &env).unwrap(), b"event text");
        assert!(!env.windows(10).any(|w| w == b"event text"));
        assert_eq!(
            open(&StaticSecret::from([8u8; 32]), job, &env).unwrap_err(),
            EnvelopeError::Open
        );
        assert_eq!(
            open(&s, Uuid::new_v4(), &env).unwrap_err(),
            EnvelopeError::Open,
            "bound to the job id"
        );
        for i in [0, 33, 50, env.len() - 1] {
            let mut bad = env.clone();
            bad[i] ^= 1;
            assert!(open(&s, job, &bad).is_err(), "byte {i}");
        }
        assert_ne!(
            seal(&p, job, b"x").unwrap(),
            seal(&p, job, b"x").unwrap(),
            "fresh key and nonce each time"
        );
        assert_eq!(
            open(&s, job, &env[..40]).unwrap_err(),
            EnvelopeError::Malformed
        );
    }

    #[test]
    fn results_verify_only_unchanged_and_only_under_the_devices_key() {
        let k = SigningKey::from_bytes(&[3u8; 32]);
        let pubk = k.verifying_key().to_bytes();
        let r = sign_result(&k, json!({"type": "result", "job_id": Uuid::nil(), "device_id": Uuid::nil(), "output": {"facts": []}, "usage": {"tokens_in": 1, "tokens_out": 2, "seconds": 3}})).unwrap();
        verify_result(&pubk, &r).unwrap();
        // Key order does not matter, content does.
        let reordered: Value = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        verify_result(&pubk, &reordered).unwrap();
        let mut changed = r.clone();
        changed["output"]["facts"] = json!([{"x": 1}]);
        assert_eq!(
            verify_result(&pubk, &changed).unwrap_err(),
            EnvelopeError::BadSignature
        );
        let other = SigningKey::from_bytes(&[4u8; 32])
            .verifying_key()
            .to_bytes();
        assert_eq!(
            verify_result(&other, &r).unwrap_err(),
            EnvelopeError::BadSignature
        );
        let mut no_sig = r;
        no_sig.as_object_mut().unwrap().remove("signature");
        assert_eq!(
            verify_result(&pubk, &no_sig).unwrap_err(),
            EnvelopeError::Malformed
        );
    }
}
