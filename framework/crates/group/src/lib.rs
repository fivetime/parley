//! Groups of machines that reach each other without SSH.
//!
//! `roster` says who belongs, `code` is the text one member hands to a machine that joins,
//! `state` keeps a machine's membership on disk, and `node` is the member on the network.

pub mod code;
pub mod node;
pub mod roster;
pub mod state;
#[cfg(test)]
mod testing;

/// A member's public key, which the transport proves to whoever it talks to.
pub use iroh::PublicKey;
