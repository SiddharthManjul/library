//! The sequencer: the only writer of state tables. Every change is a numbered delta per scope with a
//! state root, written in the same transaction as the rows it changes (README: Sync engine, ADR 0003).
mod apply;
mod feed;
mod fs_store;
mod queries;
mod s3;
mod snapshot;
mod store;
mod sync;

pub use queries::StateQueries;

pub use fs_store::FsStore;
pub use s3::S3Store;
pub use snapshot::{SNAPSHOT_AFTER_DELTAS, SNAPSHOT_AFTER_SECS, Snapshot, SnapshotRef};
pub use sync::{CATCH_UP_LIMIT, SyncHandler, delta_json};

pub use feed::{DELTA_CHANNEL, DeltaFeed, Notice};
pub use store::{MAX_DELTA_BYTES, MAX_OPS, Sequencer, StoredDelta, tenant_lock_key};
