//! Kutforge's project model and editing rules. No window, no GPU, no codecs:
//! everything here can be tested on its own.
/// The name people see, such as "Kutforge 5.5"; it follows the version by itself.
pub const APP: &str = concat!("Kutforge ", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"));

pub mod backups;
pub mod captions;
pub mod export;
pub mod history;
pub mod legacy;
pub mod model;
pub mod ops;
pub mod package;
pub mod params;
pub mod safety;
pub mod settings;

pub use model::*;
pub use params::*;
