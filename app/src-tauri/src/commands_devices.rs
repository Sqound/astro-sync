//! « Détection automatique »: the smart telescopes found before the
//! detection. A Seestar or a DWARF plugged in over USB is a volume
//! (`astro_sync_core::smart_devices`, read only); a Vespera is read over its
//! own Wi-Fi network and FTP server (`astro_sync_core::vespera`): Astro Sync
//! remembers the network the computer is on, joins the Vespera's, lists its
//! observations, copies the ones ticked into the working folder, then goes
//! back to the network it remembered. The Vespera is never modified.
//!
//! Everything that touches the network goes through [`VesperaLink`]: the
//! system's Wi-Fi and FTP in the application, fakes in the tests.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};

use astro_sync_core::local_work::CancelFlag;
use astro_sync_core::smart_devices::{self, FoundDevice};
use astro_sync_core::vespera::{
    self, CopyOutcome, CopyProgress, FtpClient, FtpError, FtpSource, Observation, RestoreOutcome,
    RetryPolicy, SystemWifi, VesperaError, VesperaNetwork, Wifi,
};

use crate::commands::{local_work_of, run_blocking};
use crate::commands_night::{root_of, settings};
use crate::error::CommandError;
use crate::paths;

/// The progress of a copy from the Vespera (`CopyProgress`).
pub const VESPERA_COPY_EVENT: &str = "vespera-copy";

/// The folder of the working folder the observations are copied into.
pub const VESPERA_FOLDER: &str = "vespera";

/// Opens a connection to the Vespera's FTP server within the time given.
type Connector = dyn Fn(Duration) -> Result<Box<dyn FtpSource>, FtpError> + Send + Sync;

/// How long a reading or a copy waits for the Vespera to answer.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// How long the search waits for a Vespera at `10.0.0.1` when the name of
/// the current network cannot say (the devices plugged in are shown before).
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(2500);

/// The Wi-Fi and the FTP server the Vespera commands use.
#[derive(Clone)]
pub struct VesperaLink {
    wifi: Arc<RwLock<Arc<dyn Wifi>>>,
    ftp: Arc<RwLock<Arc<Connector>>>,
}

impl Default for VesperaLink {
    /// The system's Wi-Fi and the Vespera's FTP server at `10.0.0.1`.
    fn default() -> Self {
        Self::new(
            Arc::new(SystemWifi::new()),
            Arc::new(|timeout| {
                FtpClient::connect(
                    vespera::VESPERA_FTP_HOST,
                    vespera::VESPERA_FTP_PORT,
                    timeout,
                )
                .map(|client| Box::new(client) as Box<dyn FtpSource>)
            }),
        )
    }
}

impl VesperaLink {
    #[must_use]
    pub fn new(wifi: Arc<dyn Wifi>, ftp: Arc<Connector>) -> Self {
        Self {
            wifi: Arc::new(RwLock::new(wifi)),
            ftp: Arc::new(RwLock::new(ftp)),
        }
    }

    fn wifi(&self) -> Arc<dyn Wifi> {
        Arc::clone(&self.wifi.read().expect("wifi lock"))
    }

    fn connector(&self) -> Arc<Connector> {
        Arc::clone(&self.ftp.read().expect("ftp lock"))
    }
}

fn vespera_error(error: VesperaError) -> CommandError {
    CommandError::new(error.code(), error.to_string())
}

/// « Chercher à nouveau »: the Seestar and the DWARF plugged in now. Reads
/// only the folder each device writes.
#[tauri::command]
pub async fn smart_devices_find() -> Result<Vec<FoundDevice>, CommandError> {
    run_blocking(|| Ok(smart_devices::find_plugged_devices())).await
}

/// The Vespera networks in range, the network the computer is on (the one
/// it goes back to), and whether the system hid the names of the networks
/// (the window then offers to join the Vespera's network by hand).
///
/// When the name of the current network cannot say (unknown, or itself a
/// Vespera's), the search asks `10.0.0.1` briefly: `answering` when a
/// Vespera answers (the computer is on its network: shown connected at
/// once), `local_network_blocked` when macOS refused Astro Sync the local
/// network.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VesperaFound {
    pub networks: Vec<VesperaNetwork>,
    pub current: Option<String>,
    pub names_unknown: bool,
    pub answering: bool,
    pub local_network_blocked: bool,
}

/// What the Vespera's FTP server said to a short probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    Answers,
    Silent,
    Blocked,
}

fn probe(link: &VesperaLink, timeout: Duration) -> Probe {
    match (link.connector())(timeout) {
        Ok(_) => Probe::Answers,
        Err(FtpError::LocalNetworkBlocked(_)) => Probe::Blocked,
        Err(_) => Probe::Silent,
    }
}

/// Whether the name of the current network cannot settle where the computer
/// is: unknown (hidden by the system), or a Vespera's.
fn name_cannot_say(current: Option<&str>) -> bool {
    current.is_none_or(vespera::is_vespera_network)
}

pub(crate) fn find_with(link: &VesperaLink) -> VesperaFound {
    let wifi = link.wifi();
    // One listing of the networks in range per search.
    let mut found = match vespera::scan_vesperas(wifi.as_ref()) {
        Ok(scan) => VesperaFound {
            networks: scan.networks,
            current: scan.current,
            names_unknown: scan.names_unknown,
            answering: false,
            local_network_blocked: false,
        },
        // No Wi-Fi, or a system that does not say: no Vespera, never an error.
        Err(_) => VesperaFound {
            networks: Vec::new(),
            current: wifi.current_network().ok().flatten(),
            names_unknown: false,
            answering: false,
            local_network_blocked: false,
        },
    };
    if name_cannot_say(found.current.as_deref()) {
        match probe(link, PROBE_TIMEOUT) {
            Probe::Answers => found.answering = true,
            Probe::Blocked => found.local_network_blocked = true,
            Probe::Silent => {}
        }
    }
    found
}

#[tauri::command]
pub async fn vespera_find<R: Runtime>(app: AppHandle<R>) -> Result<VesperaFound, CommandError> {
    let link = app.state::<VesperaLink>().inner().clone();
    run_blocking(move || Ok(find_with(&link))).await
}

/// « Se connecter à la Vespera »: Astro Sync joins its network itself, or
/// asks the person to do it in the system's settings.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum VesperaConnect {
    /// On the Vespera's network: `previous` is the network to go back to.
    Connected { previous: Option<String> },
    /// The system refused: the person joins the network themselves, then
    /// « Vérifier la connexion ».
    Manual { previous: Option<String> },
}

pub(crate) fn connect_with(link: &VesperaLink, ssid: &str) -> VesperaConnect {
    match vespera::switch_to(link.wifi().as_ref(), ssid) {
        Ok(switch) => VesperaConnect::Connected {
            previous: switch.previous,
        },
        Err(failure) => VesperaConnect::Manual {
            previous: failure.previous,
        },
    }
}

#[tauri::command]
pub async fn vespera_connect<R: Runtime>(
    app: AppHandle<R>,
    ssid: String,
) -> Result<VesperaConnect, CommandError> {
    if !vespera::is_vespera_network(&ssid) {
        return Err(CommandError::new(
            "not_a_vespera",
            "This network is not a Vespera's.",
        ));
    }
    let link = app.state::<VesperaLink>().inner().clone();
    run_blocking(move || Ok(connect_with(&link, &ssid))).await
}

/// What « Vérifier la connexion » found.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum VesperaCheck {
    /// On the Vespera's network.
    On,
    /// No Vespera there (yet).
    Absent,
    /// macOS refused Astro Sync the local network: the window says where to
    /// allow it.
    Blocked,
}

/// Whether the computer is on a Vespera's network: on `ssid` by name, or,
/// when the name cannot settle it (no `ssid`: the names are hidden; the
/// current network unknown or itself a Vespera's), the Vespera's FTP server
/// answers at `10.0.0.1`.
pub(crate) fn check_with(link: &VesperaLink, ssid: Option<&str>) -> VesperaCheck {
    let wifi = link.wifi();
    let current = wifi.current_network().ok().flatten();
    if ssid.is_some() && ssid == current.as_deref() {
        return VesperaCheck::On;
    }
    if ssid.is_some() && !name_cannot_say(current.as_deref()) {
        return VesperaCheck::Absent;
    }
    match probe(link, CONNECT_TIMEOUT) {
        Probe::Answers => VesperaCheck::On,
        Probe::Silent => VesperaCheck::Absent,
        Probe::Blocked => VesperaCheck::Blocked,
    }
}

/// « Vérifier la connexion »: the computer is on the Vespera's network
/// (`ssid` absent when the system hid the names of the networks).
#[tauri::command]
pub async fn vespera_check<R: Runtime>(
    app: AppHandle<R>,
    ssid: Option<String>,
) -> Result<VesperaCheck, CommandError> {
    let link = app.state::<VesperaLink>().inner().clone();
    run_blocking(move || Ok(check_with(&link, ssid.as_deref()))).await
}

/// The observations on the Vespera, and where they are copied.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VesperaListing {
    pub observations: Vec<Observation>,
    pub folder: PathBuf,
}

pub(crate) fn list_with(link: &VesperaLink, folder: &Path) -> Result<VesperaListing, CommandError> {
    let mut source = (link.connector())(CONNECT_TIMEOUT).map_err(|e| vespera_error(e.into()))?;
    let observations =
        vespera::list_observations(source.as_mut(), folder).map_err(vespera_error)?;
    Ok(VesperaListing {
        observations,
        folder: folder.to_path_buf(),
    })
}

fn copy_folder<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, CommandError> {
    let paths = paths::resolve(app)?;
    Ok(root_of(&settings(&paths)?)?.join(VESPERA_FOLDER))
}

/// The observations read on the Vespera, each said new, copied or partly
/// copied by a reading before (read only on the Vespera).
#[tauri::command]
pub async fn vespera_list<R: Runtime>(app: AppHandle<R>) -> Result<VesperaListing, CommandError> {
    let link = app.state::<VesperaLink>().inner().clone();
    run_blocking(move || {
        let folder = copy_folder(&app)?;
        list_with(&link, &folder)
    })
    .await
}

pub(crate) fn copy_with(
    link: &VesperaLink,
    observations: &[Observation],
    folder: &Path,
    cancel: &CancelFlag,
    policy: &RetryPolicy,
    progress: &mut dyn FnMut(&CopyProgress),
) -> Result<CopyOutcome, CommandError> {
    std::fs::create_dir_all(folder).map_err(|e| vespera_error(e.into()))?;
    let connector = link.connector();
    let mut connect = || connector(CONNECT_TIMEOUT);
    vespera::copy_observations(&mut connect, observations, folder, cancel, policy, progress)
        .map_err(vespera_error)
}

/// « Copier et lire »: the observations ticked, copied into
/// `<working folder>/vespera/` (a copy lost on the way is said and resumed);
/// « Arrêter la copie » is `local_work_cancel`.
#[tauri::command]
pub async fn vespera_copy<R: Runtime>(
    app: AppHandle<R>,
    observations: Vec<Observation>,
) -> Result<CopyOutcome, CommandError> {
    let (cancel, _) = local_work_of(&app, None);
    let link = app.state::<VesperaLink>().inner().clone();
    run_blocking(move || {
        let folder = copy_folder(&app)?;
        let emitter = app.clone();
        let mut progress = move |step: &CopyProgress| {
            let _ = emitter.emit(VESPERA_COPY_EVENT, step);
        };
        copy_with(
            &link,
            &observations,
            &folder,
            &cancel,
            &RetryPolicy::default(),
            &mut progress,
        )
    })
    .await
}

/// The way back to the network the computer was on: done by Astro Sync, or
/// « Reconnectez le Wi-Fi à … » when it fails.
#[tauri::command]
pub async fn vespera_restore<R: Runtime>(
    app: AppHandle<R>,
    previous: Option<String>,
) -> Result<RestoreOutcome, CommandError> {
    let link = app.state::<VesperaLink>().inner().clone();
    run_blocking(move || Ok(vespera::restore(link.wifi().as_ref(), previous.as_deref()))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use astro_sync_core::vespera::fake::MemoryFtp;
    use astro_sync_core::vespera::{CopyState, FakeWifi};

    fn link(wifi: Arc<FakeWifi>, ftp: &MemoryFtp) -> VesperaLink {
        let shared = ftp.clone();
        VesperaLink::new(
            wifi,
            Arc::new(move |_timeout| {
                let mut connect = shared.connector();
                connect()
            }),
        )
    }

    fn temp(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("astro-sync-vespera-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn vespera_ftp() -> MemoryFtp {
        let ftp = MemoryFtp::new();
        let obs = "2026-05-14_observation_M65/01-images-initial";
        ftp.add_file(&format!("{obs}/img-0001.tiff"), vec![1_u8; 300]);
        ftp.add_file(&format!("{obs}/img-0001-tiff.json"), b"{}".to_vec());
        ftp
    }

    #[test]
    fn the_vespera_networks_in_range_and_the_network_to_go_back_to() {
        let wifi = Arc::new(FakeWifi::new());
        wifi.set_current(Some("Maison"));
        wifi.set_visible(&["Maison", "vespera-4f2a", "Vespera2_b1", "Voisin"]);
        let found = find_with(&link(Arc::clone(&wifi), &MemoryFtp::new()));
        let ssids: Vec<_> = found.networks.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(ssids.len(), 2, "{ssids:?}");
        assert!(ssids.contains(&"vespera-4f2a") && ssids.contains(&"Vespera2_b1"));
        assert_eq!(found.current.as_deref(), Some("Maison"));
    }

    #[test]
    fn hidden_names_are_said_and_the_listing_runs_once() {
        let wifi = Arc::new(FakeWifi::new());
        wifi.set_current(Some("Maison"));
        wifi.set_hidden(4);
        let found = find_with(&link(Arc::clone(&wifi), &MemoryFtp::new()));
        assert!(found.networks.is_empty());
        assert!(found.names_unknown, "a Vespera may be there, unseen");
        assert_eq!(found.current.as_deref(), Some("Maison"));
        assert_eq!(wifi.scans(), 1, "one listing per search");
        let json = serde_json::to_value(&found).unwrap();
        assert_eq!(json["namesUnknown"], serde_json::json!(true));
    }

    #[test]
    fn the_check_asks_the_vespera_when_the_name_cannot_say() {
        let wifi = Arc::new(FakeWifi::new());
        let ftp = vespera_ftp();
        // Names hidden, current network unknown: the FTP server answers.
        let on = link(Arc::clone(&wifi), &ftp);
        assert_eq!(check_with(&on, None), VesperaCheck::On);
        ftp.set_unreachable(true);
        assert_eq!(check_with(&on, None), VesperaCheck::Absent);
        // macOS refused the local network: said as such.
        ftp.set_blocked(true);
        assert_eq!(check_with(&on, None), VesperaCheck::Blocked);
        ftp.set_blocked(false);
        // On the Vespera's network by name: no need to ask it.
        wifi.set_current(Some("vespera-4f2a"));
        assert_eq!(check_with(&on, Some("vespera-4f2a")), VesperaCheck::On);
        // On the home network: never a probe, never on.
        ftp.set_unreachable(false);
        wifi.set_current(Some("Maison"));
        let before = ftp.connections();
        assert_eq!(check_with(&on, Some("vespera-4f2a")), VesperaCheck::Absent);
        assert_eq!(ftp.connections(), before, "no probe on a known network");
        // A network that looks like a Vespera's but not the one named: asked.
        wifi.set_current(Some("Vespera2_b1"));
        assert_eq!(check_with(&on, Some("vespera-4f2a")), VesperaCheck::On);
        assert_eq!(
            serde_json::to_value(VesperaCheck::Blocked).unwrap(),
            serde_json::json!("blocked")
        );
    }

    #[test]
    fn the_search_asks_the_vespera_briefly_when_the_network_is_unknown() {
        let wifi = Arc::new(FakeWifi::new());
        wifi.set_hidden(3);
        let ftp = vespera_ftp();
        let timeouts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&timeouts);
        let shared = ftp.clone();
        let link = VesperaLink::new(
            Arc::clone(&wifi) as Arc<dyn Wifi>,
            Arc::new(move |timeout| {
                seen.lock().unwrap().push(timeout);
                let mut connect = shared.connector();
                connect()
            }),
        );
        // Current network unknown: a Vespera answers, shown connected.
        let found = find_with(&link);
        assert!(found.answering && !found.local_network_blocked);
        assert_eq!(timeouts.lock().unwrap().as_slice(), &[PROBE_TIMEOUT]);
        assert!(PROBE_TIMEOUT <= Duration::from_secs(3));
        let json = serde_json::to_value(&found).unwrap();
        assert_eq!(json["answering"], serde_json::json!(true));
        // macOS refused the local network: said.
        ftp.set_blocked(true);
        let found = find_with(&link);
        assert!(!found.answering && found.local_network_blocked);
        assert_eq!(
            serde_json::to_value(&found).unwrap()["localNetworkBlocked"],
            serde_json::json!(true)
        );
        ftp.set_blocked(false);
        // Nothing there: neither.
        ftp.set_unreachable(true);
        let found = find_with(&link);
        assert!(!found.answering && !found.local_network_blocked);
        ftp.set_unreachable(false);
        // On a Vespera's network by name: asked too.
        wifi.set_current(Some("Vespera2_b1"));
        assert!(find_with(&link).answering);
        // On the home network by name: never asked.
        wifi.set_current(Some("Maison"));
        let asked = timeouts.lock().unwrap().len();
        assert!(!find_with(&link).answering);
        assert_eq!(timeouts.lock().unwrap().len(), asked);
    }

    #[test]
    fn a_connection_remembers_the_network_and_a_refusal_asks_the_person() {
        let wifi = Arc::new(FakeWifi::new());
        wifi.set_current(Some("Maison"));
        wifi.set_visible(&["Maison", "vespera-4f2a", "vespera-b1"]);
        wifi.refuse("vespera-b1");
        let link = link(Arc::clone(&wifi), &MemoryFtp::new());
        assert_eq!(
            connect_with(&link, "vespera-4f2a"),
            VesperaConnect::Connected {
                previous: Some("Maison".to_string())
            }
        );
        // Back home, then a Vespera that refuses.
        assert!(matches!(
            vespera::restore(link.wifi().as_ref(), Some("Maison")),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(
            connect_with(&link, "vespera-b1"),
            VesperaConnect::Manual {
                previous: Some("Maison".to_string())
            }
        );
    }

    #[test]
    fn the_observations_are_listed_copied_then_said_already_copied() {
        let wifi = Arc::new(FakeWifi::new());
        let ftp = vespera_ftp();
        let link = link(wifi, &ftp);
        let folder = temp("copy").join(VESPERA_FOLDER);
        std::fs::create_dir_all(&folder).unwrap();
        let listing = list_with(&link, &folder).unwrap();
        assert_eq!(listing.observations.len(), 1);
        assert_eq!(listing.observations[0].copied, CopyState::New);
        let policy = RetryPolicy::new(2, Duration::ZERO).with_sleeper(|_| {});
        let mut events = 0;
        let outcome = copy_with(
            &link,
            &listing.observations,
            &folder,
            &CancelFlag::new(),
            &policy,
            &mut |_| events += 1,
        )
        .unwrap();
        assert_eq!(outcome.files, 2);
        assert!(events > 0, "the copy says where it is");
        let copied = folder.join("2026-05-14_observation_M65/01-images-initial/img-0001.tiff");
        assert_eq!(std::fs::metadata(copied).unwrap().len(), 300);
        let again = list_with(&link, &folder).unwrap();
        assert_eq!(again.observations[0].copied, CopyState::Copied);
    }

    #[test]
    fn a_vespera_lost_during_the_copy_is_said_and_the_copy_resumes() {
        let ftp = vespera_ftp();
        ftp.drop_once_after(100);
        let link = link(Arc::new(FakeWifi::new()), &ftp);
        let folder = temp("lost");
        let listing = list_with(&link, &folder).unwrap();
        let policy = RetryPolicy::new(3, Duration::ZERO).with_sleeper(|_| {});
        let mut lost = false;
        let outcome = copy_with(
            &link,
            &listing.observations,
            &folder,
            &CancelFlag::new(),
            &policy,
            &mut |step| lost |= step.lost,
        )
        .unwrap();
        assert!(lost, "the loss is said");
        assert_eq!(outcome.files, 2);
    }

    #[test]
    fn the_mac_app_asks_for_the_local_network() {
        // Merged by Tauri into the bundle's Info.plist: without it macOS
        // refuses the Vespera's FTP server silently.
        let plist = include_str!("../Info.plist");
        assert!(plist.contains("<key>NSLocalNetworkUsageDescription</key>"));
        assert!(plist.contains("Astro Sync reads the images of your smart telescope"));
    }

    #[test]
    fn a_vespera_refused_by_the_system_is_a_code_the_window_explains() {
        let ftp = vespera_ftp();
        ftp.set_blocked(true);
        let link = link(Arc::new(FakeWifi::new()), &ftp);
        let error = list_with(&link, &temp("blocked")).unwrap_err();
        assert_eq!(error.code, "local_network_blocked");
    }

    #[test]
    fn an_unreachable_vespera_is_a_code_the_window_explains() {
        let ftp = MemoryFtp::new();
        ftp.set_unreachable(true);
        let link = link(Arc::new(FakeWifi::new()), &ftp);
        let error = list_with(&link, &temp("unreachable")).unwrap_err();
        assert_eq!(error.code, "vespera_unreachable");
    }
}
