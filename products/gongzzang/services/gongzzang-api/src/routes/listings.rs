//! `/listings` handlers: a member's listing calls go to the platform listing service.

mod pass;
mod state;

pub use pass::pass_to_platform;
pub use state::ListingsState;
