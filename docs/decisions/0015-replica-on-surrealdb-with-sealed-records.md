# 0015 The replica is SurrealDB with sealed records, and the disk must be encrypted
Status: proposed (license needs the founder's sign-off)
Date: 2026-11-30
## Context
The README chose SurrealDB embedded for the local replica. SurrealDB 4 is licensed BUSL-1.1. Its additional use grant allows any use except offering SurrealDB as a database service to third parties. Replicas hold company knowledge on members' laptops, so content must not be readable from the files, and tampering must be found.
## Decision
- SurrealDB 4 with the `kv-surrealkv` engine (pure Rust, so the same on Windows and Linux), one store per scope under `<base>/<tenant>/<scope>`, namespace = tenant, database = scope. Deleting the folder deletes the scope.
- Each record keeps only traversal fields in the clear (ids, kind, relation, subject and object ids, times, sequence). Everything else is sealed with XChaCha20-Poly1305 under the scope key with a fresh 24-byte nonce, and the record's table, id and clear fields are the associated data. Changing any byte on disk, clear or sealed, makes the record fail to open; `verify` opens every record and a failure triggers repair from a snapshot.
- No SurrealDB full-text or vector index is defined; the index is built in memory at unlock.
- Scope keys are random 32-byte vault secrets, one per version; `sync.key` seals the current one to the calling device's X25519 key (the relay envelope, bound to scope and version). A new version makes the replica rebuild.
- `cargo deny` allows BUSL-1.1 for the 25 SurrealDB crates by name only, with a clarification because the license text is detected at 0.87 confidence.
- The node refuses to sync a scope unless the replica's disk is encrypted: dm-crypt (directly or under LVM) on Linux; on Windows, `System.Volume.BitLockerProtection` read without administrator rights, where only 1 (on) and 6 (on, locked) count. Debug builds may opt out with `LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK=1` (WSL and CI disks are not encrypted).
## Found
- SurrealDB's engine overflows a 2 MiB stack in debug builds; the node runtime uses 16 MiB worker stacks and tests set `RUST_MIN_STACK`.
- A dropped SurrealDB handle releases its file lock in the background; opening and deleting retry for up to five seconds.
- The founder's Windows 11 machine reports `BitLockerProtection = 7` for C:, a value Windows does not document. It is treated as not encrypted. After Device encryption was turned on (Settings, Privacy and security, Device encryption) the value became 1, and the node synced there without the opt-out.
## Options considered
SQLite with SQLCipher (whole-file encryption, simpler, no BUSL; but a different store than the README and no graph queries). SurrealDB's own encryption at rest (not available in the embedded engine).
