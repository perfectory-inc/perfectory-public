//! The clients of the providers that need their own.

mod browser_session_config;
pub mod building_hub_bulk;
#[cfg(all(unix, feature = "court-auction-browser"))]
pub mod court_auction_browser;
#[cfg(not(all(unix, feature = "court-auction-browser")))]
mod no_browser;
mod outbound_http_error;
pub mod vworld_dataset_file;

pub use browser_session_config::BrowserSessionConfig;
pub use building_hub_bulk::{
    parse_building_hub_bulk_inventory, BuildingHubBulkClient, BuildingHubBulkConfig,
    BuildingHubBulkDownloadRequest, BuildingHubBulkFile, BuildingHubBulkFileStream,
    BuildingHubBulkInventoryItem,
};
#[cfg(all(unix, feature = "court-auction-browser"))]
pub use court_auction_browser::BrowserSessionPool;
#[cfg(not(all(unix, feature = "court-auction-browser")))]
pub use no_browser::BrowserSessionPool;
pub use vworld_dataset_file::{
    parse_vworld_dataset_file_inventory_page, VWorldDatasetFile, VWorldDatasetFileClient,
    VWorldDatasetFileConfig, VWorldDatasetFileDownloadRequest, VWorldDatasetFileInventoryItem,
    VWorldDatasetFileInventoryPage, VWorldDatasetFileInventorySelector, VWorldDatasetFileKind,
    VWorldDatasetFileStream, VWorldDatasetLoginClient, VWorldDatasetLoginConfig,
    VWORLD_FILE_BODY_STREAM_FAILED,
};
