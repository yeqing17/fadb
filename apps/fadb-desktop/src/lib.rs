//! Library target for the desktop application.
//!
//! Only the backend runtime is re-exported so integration tests can drive the
//! real event loop against an injected [`fadb_adb::AdbTransport`].

pub mod runtime;
