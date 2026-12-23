//! coool's design documents (APP_SPEC "Design panel"): the model and its readable JSON ([`model`]), operations with
//! atomic batches and undo steps ([`ops`]), auto-layout and constraints ([`layout`]), compact text for agents
//! ([`read`]), what a half-written batch shows so far ([`preview`]), SVG export ([`svg`]), code export ([`code`]) and
//! web page import ([`import`]). Pure: no files, no app.

pub mod code;
pub mod import;
pub mod layout;
pub mod model;
pub mod ops;
pub mod preview;
pub mod read;
pub mod svg;
pub mod vector;

pub use model::{Doc, Kind, Node};
pub use ops::{Applied, Change, apply};

#[cfg(test)]
mod tests;
