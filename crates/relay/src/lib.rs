//! The model relay, server side (README: Model relay). Jobs wait in `relay_jobs`; they are offered only to
//! devices of members who can read the job's scope, have opted in, and run a provider the scope allows.
//! The claiming device gets the job sealed to its own key; its signed result is checked (signature, schema,
//! scope, taint) before anything is projected, and a sample is re-run on a second device.
mod company;
mod handler;
mod jobs;

pub use company::{CompanyModel, ModelApi};
pub use handler::RelayHandler;
pub use jobs::{
    Accept, Accepted, CLAIM_LEASE_SECS, Claimed, Completed, MAX_ATTEMPTS, Relay, agreement,
    render_event,
};
