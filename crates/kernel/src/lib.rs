//! Shared types for all domains. Small, human-owned.
//!
//! A domain never depends on another domain crate. When it needs something
//! from another domain, it asks through a trait defined here
//! ([`OwnerLookup`], [`RepoLocator`]). The binary wires the implementations.

mod db;
mod domain;
mod error;
pub mod git;
mod render;

pub use db::Db;
pub use domain::{Domain, OwnerLookup, RepoLocator, UserId, command};
pub use error::{Error, Result, blocking, conflict_on_constraint};
pub use render::{Row, many, one, removed, validate_slug};
