//! Webhook and event intake: signature checks, dedupe, normalisation, SEP-3415 adapter.
//! Every external event enters here, is verified and committed once, and is untrusted text from then on.
pub mod diff;
pub mod envelope;
pub mod generic;
pub mod github;
pub mod http;
pub mod noise;
pub mod routes;
pub mod sep3415;
pub mod service;
pub mod slack;
pub mod store;
pub mod subs;
pub mod verify;

pub use envelope::Envelope;
pub use routes::{Endpoint, Routes};
pub use sep3415::Events;
pub use service::{Delivery, Ingest, Outcome, Rejection};
pub use store::{Appended, EventFeed, EventStore, ingest_ctx};
pub use subs::Subs;
