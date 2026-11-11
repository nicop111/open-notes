//! Platform independent core of Open Notes. Implements spec/FORMAT.md and spec/CRYPTO.md;
//! conformance is checked against spec/test-vectors (see tests/vectors.rs).

pub mod backup;
pub mod codec;
pub mod crypto;
pub mod derived;
pub mod error;
pub mod files;
pub mod folders;
pub mod imaging;
pub mod gcm_stream;
pub mod links;
pub mod markdown;
pub mod markdown_import;
pub mod model;
pub mod records;
pub mod search;
pub mod slash;
pub mod smart_filter;
pub mod structure;
pub mod text;

pub use error::{Error, Result};
pub use model::*;
