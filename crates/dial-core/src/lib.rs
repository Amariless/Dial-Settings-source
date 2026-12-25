//! Core of Dial, with no UI in it: finds settings, reads and writes them
//! safely, and organizes them. See docs/ARCHITECTURE.md.

pub mod backend;
pub mod data;
pub mod descriptor;
pub mod engine;
pub mod error;
pub mod fsutil;
pub mod guard;
pub mod history;
pub mod i18n;
pub mod keys;
pub mod lang;
pub mod nav;
pub mod options;
pub mod overlay;
pub mod provider;
pub mod reader;
pub mod service;
pub mod value;

pub use descriptor::{Category, Descriptor, EnumOption, Format, Kind, Setting};
pub use engine::{App, Engine, Paths, Snapshot, WriteReport};
pub use error::{Error, Result};
pub use guard::Lock;
pub use nav::{Nav, Ref};
pub use overlay::{Overlay, SettingPatch};
pub use reader::Reading;
pub use service::{Event, Request, Service};

/// JSON Schema for descriptor files, for editors and LLM output validation.
pub fn descriptor_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Descriptor)).expect("schema serializes")
}

/// JSON Schema for overlay files.
pub fn overlay_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Overlay)).expect("schema serializes")
}
