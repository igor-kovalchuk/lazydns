//! RouterOS v7 routing provisioning module.
//!
//! Provides a REST API client for managing static routes and routing tables
//! on MikroTik RouterOS v7 routers. Supports CRUD operations, batch updates,
//! structured comment tags for route ownership, and a reconciliation engine
//! for syncing desired state against actual router state.
//!
//! # Safety
//!
//! By default, the `main` routing table is protected from mutations.
//! See [`RosConfig::protected_tables`] for configuration.

pub mod client;
pub mod error;
pub mod filter;
pub mod serde_helpers;
pub mod sync;
pub mod tag;
pub mod types;

pub use client::{RosClient, RosConfig};
pub use error::RosError;
pub use filter::RouteFilter;
pub use sync::{DesiredRoute, Reconciler, SyncPlan};
pub use tag::RouteTag;
pub use types::{
    BatchResult, Gateway, ResourceId, Route, RouteOp, RouteUpdate, RoutingTable,
};
