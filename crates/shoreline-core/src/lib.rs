//! shoreline-acq: inti pengambilan data garis pantai (pasut, katalog Sentinel-2,
//! sortir awan AOI, perbandingan pasut saat akuisisi, NDWI + Otsu).

pub mod cloud;
pub mod cog;
pub mod config;
pub mod dsas;
pub mod geo;
pub mod http;
pub mod pipeline;
pub mod runlog;
pub mod select;
pub mod shoreline;
pub mod shp;
pub mod stac;
pub mod table;
pub mod tide;
pub mod water;
pub use anyhow::Error as AnyError;
