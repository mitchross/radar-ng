//! radar-grib: GRIB2 decoding and NOAA data access for radar-ng.
//!
//! Modules:
//! - [`decode`]: GRIB2 message selection and decoding to [`radar_geo::Grid`].
//! - [`units`]: the unit conversions and the precip-type category grid used by HRRR.
//! - [`mrms`]: MRMS object keys, gunzip, and south-up orientation.
//! - [`idx`]: HRRR/NAQFC `.idx` parsing and byte-range planning.
//! - [`s3`]: anonymous S3 ListObjectsV2 and ranged GET.
//! - [`hrrr`]: HRRR file keys, latest-run finder and subset fetch.
//! - [`gfs`]: GFS 0.25 degree keys, latest-run finder and reflectivity fetch (long-range radar).
//! - [`uvi`]: NOAA/CPC UV Index forecast keys, latest-run finder and fetch.
//! - [`nbm`]: National Blend of Models keys, latest-run finder and 6 hour snow/ice record fetch.
//! - [`nice_day`]: the Nice Day and Bonfire score, shared with the web card through test vectors.
//! - [`stargazing`]: the stargazing score from cloud cover, darkness and the moon.
//! - [`rotated`]: rotated lat/lon grids (template 3.1), as ECCC RDPS uses.
//! - [`seeing`]: the packed ECCC seeing and transparency store and its score factor.
//! - [`naqfc`]: NAQFC (AQM) file URLs, latest-run finder and chunk download.
//! - [`http`]: the shared reqwest client settings.
//!
//! The crate has no Temporal types and no filesystem state. Callers own temp directories,
//! ProcessedSet files and retry policy.

pub mod decode;
pub mod error;
pub mod gfs;
pub mod hrrr;
pub mod http;
pub mod idx;
pub mod mrms;
pub mod naqfc;
pub mod nbm;
pub mod nice_day;
mod packing;
pub mod rotated;
pub mod s3;
pub mod seeing;
pub mod stargazing;
pub mod units;
pub mod uvi;

pub use decode::{
    DecodedMessage, DecodedValues, MessageInfo, MessageSelector, decode_first_message,
    decode_message, find_message, find_message_values, list_messages,
};
pub use error::{GribError, Result};
