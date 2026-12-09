//! Target-agnostic Chrome DevTools Protocol (CDP) loopback transport.
//!
//! All port ownership verification and target filtering are supplied by callers
//! (Antigravity, future targets, etc.), keeping this layer free of app-specific
//! rules.
pub(crate) mod client;

#[allow(unused_imports)]
pub(crate) use client::{
    CdpConnection, CdpEndpoint, CdpEvent, PageTarget, discover_endpoint, list_targets, valid_ws_url,
};
