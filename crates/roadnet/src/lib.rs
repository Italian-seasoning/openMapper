//! openMapper's road network designer.
//!
//! OpenStreetMap draws a network for navigation, not road geometry. This crate reads its ways
//! as evidence and designs the roads a road designer would draw from them, stage by stage:
//!
//! ```text
//! Input ─► topo (A) ─► streets (B) ─► section (C) ─► junction (D) ─► align (E) ─► check (F) ─► props (G) ─► Design
//! ```
//!
//! Every stage is pure and deterministic; the geometry is decided here, in full, before
//! anything is put on a map, so the app only lays what it is given. See `docs/roadnet.md`.

pub mod align;
pub mod check;
pub mod design;
pub mod fixture;
pub mod geom;
pub mod input;
pub mod junction;
pub mod props;
pub mod section;
pub mod streets;
pub mod svg;
pub mod topo;

pub use design::{design, Design, Options};
pub use input::{Input, Point, Region, Way};
