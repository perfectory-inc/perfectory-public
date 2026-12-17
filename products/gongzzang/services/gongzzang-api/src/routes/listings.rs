//! `/listings` handlers split by workflow: mutation, photos, and detail.

mod detail;
mod mutation;
mod photos;
mod state;

pub use detail::get_listing_detail;
pub use mutation::{create_listing, patch_listing, revise, submit_for_review};
pub use photos::{
    confirm_photo_upload, delete_photo, get_photo_download_redirect, request_photo_upload,
};
pub use state::ListingsState;
