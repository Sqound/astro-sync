//! The computer's Wi-Fi, as far as reaching a Vespera needs it: the network
//! it is on, the networks in range, a switch to the Vespera's and the return
//! to the one the person was on before.
//!
//! [`SystemWifi`] asks the system's own tools (`ipconfig`, `networksetup`
//! and `system_profiler` on macOS, `netsh` on Windows, `nmcli` on Linux) through
//! a [`CommandRunner`], so that the reading of their output and the
//! arguments given to them are tested with canned outputs and nothing is
//! ever run by a test. [`FakeWifi`] stands for the whole Wi-Fi in the tests
//! of this crate and of the application.
//!
//! A switch that cannot be made or checked is never an error the person is
//! stuck with: [`SwitchFailure`] and [`RestoreOutcome::Failed`] tell the
//! window to ask for the change in the system's settings instead.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use thiserror::Error;

use super::is_vespera_network;

/// What the Wi-Fi could not do.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WifiError {
    /// This system has no Wi-Fi tool this module knows.
    #[error("the Wi-Fi of this system cannot be driven")]
    Unsupported,
    /// No Wi-Fi interface was found.
    #[error("no Wi-Fi interface was found")]
    NoDevice,
    /// A system tool could not be run or failed.
    #[error("{program} failed: {detail}")]
    Command { program: String, detail: String },
    /// The system refused to join the network.
    #[error("the network {ssid} could not be joined: {detail}")]
    ConnectFailed { ssid: String, detail: String },
}

impl WifiError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unsupported => "wifi_unsupported",
            Self::NoDevice => "wifi_no_device",
            Self::Command { .. } => "wifi_command",
            Self::ConnectFailed { .. } => "wifi_connect_failed",
        }
    }
}

/// The Wi-Fi as the Vespera's reading sees it.
pub trait Wifi: Send + Sync {
    /// The network this computer is on, `None` when it is on none (or the
    /// system does not say).
    fn current_network(&self) -> Result<Option<String>, WifiError>;
    /// The networks in range, as the system lists them.
    fn visible_networks(&self) -> Result<Vec<String>, WifiError>;
    /// The current network and the networks in range in one reading, with
    /// the count of networks whose name the system hides. A system whose
    /// listing is slow (macOS) lists them once here.
    fn scan(&self) -> Result<WifiScan, WifiError> {
        Ok(WifiScan {
            current: self.current_network()?,
            names: self.visible_networks()?,
            hidden: 0,
        })
    }
    /// Joins a network. `Ok` only means the system accepted the request:
    /// [`switch_to`] checks the result with [`Wifi::current_network`].
    fn connect(&self, ssid: &str) -> Result<(), WifiError>;
}

/// One reading of the Wi-Fi: the network the computer is on, the names of
/// the networks in range, and how many networks in range have a name the
/// system hides (macOS without the location permission writes
/// `<redacted>`: such a network is unknown, never a name).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiScan {
    pub current: Option<String>,
    pub names: Vec<String>,
    pub hidden: usize,
}

/// Whether a name the system gives is a real one: not empty, and not a
/// placeholder such as `<redacted>`.
#[must_use]
pub fn is_known_name(name: &str) -> bool {
    let name = name.trim();
    let placeholder = name.starts_with('<') && name.ends_with('>');
    !name.is_empty() && !placeholder
}

/* ------------------------------ System Wi-Fi ------------------------------ */

/// What a system command printed and whether it succeeded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a system command. The real one is [`ProcessRunner`]; the tests give
/// canned outputs and never run anything.
pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[String]) -> std::io::Result<CommandOutput>;
}

/// The [`CommandRunner`] that runs the command with [`std::process::Command`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessRunner;

impl CommandRunner for ProcessRunner {
    fn run(&self, program: &str, args: &[String]) -> std::io::Result<CommandOutput> {
        let output = std::process::Command::new(program).args(args).output()?;
        Ok(CommandOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// The systems whose Wi-Fi tools [`SystemWifi`] knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    /// The system this program was built for, `None` for any other.
    #[must_use]
    pub fn current() -> Option<Self> {
        if cfg!(target_os = "macos") {
            Some(Self::MacOs)
        } else if cfg!(target_os = "windows") {
            Some(Self::Windows)
        } else if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else {
            None
        }
    }
}

// Absolute on macOS: an application started from the Finder does not always
// have `/usr/sbin` in its search path.
const IPCONFIG: &str = "/usr/sbin/ipconfig";
const NETWORKSETUP: &str = "/usr/sbin/networksetup";
const SYSTEM_PROFILER: &str = "/usr/sbin/system_profiler";
const NETSH: &str = "netsh";
const NMCLI: &str = "nmcli";

/// The computer's own Wi-Fi, through the system's tools.
pub struct SystemWifi {
    platform: Option<Platform>,
    runner: Box<dyn CommandRunner>,
    /// The macOS Wi-Fi interface (`en0`), found once.
    device: Mutex<Option<String>>,
}

impl std::fmt::Debug for SystemWifi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemWifi")
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

impl Default for SystemWifi {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemWifi {
    /// The Wi-Fi of the system this program runs on.
    #[must_use]
    pub fn new() -> Self {
        Self {
            platform: Platform::current(),
            runner: Box::new(ProcessRunner),
            device: Mutex::new(None),
        }
    }

    /// The Wi-Fi of `platform`, its commands run by `runner` (the tests'
    /// canned outputs).
    #[must_use]
    pub fn with_runner(platform: Platform, runner: Box<dyn CommandRunner>) -> Self {
        Self {
            platform: Some(platform),
            runner,
            device: Mutex::new(None),
        }
    }

    fn platform(&self) -> Result<Platform, WifiError> {
        self.platform.ok_or(WifiError::Unsupported)
    }

    fn run(&self, program: &str, args: &[&str]) -> Result<CommandOutput, WifiError> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        self.runner
            .run(program, &args)
            .map_err(|error| WifiError::Command {
                program: program.to_string(),
                detail: error.to_string(),
            })
    }

    /// Runs a command whose failure means the Wi-Fi cannot be read.
    fn run_ok(&self, program: &str, args: &[&str]) -> Result<String, WifiError> {
        let output = self.run(program, args)?;
        if output.success {
            Ok(output.stdout)
        } else {
            Err(WifiError::Command {
                program: program.to_string(),
                detail: first_line(&output),
            })
        }
    }

    fn mac_device(&self) -> Result<String, WifiError> {
        let mut cached = self.device.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(device) = cached.as_ref() {
            return Ok(device.clone());
        }
        let listing = self.run_ok(NETWORKSETUP, &["-listallhardwareports"])?;
        let device = parse_mac_wifi_device(&listing).ok_or(WifiError::NoDevice)?;
        *cached = Some(device.clone());
        Ok(device)
    }

    fn mac_profiler(&self) -> Result<MacAirport, WifiError> {
        let json = self.run_ok(SYSTEM_PROFILER, &["SPAirPortDataType", "-json"])?;
        Ok(parse_mac_airport_json(&json))
    }

    /// The network the Mac is on: `ipconfig getsummary <dev>` (its
    /// `SSID : <name>` line), `networksetup -getairportnetwork` only when
    /// `ipconfig` says nothing (recent macOS answers "not associated" there
    /// even when the Mac is connected). Never the slow system profiler.
    fn mac_current(&self) -> Result<Option<String>, WifiError> {
        let device = self.mac_device()?;
        if let Ok(output) = self.run(IPCONFIG, &["getsummary", &device])
            && output.success
            && let Some(ssid) = parse_ipconfig_ssid(&output.stdout)
        {
            return Ok(Some(ssid));
        }
        let output = self.run(NETWORKSETUP, &["-getairportnetwork", &device])?;
        Ok(parse_mac_current_network(&output.stdout))
    }
}

impl Wifi for SystemWifi {
    fn current_network(&self) -> Result<Option<String>, WifiError> {
        match self.platform()? {
            Platform::MacOs => self.mac_current(),
            Platform::Windows => {
                let output = self.run_ok(NETSH, &["wlan", "show", "interfaces"])?;
                Ok(parse_netsh_current(&output))
            }
            Platform::Linux => {
                let output = self.run_ok(NMCLI, &["-t", "-f", "ACTIVE,SSID", "dev", "wifi"])?;
                Ok(parse_nmcli_active(&output))
            }
        }
    }

    fn visible_networks(&self) -> Result<Vec<String>, WifiError> {
        match self.platform()? {
            Platform::MacOs => {
                let airport = self.mac_profiler()?;
                let mut networks = airport.others;
                networks.extend(airport.current);
                Ok(networks)
            }
            Platform::Windows => {
                let output = self.run_ok(NETSH, &["wlan", "show", "networks"])?;
                Ok(parse_netsh_networks(&output))
            }
            Platform::Linux => {
                let output = self.run_ok(NMCLI, &["-t", "-f", "SSID", "dev", "wifi", "list"])?;
                Ok(parse_nmcli_ssids(&output))
            }
        }
    }

    fn scan(&self) -> Result<WifiScan, WifiError> {
        if self.platform()? != Platform::MacOs {
            return Ok(WifiScan {
                current: self.current_network()?,
                names: self.visible_networks()?,
                hidden: 0,
            });
        }
        // The system profiler takes seconds: run once per search.
        let airport = self.mac_profiler()?;
        let current = self.mac_current().ok().flatten().or(airport.current);
        Ok(WifiScan {
            current,
            names: airport.others,
            hidden: airport.hidden,
        })
    }

    fn connect(&self, ssid: &str) -> Result<(), WifiError> {
        let output = match self.platform()? {
            Platform::MacOs => {
                let device = self.mac_device()?;
                self.run(NETWORKSETUP, &["-setairportnetwork", &device, ssid])?
            }
            Platform::Windows => {
                let name = format!("name={ssid}");
                let id = format!("ssid={ssid}");
                self.run(NETSH, &["wlan", "connect", &name, &id])?
            }
            Platform::Linux => self.run(NMCLI, &["dev", "wifi", "connect", ssid])?,
        };
        if connect_failed(&output) {
            return Err(WifiError::ConnectFailed {
                ssid: ssid.to_string(),
                detail: first_line(&output),
            });
        }
        Ok(())
    }
}

/// The first non-empty line a command printed, for an error's detail.
fn first_line(output: &CommandOutput) -> String {
    output
        .stdout
        .lines()
        .chain(output.stderr.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_string()
}

/// Whether a connect command failed: a non-zero exit, or one of the words
/// the tools print on a failure while still exiting with zero
/// (`networksetup` prints "Could not find network …" and exits 0).
#[must_use]
pub fn connect_failed(output: &CommandOutput) -> bool {
    if !output.success {
        return true;
    }
    let text = format!("{}\n{}", output.stdout, output.stderr).to_lowercase();
    ["could not find network", "failed", "error", "no profile"]
        .iter()
        .any(|word| text.contains(word))
}

/// The Wi-Fi interface (`en0`) in `networksetup -listallhardwareports`.
#[must_use]
pub fn parse_mac_wifi_device(listing: &str) -> Option<String> {
    let mut in_wifi = false;
    for line in listing.lines().map(str::trim) {
        if let Some(port) = line.strip_prefix("Hardware Port:") {
            let port = port.trim();
            in_wifi = port.eq_ignore_ascii_case("Wi-Fi") || port.eq_ignore_ascii_case("AirPort");
        } else if in_wifi && let Some(device) = line.strip_prefix("Device:") {
            let device = device.trim();
            if !device.is_empty() {
                return Some(device.to_string());
            }
        }
    }
    None
}

/// The network in `networksetup -getairportnetwork <dev>`
/// (`Current Wi-Fi Network: <ssid>`), `None` for "You are not associated…".
#[must_use]
pub fn parse_mac_current_network(output: &str) -> Option<String> {
    output.lines().map(str::trim).find_map(|line| {
        if !line.starts_with("Current") {
            return None;
        }
        let (_, ssid) = line.split_once(": ")?;
        let ssid = ssid.trim();
        is_known_name(ssid).then(|| ssid.to_string())
    })
}

/// The network in `ipconfig getsummary <dev>`: its `SSID : <ssid>` line
/// (not `BSSID`, not `NetworkID`); `None` without one, or when the system
/// hides the name (`<redacted>`).
#[must_use]
pub fn parse_ipconfig_ssid(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once(" : ")?;
        let value = value.trim();
        (key.trim() == "SSID" && is_known_name(value)).then(|| value.to_string())
    })
}

/// The networks `system_profiler SPAirPortDataType -json` names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacAirport {
    pub current: Option<String>,
    pub others: Vec<String>,
    /// The networks in range whose name the system hides.
    pub hidden: usize,
}

/// Reads `system_profiler SPAirPortDataType -json` wherever its keys sit:
/// `_name` of `spairport_current_network_information` is the current
/// network, the `_name` of each `spairport_airport_other_local_wireless_networks`
/// entry a network in range. A name the system hides (`<redacted>`, without
/// the location permission) is never taken for a name: it is counted in
/// [`MacAirport::hidden`].
#[must_use]
pub fn parse_mac_airport_json(json: &str) -> MacAirport {
    fn name_of(value: &serde_json::Value) -> Option<String> {
        let name = value.get("_name")?.as_str()?.trim();
        is_known_name(name).then(|| name.to_string())
    }
    fn walk(value: &serde_json::Value, found: &mut MacAirport) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, inner) in map {
                    match key.as_str() {
                        "spairport_current_network_information" => {
                            if found.current.is_none() {
                                found.current = name_of(inner);
                            }
                        }
                        "spairport_airport_other_local_wireless_networks" => {
                            if let Some(list) = inner.as_array() {
                                for entry in list {
                                    match name_of(entry) {
                                        Some(name) => found.others.push(name),
                                        None => found.hidden += 1,
                                    }
                                }
                            }
                        }
                        _ => walk(inner, found),
                    }
                }
            }
            serde_json::Value::Array(list) => {
                for inner in list {
                    walk(inner, found);
                }
            }
            _ => {}
        }
    }
    let mut found = MacAirport::default();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(json) {
        walk(&value, &mut found);
    }
    found
}

/// The `SSID : <ssid>` line of `netsh wlan show interfaces` (not `BSSID`).
#[must_use]
pub fn parse_netsh_current(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        let value = value.trim();
        (key.trim() == "SSID" && !value.is_empty()).then(|| value.to_string())
    })
}

/// The `SSID <n> : <ssid>` lines of `netsh wlan show networks`.
#[must_use]
pub fn parse_netsh_networks(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            let number = key.trim().strip_prefix("SSID")?;
            let value = value.trim();
            (number.trim().chars().all(|c| c.is_ascii_digit()) && !value.is_empty())
                .then(|| value.to_string())
        })
        .collect()
}

/// The fields of one line of `nmcli -t`: separated by `:`, a `:` or a `\`
/// inside a field escaped with `\`.
#[must_use]
pub fn split_nmcli_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    fields.last_mut().expect("one field").push(next);
                }
            }
            ':' => fields.push(String::new()),
            other => fields.last_mut().expect("one field").push(other),
        }
    }
    fields
}

/// The active network in `nmcli -t -f ACTIVE,SSID dev wifi` (`yes:<ssid>`).
#[must_use]
pub fn parse_nmcli_active(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let fields = split_nmcli_terse(line.trim_end_matches('\r'));
        let [active, ssid] = fields.as_slice() else {
            return None;
        };
        (active == "yes" && !ssid.is_empty()).then(|| ssid.clone())
    })
}

/// The networks of `nmcli -t -f SSID dev wifi list`, one per line.
#[must_use]
pub fn parse_nmcli_ssids(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let fields = split_nmcli_terse(line.trim_end_matches('\r'));
            let ssid = fields.into_iter().next()?;
            (!ssid.is_empty()).then_some(ssid)
        })
        .collect()
}

/* -------------------------------- Fake Wi-Fi ------------------------------- */

#[derive(Debug, Default)]
struct FakeWifiState {
    current: Option<String>,
    visible: Vec<String>,
    hidden: usize,
    scans: usize,
    refused: Vec<String>,
    ignored: Vec<String>,
    unavailable: bool,
    connects: Vec<String>,
}

/// A Wi-Fi held in memory, for the tests of this crate and of the
/// application: the current network, the networks in range, the networks
/// that refuse a connection, and every connection asked.
#[derive(Debug, Default)]
pub struct FakeWifi {
    state: Mutex<FakeWifiState>,
}

impl FakeWifi {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FakeWifiState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Puts the computer on `ssid` (or on no network).
    pub fn set_current(&self, ssid: Option<&str>) {
        self.state().current = ssid.map(str::to_string);
    }

    /// The networks in range.
    pub fn set_visible(&self, ssids: &[&str]) {
        self.state().visible = ssids.iter().map(|s| (*s).to_string()).collect();
    }

    /// `count` networks in range whose name the system hides.
    pub fn set_hidden(&self, count: usize) {
        self.state().hidden = count;
    }

    /// How many times the networks in range were listed.
    #[must_use]
    pub fn scans(&self) -> usize {
        self.state().scans
    }

    /// A connection to `ssid` is refused with an error.
    pub fn refuse(&self, ssid: &str) {
        self.state().refused.push(ssid.to_string());
    }

    /// A connection to `ssid` is accepted but the computer stays where it
    /// was (what a system that joins in the background can do).
    pub fn ignore(&self, ssid: &str) {
        self.state().ignored.push(ssid.to_string());
    }

    /// Every call fails as a Wi-Fi the system cannot drive.
    pub fn set_unavailable(&self, unavailable: bool) {
        self.state().unavailable = unavailable;
    }

    /// The networks a connection was asked to, in order.
    #[must_use]
    pub fn connects(&self) -> Vec<String> {
        self.state().connects.clone()
    }

    /// The network the fake computer is on.
    #[must_use]
    pub fn current(&self) -> Option<String> {
        self.state().current.clone()
    }
}

impl Wifi for FakeWifi {
    fn current_network(&self) -> Result<Option<String>, WifiError> {
        let state = self.state();
        if state.unavailable {
            return Err(WifiError::Unsupported);
        }
        Ok(state.current.clone())
    }

    fn visible_networks(&self) -> Result<Vec<String>, WifiError> {
        let mut state = self.state();
        if state.unavailable {
            return Err(WifiError::Unsupported);
        }
        state.scans += 1;
        Ok(state.visible.clone())
    }

    fn scan(&self) -> Result<WifiScan, WifiError> {
        let mut state = self.state();
        if state.unavailable {
            return Err(WifiError::Unsupported);
        }
        state.scans += 1;
        Ok(WifiScan {
            current: state.current.clone(),
            names: state.visible.clone(),
            hidden: state.hidden,
        })
    }

    fn connect(&self, ssid: &str) -> Result<(), WifiError> {
        let mut state = self.state();
        state.connects.push(ssid.to_string());
        if state.unavailable {
            return Err(WifiError::Unsupported);
        }
        if state.refused.iter().any(|s| s == ssid) {
            return Err(WifiError::ConnectFailed {
                ssid: ssid.to_string(),
                detail: "refused".to_string(),
            });
        }
        if !state.ignored.iter().any(|s| s == ssid) {
            state.current = Some(ssid.to_string());
        }
        Ok(())
    }
}

/* --------------------------------- Switching -------------------------------- */

/// A Vespera's network in range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VesperaNetwork {
    pub ssid: String,
    /// The computer is on it now.
    pub connected: bool,
}

/// The Vespera networks in range (and the current one, which some systems
/// leave out of the list), without duplicates, sorted by name.
pub fn find_vesperas(wifi: &dyn Wifi) -> Result<Vec<VesperaNetwork>, WifiError> {
    Ok(scan_vesperas(wifi)?.networks)
}

/// What one search of the Wi-Fi found for the Vespera.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VesperaScan {
    pub networks: Vec<VesperaNetwork>,
    /// The network the computer is on.
    pub current: Option<String>,
    /// The system gave no name, or hid some: a Vespera may be in range
    /// unseen, and the window offers to join its network by hand.
    pub names_unknown: bool,
}

/// [`find_vesperas`] with what the search could not see: one listing of the
/// networks in range.
pub fn scan_vesperas(wifi: &dyn Wifi) -> Result<VesperaScan, WifiError> {
    let scan = wifi.scan()?;
    let current = scan.current.filter(|name| is_known_name(name));
    let names_unknown = scan.hidden > 0 || scan.names.iter().all(|n| !is_known_name(n));
    let mut ssids = scan.names;
    ssids.extend(current.clone());
    ssids.retain(|ssid| is_vespera_network(ssid));
    ssids.sort();
    ssids.dedup();
    Ok(VesperaScan {
        networks: ssids
            .into_iter()
            .map(|ssid| VesperaNetwork {
                connected: current.as_deref() == Some(ssid.as_str()),
                ssid,
            })
            .collect(),
        current,
        names_unknown,
    })
}

/// A switch made: the Vespera's network, and the one to go back to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiSwitch {
    pub vespera: String,
    /// The network the computer was on before; `None` when it was on none,
    /// or already on the Vespera's (there is then nothing to go back to).
    pub previous: Option<String>,
}

/// A switch that could not be made or checked: the window asks the person
/// to join the network in the system's settings, then checks with [`is_on`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Error)]
#[serde(rename_all = "camelCase")]
#[error("the Wi-Fi could not be switched: {reason}")]
pub struct SwitchFailure {
    /// The network the computer was on before, to go back to afterwards.
    pub previous: Option<String>,
    /// Always `true`: the change is left to the person.
    pub manual: bool,
    pub reason: String,
}

impl SwitchFailure {
    #[must_use]
    pub fn code(&self) -> &'static str {
        "wifi_switch_manual"
    }
}

/// How many times [`switch_to`] reads the current network after joining,
/// and the pause between two readings: Windows joins in the background.
const SWITCH_CHECKS: u32 = 10;
const SWITCH_CHECK_PAUSE: Duration = Duration::from_millis(500);

/// Joins the Vespera's network `ssid`, remembering the network the computer
/// was on first, then checks that the computer is on it.
pub fn switch_to(wifi: &dyn Wifi, ssid: &str) -> Result<WifiSwitch, SwitchFailure> {
    switch_to_with_checks(wifi, ssid, SWITCH_CHECKS, SWITCH_CHECK_PAUSE)
}

/// [`switch_to`], reading the current network up to `checks` times with
/// `pause` between two readings.
pub fn switch_to_with_checks(
    wifi: &dyn Wifi,
    ssid: &str,
    checks: u32,
    pause: Duration,
) -> Result<WifiSwitch, SwitchFailure> {
    let previous = wifi.current_network().map_err(|error| SwitchFailure {
        previous: None,
        manual: true,
        reason: error.to_string(),
    })?;
    let failure = |reason: String| SwitchFailure {
        previous: previous.clone(),
        manual: true,
        reason,
    };
    if previous.as_deref() == Some(ssid) {
        return Ok(WifiSwitch {
            vespera: ssid.to_string(),
            previous: None,
        });
    }
    wifi.connect(ssid)
        .map_err(|error| failure(error.to_string()))?;
    for check in 0..checks.max(1) {
        if check > 0 {
            std::thread::sleep(pause);
        }
        if wifi.current_network().ok().flatten().as_deref() == Some(ssid) {
            return Ok(WifiSwitch {
                vespera: ssid.to_string(),
                previous,
            });
        }
    }
    Err(failure(format!("the computer is not on {ssid}")))
}

/// Whether the computer is on `ssid` now (the window's "Check the
/// connection" after a manual switch).
#[must_use]
pub fn is_on(wifi: &dyn Wifi, ssid: &str) -> bool {
    wifi.current_network().ok().flatten().as_deref() == Some(ssid)
}

/// The return to the network the person was on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RestoreOutcome {
    /// The computer is back on `network`.
    Restored { network: String },
    /// It could not go back: the window says "Reconnect the Wi-Fi to
    /// `network`".
    Failed { network: String },
    /// There was no network to go back to.
    NothingToRestore,
}

/// Goes back to `previous` (from [`WifiSwitch::previous`] or
/// [`SwitchFailure::previous`]).
#[must_use]
pub fn restore(wifi: &dyn Wifi, previous: Option<&str>) -> RestoreOutcome {
    let Some(network) = previous.filter(|n| !n.trim().is_empty()) else {
        return RestoreOutcome::NothingToRestore;
    };
    if is_on(wifi, network) {
        return RestoreOutcome::Restored {
            network: network.to_string(),
        };
    }
    let joined = wifi.connect(network).is_ok();
    let checked = joined
        && (0..SWITCH_CHECKS).any(|check| {
            if check > 0 {
                std::thread::sleep(SWITCH_CHECK_PAUSE);
            }
            is_on(wifi, network)
        });
    if checked {
        RestoreOutcome::Restored {
            network: network.to_string(),
        }
    } else {
        RestoreOutcome::Failed {
            network: network.to_string(),
        }
    }
}
