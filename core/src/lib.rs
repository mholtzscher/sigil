//! UI-independent launcher domain and plugin runtime.
mod atomic;
pub mod config_file;
mod frecency;
mod item;
mod plugin;
mod runtime;
mod search;
pub mod settings;
mod typo;
pub use atomic::write_atomic;
pub use frecency::*;
pub use item::*;
pub use plugin::*;
pub use runtime::*;
pub use search::*;
