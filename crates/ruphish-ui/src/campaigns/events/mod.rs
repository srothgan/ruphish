//! Events modules.

#[cfg(target_arch = "wasm32")]
pub(crate) mod dialog;
pub mod edit_state;
#[cfg(target_arch = "wasm32")]
pub(crate) mod read;
#[cfg(target_arch = "wasm32")]
pub(crate) mod table;
