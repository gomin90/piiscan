//! Database connection layer (piiscan-core).
pub mod connection;
pub mod metadata;
pub mod stream;

pub use connection::{
    test_connection, ConnectionConfig, ConnectionStore, ConnectionSummary, DbKind, PoolCache,
    SslMode, TestResult, DEFAULT_PASSWORD_ENV,
};
// sqlx 0.9 moved the `Any` pool alias to the crate root.
pub use sqlx::any::AnyRow;
pub use sqlx::AnyPool;
