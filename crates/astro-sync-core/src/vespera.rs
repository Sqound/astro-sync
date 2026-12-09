//! Reading a Vaonis Vespera over its own Wi-Fi and its FTP server, read only.
//!
//! The Vespera opens a Wi-Fi network of its own (an SSID starting with
//! `vespera`, any case) and an anonymous FTP server at
//! [`VESPERA_FTP_HOST`]:[`VESPERA_FTP_PORT`]. Each observation is a folder
//! `<YYYY-MM-DD>_observation_<target>` whose `01-images-initial/` holds the
//! export (`img-NNNN.tiff` and its `img-NNNN-tiff.json`, read by
//! [`crate::device_master::vaonis_export`]) and, sometimes, FITS files.
//!
//! The parts, each its own module:
//!
//! - [`wifi`]: which Wi-Fi this computer is on, the Vespera networks in
//!   range, the switch to one and the return to the network the person was
//!   on before. Every system command goes through an injectable runner, so
//!   the tests never touch the computer's Wi-Fi.
//! - [`ftp`]: a minimal passive FTP client that refuses, in the one function
//!   that sends commands, anything outside a read-only list: the Vespera is
//!   never modified.
//! - [`copy`]: the observations found on the device, and their copy into a
//!   local folder through `.part` files that resume where a lost connection
//!   left them.
//! - [`fake`]: an in-memory FTP source, public so that the application's
//!   own tests can drive the copy without a device.

pub mod copy;
pub mod fake;
pub mod ftp;
pub mod wifi;

#[cfg(test)]
mod tests;

pub use copy::{
    CopyOutcome, CopyProgress, CopyState, Observation, RemoteFile, RetryPolicy, copy_observations,
    list_observations, parse_observation_name,
};
pub use ftp::{FtpClient, FtpError, FtpSource, RemoteEntry};
pub use wifi::{
    FakeWifi, RestoreOutcome, SwitchFailure, SystemWifi, VesperaNetwork, VesperaScan, Wifi,
    WifiError, WifiScan, WifiSwitch, find_vesperas, is_on, restore, scan_vesperas, switch_to,
};

use thiserror::Error;

/// The address of the Vespera's FTP server on its own Wi-Fi network.
pub const VESPERA_FTP_HOST: &str = "10.0.0.1";
/// The port of the Vespera's FTP server.
pub const VESPERA_FTP_PORT: u16 = 21;

/// Whether a Wi-Fi network is a Vespera's: its SSID starts with `vespera`,
/// whatever the case (`vespera-4f2a`, `Vespera2_…`).
#[must_use]
pub fn is_vespera_network(ssid: &str) -> bool {
    let ssid = ssid.trim();
    ssid.len() >= 7 && ssid.is_char_boundary(7) && ssid[..7].eq_ignore_ascii_case("vespera")
}

/// What can stop a reading or a copy from the Vespera. The window looks up
/// [`VesperaError::code`]; the message is for the logs.
#[derive(Debug, Error)]
pub enum VesperaError {
    /// The computer's Wi-Fi could not be read or changed.
    #[error("the Wi-Fi could not be used: {0}")]
    WifiUnavailable(#[from] WifiError),
    /// The Vespera's FTP server did not answer.
    #[error("the Vespera could not be reached: {0}")]
    Unreachable(String),
    /// macOS refused Astro Sync the local network (Privacy & Security, Local
    /// Network): the window says where to allow it.
    #[error("the system refused the local network: {0}")]
    LocalNetworkBlocked(String),
    /// The connection went away and did not come back within the attempts.
    #[error("the connection to the Vespera was lost: {0}")]
    Lost(String),
    /// The person stopped the copy; the `.part` files stay for a resume.
    #[error("the copy was stopped")]
    Cancelled,
    /// A local file or folder could not be read or written.
    #[error("a local file could not be written: {0}")]
    Io(#[from] std::io::Error),
    /// A name from the device would leave the destination folder.
    #[error("a name from the Vespera is not safe to write: {0}")]
    UnsafeName(String),
    /// The FTP server answered something this client cannot use.
    #[error("the Vespera answered unexpectedly: {0}")]
    FtpProtocol(String),
}

impl VesperaError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::WifiUnavailable(_) => "wifi_unavailable",
            Self::Unreachable(_) => "vespera_unreachable",
            Self::LocalNetworkBlocked(_) => "local_network_blocked",
            Self::Lost(_) => "vespera_lost",
            Self::Cancelled => "cancelled",
            Self::Io(_) => "io_error",
            Self::UnsafeName(_) => "unsafe_name",
            Self::FtpProtocol(_) => "ftp_protocol",
        }
    }
}

impl From<FtpError> for VesperaError {
    fn from(error: FtpError) -> Self {
        match error {
            FtpError::Unreachable(detail) => Self::Unreachable(detail),
            FtpError::LocalNetworkBlocked(detail) => Self::LocalNetworkBlocked(detail),
            FtpError::Lost(detail) => Self::Lost(detail),
            FtpError::Local(io) => Self::Io(io),
            other => Self::FtpProtocol(other.to_string()),
        }
    }
}
