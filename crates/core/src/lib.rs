//! Core Slipstra model shared by the agent, CLI and desktop app.
//!
//! The Profile schema lives in `packages/schema/profile.schema.json`; the types in
//! [`profile`] mirror it and are tested against the same fixture as the TypeScript types.

pub mod conflict;
pub mod hlc;
pub mod layers;
pub mod plan;
pub mod profile;
pub mod template;

pub use hlc::{Hlc, HlcClock};
pub use profile::{Category, Item, Os, Profile, Scope, SubItem, SCHEMA_VERSION};
