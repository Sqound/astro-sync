//! The tests of the Vespera's reading. Nothing here touches the computer's
//! Wi-Fi (the system commands get canned outputs) and the only network
//! connections are to the fake FTP servers the tests start on 127.0.0.1.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::copy::{CopyProgress, CopyState, RetryPolicy, copy_observations, list_observations};
use super::fake::MemoryFtp;
use super::ftp::{self, FtpClient, FtpError, FtpSource};
use super::wifi::{
    self, CommandOutput, CommandRunner, FakeWifi, Platform, RestoreOutcome, SystemWifi, Wifi,
};
use super::*;
use crate::local_work::CancelFlag;
use crate::test_support::TempDir;

/* ------------------------------- Networks ------------------------------- */

#[test]
fn vespera_networks_are_recognised_by_their_prefix() {
    assert!(is_vespera_network("vespera-4f2a"));
    assert!(is_vespera_network("Vespera2_1234"));
    assert!(is_vespera_network("VESPERA"));
    assert!(!is_vespera_network("vesper"));
    assert!(!is_vespera_network("Home-vespera"));
    assert!(!is_vespera_network(""));
    assert!(!is_vespera_network("véspera-1"));
}

/* ------------------------- System Wi-Fi, canned ------------------------- */

/// Answers each command from a table and records every call; runs nothing.
#[derive(Default)]
struct CannedRunner {
    answers: BTreeMap<String, CommandOutput>,
    calls: Mutex<Vec<String>>,
}

impl CannedRunner {
    fn answer(mut self, command: &str, success: bool, stdout: &str) -> Self {
        self.answers.insert(
            command.to_string(),
            CommandOutput {
                success,
                stdout: stdout.to_string(),
                stderr: String::new(),
            },
        );
        self
    }
}

impl CommandRunner for Arc<CannedRunner> {
    fn run(&self, program: &str, args: &[String]) -> std::io::Result<CommandOutput> {
        let line = format!("{program} {}", args.join(" "));
        self.calls.lock().unwrap().push(line.clone());
        self.answers
            .get(&line)
            .cloned()
            .ok_or_else(|| std::io::Error::other(format!("no canned answer for {line}")))
    }
}

const MAC_PORTS: &str = "\nHardware Port: Ethernet\nDevice: en1\nEthernet Address: aa\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: bb\n";

const MAC_PROFILER: &str = r#"{"SPAirPortDataType":[{"spairport_airport_interfaces":[{"_name":"en0",
 "spairport_current_network_information":{"_name":"Home","spairport_network_channel":"36"},
 "spairport_airport_other_local_wireless_networks":[{"_name":"vespera-4f2a"},{"_name":"Neighbour"},{"_name":"<redacted>"}]}]}]}"#;

#[test]
fn macos_outputs_are_read() {
    assert_eq!(
        wifi::parse_mac_wifi_device(MAC_PORTS).as_deref(),
        Some("en0")
    );
    assert_eq!(
        wifi::parse_mac_current_network("Current Wi-Fi Network: My: Net\n").as_deref(),
        Some("My: Net")
    );
    assert_eq!(
        wifi::parse_mac_current_network("You are not associated with an AirPort network.\n"),
        None
    );
    let airport = wifi::parse_mac_airport_json(MAC_PROFILER);
    assert_eq!(airport.current.as_deref(), Some("Home"));
    assert_eq!(airport.others, vec!["vespera-4f2a", "Neighbour"]);
    assert_eq!(
        wifi::parse_mac_airport_json("not json"),
        wifi::MacAirport::default()
    );
}

/// `ipconfig getsummary en0` as macOS writes it (shortened): `BSSID` and
/// `NetworkID` come before the `SSID` line.
const MAC_SUMMARY: &str = "<dictionary> {\n  BSSID : 00:11:22:33:44:55\n  IPv4 : <array> {\n    0 : <dictionary> {\n      ConfigMethod : DHCP\n    }\n  }\n  InterfaceType : WiFi\n  NetworkID : <redacted>\n  SSID : Home\n  Security : WPA2_PSK\n}\n";

/// `system_profiler SPAirPortDataType -json` without the location
/// permission: every name hidden.
const MAC_PROFILER_REDACTED: &str = r#"{"SPAirPortDataType":[{"spairport_airport_interfaces":[{"_name":"en0",
 "spairport_current_network_information":{"_name":"<redacted>"},
 "spairport_airport_other_local_wireless_networks":[{"_name":"<redacted>"},{"_name":"<redacted>"},{"_name":"<redacted>"}]}]}]}"#;

#[test]
fn macos_ipconfig_names_the_current_network() {
    assert_eq!(
        wifi::parse_ipconfig_ssid(MAC_SUMMARY).as_deref(),
        Some("Home")
    );
    assert_eq!(
        wifi::parse_ipconfig_ssid("  BSSID : aa\n  SSID : <redacted>\n"),
        None,
        "a hidden name is unknown, never a name"
    );
    assert_eq!(wifi::parse_ipconfig_ssid("  BSSID : aa\n"), None);
    assert_eq!(
        wifi::parse_ipconfig_ssid("  SSID : My : Net\n").as_deref(),
        Some("My : Net")
    );
    assert_eq!(
        wifi::parse_mac_current_network("Current Wi-Fi Network: <redacted>\n"),
        None
    );
}

#[test]
fn macos_hidden_names_are_counted_never_taken_for_names() {
    let airport = wifi::parse_mac_airport_json(MAC_PROFILER_REDACTED);
    assert_eq!(airport.current, None);
    assert!(airport.others.is_empty());
    assert_eq!(airport.hidden, 3);
    assert!(!wifi::is_known_name("<redacted>"));
    assert!(!wifi::is_known_name("  "));
    assert!(wifi::is_known_name("vespera-4f2a"));
}

fn mac_runner(summary: &str, airport: &str, profiler: &str) -> Arc<CannedRunner> {
    Arc::new(
        CannedRunner::default()
            .answer(
                "/usr/sbin/networksetup -listallhardwareports",
                true,
                MAC_PORTS,
            )
            .answer("/usr/sbin/ipconfig getsummary en0", true, summary)
            .answer(
                "/usr/sbin/networksetup -getairportnetwork en0",
                true,
                airport,
            )
            .answer(
                "/usr/sbin/system_profiler SPAirPortDataType -json",
                true,
                profiler,
            )
            .answer(
                "/usr/sbin/networksetup -setairportnetwork en0 vespera-4f2a",
                true,
                "",
            )
            .answer(
                "/usr/sbin/networksetup -setairportnetwork en0 Gone",
                true,
                "Could not find network Gone.\n",
            ),
    )
}

fn count(runner: &CannedRunner, end: &str) -> usize {
    runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.ends_with(end))
        .count()
}

#[test]
fn macos_system_wifi_builds_its_commands() {
    let runner = mac_runner(
        MAC_SUMMARY,
        "You are not associated with an AirPort network.\n",
        MAC_PROFILER,
    );
    let wifi = SystemWifi::with_runner(Platform::MacOs, Box::new(Arc::clone(&runner)));
    // `ipconfig` names the network although `networksetup` says "not
    // associated", and the system profiler is never asked for it.
    assert_eq!(wifi.current_network().unwrap().as_deref(), Some("Home"));
    assert_eq!(count(&runner, "SPAirPortDataType -json"), 0);
    assert_eq!(count(&runner, "-getairportnetwork en0"), 0);
    let mut visible = wifi.visible_networks().unwrap();
    visible.sort();
    assert_eq!(visible, vec!["Home", "Neighbour", "vespera-4f2a"]);
    wifi.connect("vespera-4f2a").unwrap();
    let error = wifi.connect("Gone").unwrap_err();
    assert_eq!(error.code(), "wifi_connect_failed");
    assert_eq!(
        count(&runner, "-listallhardwareports"),
        1,
        "the device is looked up once"
    );
}

#[test]
fn macos_networksetup_is_the_fallback_of_ipconfig() {
    let runner = mac_runner(
        "<dictionary> {\n  InterfaceType : WiFi\n}\n",
        "Current Wi-Fi Network: Home\n",
        MAC_PROFILER,
    );
    let wifi = SystemWifi::with_runner(Platform::MacOs, Box::new(Arc::clone(&runner)));
    assert_eq!(wifi.current_network().unwrap().as_deref(), Some("Home"));
    assert_eq!(count(&runner, "-getairportnetwork en0"), 1);
}

#[test]
fn macos_search_runs_the_system_profiler_once() {
    let runner = mac_runner(
        MAC_SUMMARY,
        "You are not associated with an AirPort network.\n",
        MAC_PROFILER,
    );
    let wifi = SystemWifi::with_runner(Platform::MacOs, Box::new(Arc::clone(&runner)));
    let found = scan_vesperas(&wifi).unwrap();
    assert_eq!(found.current.as_deref(), Some("Home"));
    assert_eq!(found.networks.len(), 1);
    assert_eq!(found.networks[0].ssid, "vespera-4f2a");
    assert!(found.names_unknown, "one name is hidden");
    assert_eq!(count(&runner, "SPAirPortDataType -json"), 1);
}

#[test]
fn macos_hidden_names_say_the_names_are_unknown() {
    let runner = mac_runner(
        MAC_SUMMARY,
        "You are not associated with an AirPort network.\n",
        MAC_PROFILER_REDACTED,
    );
    let wifi = SystemWifi::with_runner(Platform::MacOs, Box::new(Arc::clone(&runner)));
    let found = scan_vesperas(&wifi).unwrap();
    assert!(found.networks.is_empty());
    assert!(found.names_unknown);
    assert_eq!(found.current.as_deref(), Some("Home"));
    assert_eq!(
        serde_json::to_value(&found).unwrap(),
        serde_json::json!({"networks": [], "current": "Home", "namesUnknown": true})
    );
}

#[test]
fn a_scan_with_names_is_not_unknown() {
    let wifi = FakeWifi::new();
    wifi.set_visible(&["Home", "Neighbour"]);
    let found = scan_vesperas(&wifi).unwrap();
    assert!(!found.names_unknown);
    assert_eq!(wifi.scans(), 1);
    wifi.set_hidden(2);
    assert!(scan_vesperas(&wifi).unwrap().names_unknown);
    wifi.set_visible(&[]);
    wifi.set_hidden(0);
    assert!(
        scan_vesperas(&wifi).unwrap().names_unknown,
        "no name at all"
    );
}

#[test]
fn windows_outputs_are_read_and_commands_built() {
    let interfaces = "\n    Name                   : Wi-Fi\n    State                  : connected\n    SSID                   : vespera-4f2a\n    BSSID                  : 00:11:22:33:44:55\n";
    let networks = "\nInterface name : Wi-Fi\nThere are 3 networks currently visible.\n\nSSID 1 : Home\n    Network type            : Infrastructure\nSSID 2 : Vespera2_77\nSSID 3 : \n";
    assert_eq!(
        wifi::parse_netsh_current(interfaces).as_deref(),
        Some("vespera-4f2a")
    );
    assert_eq!(
        wifi::parse_netsh_current("    State : disconnected\n"),
        None
    );
    assert_eq!(
        wifi::parse_netsh_networks(networks),
        vec!["Home", "Vespera2_77"]
    );

    let runner = Arc::new(
        CannedRunner::default()
            .answer("netsh wlan show interfaces", true, interfaces)
            .answer("netsh wlan show networks", true, networks)
            .answer(
                "netsh wlan connect name=Vespera2_77 ssid=Vespera2_77",
                true,
                "Connection request was completed successfully.\n",
            )
            .answer(
                "netsh wlan connect name=Home ssid=Home",
                false,
                "There is no profile \"Home\" assigned to the specified interface.\n",
            ),
    );
    let wifi = SystemWifi::with_runner(Platform::Windows, Box::new(Arc::clone(&runner)));
    assert_eq!(
        wifi.current_network().unwrap().as_deref(),
        Some("vespera-4f2a")
    );
    assert_eq!(wifi.visible_networks().unwrap().len(), 2);
    wifi.connect("Vespera2_77").unwrap();
    assert!(wifi.connect("Home").is_err());
}

#[test]
fn linux_outputs_are_read_with_their_escapes() {
    assert_eq!(
        wifi::split_nmcli_terse(r"yes:My\:Net\\x"),
        vec!["yes", r"My:Net\x"]
    );
    let active = "no:Home\nyes:vespera\\:4f2a\nno:\n";
    assert_eq!(
        wifi::parse_nmcli_active(active).as_deref(),
        Some("vespera:4f2a")
    );
    assert_eq!(wifi::parse_nmcli_active("no:Home\n"), None);
    assert_eq!(
        wifi::parse_nmcli_ssids("Home\n\nVespera-1\nA\\:B\n"),
        vec!["Home", "Vespera-1", "A:B"]
    );

    let runner = Arc::new(
        CannedRunner::default()
            .answer("nmcli -t -f ACTIVE,SSID dev wifi", true, active)
            .answer("nmcli -t -f SSID dev wifi list", true, "Home\nvespera-9\n")
            .answer(
                "nmcli dev wifi connect vespera-9",
                true,
                "Device 'wlan0' successfully activated.\n",
            )
            .answer(
                "nmcli dev wifi connect Home",
                false,
                "Error: Connection activation failed.\n",
            ),
    );
    let wifi = SystemWifi::with_runner(Platform::Linux, Box::new(Arc::clone(&runner)));
    assert_eq!(
        wifi.current_network().unwrap().as_deref(),
        Some("vespera:4f2a")
    );
    assert_eq!(wifi.visible_networks().unwrap(), vec!["Home", "vespera-9"]);
    wifi.connect("vespera-9").unwrap();
    assert!(wifi.connect("Home").is_err());
}

#[test]
fn a_failing_command_is_a_wifi_error() {
    let runner = Arc::new(CannedRunner::default().answer(
        "nmcli -t -f ACTIVE,SSID dev wifi",
        false,
        "Error: NetworkManager is not running.",
    ));
    let wifi = SystemWifi::with_runner(Platform::Linux, Box::new(runner));
    assert_eq!(wifi.current_network().unwrap_err().code(), "wifi_command");
    assert_eq!(wifi.visible_networks().unwrap_err().code(), "wifi_command");
}

/* ------------------------------- Switching ------------------------------- */

#[test]
fn vesperas_are_found_deduplicated_and_sorted() {
    let wifi = FakeWifi::new();
    wifi.set_visible(&["Home", "vespera-b", "Vespera2_a", "vespera-b"]);
    wifi.set_current(Some("vespera-c"));
    let found = find_vesperas(&wifi).unwrap();
    let names: Vec<_> = found.iter().map(|n| n.ssid.as_str()).collect();
    assert_eq!(names, vec!["Vespera2_a", "vespera-b", "vespera-c"]);
    assert!(found[2].connected);
    assert!(!found[0].connected);
    assert_eq!(
        serde_json::to_value(&found[2]).unwrap(),
        serde_json::json!({"ssid": "vespera-c", "connected": true})
    );
    wifi.set_unavailable(true);
    assert!(find_vesperas(&wifi).is_err());
}

#[test]
fn switching_remembers_the_previous_network() {
    let wifi = FakeWifi::new();
    wifi.set_current(Some("Home"));
    let switch = switch_to(&wifi, "vespera-4f2a").unwrap();
    assert_eq!(switch.vespera, "vespera-4f2a");
    assert_eq!(switch.previous.as_deref(), Some("Home"));
    assert!(is_on(&wifi, "vespera-4f2a"));
    assert_eq!(wifi.connects(), vec!["vespera-4f2a"]);
}

#[test]
fn switching_to_the_current_network_does_nothing() {
    let wifi = FakeWifi::new();
    wifi.set_current(Some("vespera-4f2a"));
    let switch = switch_to(&wifi, "vespera-4f2a").unwrap();
    assert_eq!(switch.previous, None);
    assert!(wifi.connects().is_empty());
}

#[test]
fn a_failed_switch_asks_for_a_manual_one() {
    let wifi = FakeWifi::new();
    wifi.set_current(Some("Home"));
    wifi.refuse("vespera-4f2a");
    let failure = switch_to(&wifi, "vespera-4f2a").unwrap_err();
    assert!(failure.manual);
    assert_eq!(failure.previous.as_deref(), Some("Home"));
    assert_eq!(failure.code(), "wifi_switch_manual");
    assert!(!is_on(&wifi, "vespera-4f2a"));

    // Accepted, but the computer stays where it was: checked, then manual.
    let wifi = FakeWifi::new();
    wifi.set_current(Some("Home"));
    wifi.ignore("vespera-4f2a");
    let failure =
        wifi::switch_to_with_checks(&wifi, "vespera-4f2a", 3, Duration::ZERO).unwrap_err();
    assert_eq!(failure.previous.as_deref(), Some("Home"));
    let json = serde_json::to_value(&failure).unwrap();
    assert_eq!(json["manual"], true);
    assert_eq!(json["previous"], "Home");

    let wifi = FakeWifi::new();
    wifi.set_unavailable(true);
    assert!(switch_to(&wifi, "vespera-4f2a").unwrap_err().manual);
}

#[test]
fn restoring_goes_back_or_says_what_to_do() {
    let wifi = FakeWifi::new();
    wifi.set_current(Some("vespera-4f2a"));
    assert_eq!(
        restore(&wifi, Some("Home")),
        RestoreOutcome::Restored {
            network: "Home".into()
        }
    );
    assert_eq!(wifi.current().as_deref(), Some("Home"));

    wifi.set_current(Some("vespera-4f2a"));
    wifi.refuse("Home");
    let failed = restore(&wifi, Some("Home"));
    assert_eq!(
        failed,
        RestoreOutcome::Failed {
            network: "Home".into()
        }
    );
    assert_eq!(
        serde_json::to_value(&failed).unwrap(),
        serde_json::json!({"kind": "failed", "network": "Home"})
    );

    let nothing = restore(&wifi, None);
    assert_eq!(nothing, RestoreOutcome::NothingToRestore);
    assert_eq!(
        serde_json::to_value(&nothing).unwrap(),
        serde_json::json!({"kind": "nothing-to-restore"})
    );
}

/* ------------------------------ FTP parsing ------------------------------ */

#[test]
fn write_commands_are_refused_before_being_sent() {
    for verb in [
        "STOR", "DELE", "RNFR", "RNTO", "MKD", "RMD", "APPE", "SITE", "stor",
    ] {
        let error = ftp::read_only_line(verb, Some("x")).unwrap_err();
        assert!(matches!(error, FtpError::NotReadOnly(_)), "{verb}");
    }
    assert!(matches!(
        ftp::read_only_line("RETR", Some("a\r\nDELE b")),
        Err(FtpError::NotReadOnly(_))
    ));
    assert_eq!(
        ftp::read_only_line("retr", Some("a b")).unwrap(),
        "RETR a b\r\n"
    );
}

#[test]
fn listings_and_passive_replies_are_read() {
    let mlsd = "type=cdir; .\r\ntype=dir;modify=20260514; 2026-05-14_observation_M 27\r\ntype=file;size=1234; img-0001.tiff\r\n";
    let entries = ftp::parse_mlsd(mlsd);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "2026-05-14_observation_M 27");
    assert!(entries[0].is_dir);
    assert_eq!(entries[1].size, 1234);

    let list = "total 2\r\ndrwxr-xr-x 1 owner group 0 May 14 22:10 2026-05-14_observation_M 27\r\n-rw-r--r-- 1 owner group 99 May 14 22:10 img 1.tiff\r\nlrwxrwxrwx 1 o g 4 May 14 22:10 link -> target\r\n05-14-26  10:10PM       <DIR>          dos folder\r\n05-14-26  10:10PM                  42 dos.json\r\n";
    let entries = ftp::parse_list(list);
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "2026-05-14_observation_M 27",
            "img 1.tiff",
            "link",
            "dos folder",
            "dos.json"
        ]
    );
    assert!(entries[0].is_dir && entries[3].is_dir);
    assert_eq!(entries[1].size, 99);
    assert_eq!(entries[4].size, 42);

    assert_eq!(
        ftp::parse_epsv_port("Entering Extended Passive Mode (|||50123|)").unwrap(),
        50123
    );
    assert_eq!(
        ftp::parse_pasv_port("Entering Passive Mode (10,0,0,1,195,80)").unwrap(),
        195 * 256 + 80
    );
    assert!(ftp::parse_pasv_port("garbage").is_err());
}

/* --------------------------- The fake TCP server --------------------------- */

#[derive(Clone, Copy)]
struct ServerOptions {
    epsv: bool,
    mlsd: bool,
    /// The first RETR closes the control connection after a few bytes.
    drop_first_retr: bool,
}

/// A tiny FTP server on 127.0.0.1 serving `files` (absolute paths), recording
/// every command line it receives.
struct FakeServer {
    port: u16,
    received: Arc<Mutex<Vec<String>>>,
}

impl FakeServer {
    fn start(files: &[(&str, &[u8])], options: ServerOptions) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::new()));
        let files: BTreeMap<String, Vec<u8>> = files
            .iter()
            .map(|(path, bytes)| ((*path).to_string(), bytes.to_vec()))
            .collect();
        let log = Arc::clone(&received);
        let files = Arc::new(files);
        let drop_retr = Arc::new(AtomicBool::new(options.drop_first_retr));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let (files, log, drop_retr) =
                    (Arc::clone(&files), Arc::clone(&log), Arc::clone(&drop_retr));
                std::thread::spawn(move || serve(stream, &files, options, &log, &drop_retr));
            }
        });
        Self { port, received }
    }

    fn received(&self) -> Vec<String> {
        self.received.lock().unwrap().clone()
    }
}

fn serve(
    stream: TcpStream,
    files: &BTreeMap<String, Vec<u8>>,
    options: ServerOptions,
    log: &Mutex<Vec<String>>,
    drop_retr: &AtomicBool,
) {
    fn send(w: &mut TcpStream, text: &str) -> bool {
        w.write_all(text.as_bytes()).is_ok()
    }
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);
    send(
        &mut writer,
        "220-Welcome\r\n220-to the fake\r\n220 ready\r\n",
    );
    let mut data: Option<TcpListener> = None;
    let mut rest = 0_usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end().to_string();
        log.lock().unwrap().push(line.clone());
        let (verb, argument) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        let path = if argument.starts_with('/') {
            argument.to_string()
        } else {
            format!("/{argument}")
        };
        match verb {
            "USER" => send(&mut writer, "331 any password\r\n"),
            "PASS" => send(&mut writer, "230 in\r\n"),
            "TYPE" => send(&mut writer, "200 binary\r\n"),
            "EPSV" if options.epsv => {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                data = Some(listener);
                send(
                    &mut writer,
                    &format!("229 Entering Extended Passive Mode (|||{port}|)\r\n"),
                )
            }
            "PASV" => {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                data = Some(listener);
                send(
                    &mut writer,
                    &format!(
                        "227 Entering Passive Mode (127,0,0,1,{},{})\r\n",
                        port / 256,
                        port % 256
                    ),
                )
            }
            "MLSD" | "LIST" if verb == "LIST" || options.mlsd => {
                let dir = path.trim_end_matches('/').to_string();
                let prefix = format!("{dir}/");
                let mut entries: BTreeMap<String, (bool, usize)> = BTreeMap::new();
                for (file, bytes) in files {
                    if let Some(rest) = file.strip_prefix(&prefix) {
                        match rest.split_once('/') {
                            Some((folder, _)) => {
                                entries.insert(folder.to_string(), (true, 0));
                            }
                            None => {
                                entries.insert(rest.to_string(), (false, bytes.len()));
                            }
                        }
                    }
                }
                if entries.is_empty() {
                    send(&mut writer, "550 no such folder\r\n");
                    continue;
                }
                let Some(listener) = data.take() else {
                    send(&mut writer, "425 no data connection\r\n");
                    continue;
                };
                send(&mut writer, "150 here it comes\r\n");
                let (mut channel, _) = listener.accept().unwrap();
                for (name, (is_dir, size)) in entries {
                    let line = if verb == "MLSD" {
                        let kind = if is_dir { "dir" } else { "file" };
                        format!("type={kind};size={size}; {name}\r\n")
                    } else {
                        let kind = if is_dir { 'd' } else { '-' };
                        format!("{kind}rw-r--r-- 1 owner group {size} May 14 22:10 {name}\r\n")
                    };
                    channel.write_all(line.as_bytes()).unwrap();
                }
                drop(channel);
                send(&mut writer, "226 done\r\n")
            }
            "REST" => {
                rest = argument.parse().unwrap();
                send(&mut writer, "350 restarting\r\n")
            }
            "RETR" => {
                let Some(bytes) = files.get(&path) else {
                    send(&mut writer, "550 no such file\r\n");
                    continue;
                };
                let Some(listener) = data.take() else {
                    send(&mut writer, "425 no data connection\r\n");
                    continue;
                };
                send(&mut writer, "150 here it comes\r\n");
                let (mut channel, _) = listener.accept().unwrap();
                let from = std::mem::take(&mut rest).min(bytes.len());
                if drop_retr.swap(false, Ordering::SeqCst) {
                    let _ = channel.write_all(&bytes[from..(from + 2).min(bytes.len())]);
                    // The device goes away: no 226, the connection closes.
                    return;
                }
                channel.write_all(&bytes[from..]).unwrap();
                drop(channel);
                send(&mut writer, "226 done\r\n")
            }
            "QUIT" => {
                send(&mut writer, "221 bye\r\n");
                return;
            }
            _ => send(&mut writer, "502 not implemented\r\n"),
        };
    }
}

const WRITE_COMMANDS: [&str; 8] = ["STOR", "DELE", "RNFR", "RNTO", "MKD", "RMD", "APPE", "SITE"];

fn assert_only_read_commands(server: &FakeServer) {
    for line in server.received() {
        let verb = line.split(' ').next().unwrap().to_ascii_uppercase();
        assert!(
            !WRITE_COMMANDS.contains(&verb.as_str()),
            "a write command reached the server: {line}"
        );
        assert!(ftp::READ_ONLY_COMMANDS.contains(&verb.as_str()), "{line}");
    }
}

const TIMEOUT: Duration = Duration::from_secs(5);
const OBS: &str = "/2026-05-14_observation_M_27/01-images-initial";

fn server_files() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            format!("{OBS}/img-0001.tiff"),
            b"TIFF-BYTES-0123456789".to_vec(),
        ),
        (format!("{OBS}/img-0001-tiff.json"), b"{\"a\":1}".to_vec()),
    ]
}

fn start(options: ServerOptions) -> FakeServer {
    let files = server_files();
    let borrowed: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    FakeServer::start(&borrowed, options)
}

#[test]
fn the_client_lists_and_retrieves_with_epsv_and_mlsd() {
    let server = start(ServerOptions {
        epsv: true,
        mlsd: true,
        drop_first_retr: false,
    });
    let mut client = FtpClient::connect("127.0.0.1", server.port, TIMEOUT).unwrap();
    let root = client.list("/").unwrap();
    assert_eq!(root.len(), 1);
    assert!(root[0].is_dir);
    let images = client.list(OBS).unwrap();
    assert_eq!(images.len(), 2);

    let mut out = Vec::new();
    let mut pieces = 0;
    let read = client
        .retrieve(&format!("{OBS}/img-0001.tiff"), 0, &mut out, &mut |n| {
            pieces += n;
        })
        .unwrap();
    assert_eq!(out, b"TIFF-BYTES-0123456789");
    assert_eq!(read, 21);
    assert_eq!(pieces, 21);

    // A resume from byte 5: REST, then the rest only.
    let mut out = Vec::new();
    client
        .retrieve(&format!("{OBS}/img-0001.tiff"), 5, &mut out, &mut |_| {})
        .unwrap();
    assert_eq!(out, b"BYTES-0123456789");

    let missing = client.retrieve("/nothing", 0, &mut Vec::new(), &mut |_| {});
    assert!(matches!(missing, Err(FtpError::Refused { code: 550, .. })));
    client.quit();

    let received = server.received();
    assert!(received.contains(&"REST 5".to_string()));
    assert!(received.iter().any(|l| l.starts_with("MLSD")));
    assert!(!received.iter().any(|l| l.starts_with("LIST")));
    assert_only_read_commands(&server);
}

#[test]
fn the_client_falls_back_to_pasv_and_list() {
    let server = start(ServerOptions {
        epsv: false,
        mlsd: false,
        drop_first_retr: false,
    });
    let mut client = FtpClient::connect("127.0.0.1", server.port, TIMEOUT).unwrap();
    let images = client.list(OBS).unwrap();
    let mut names: Vec<_> = images.iter().map(|e| e.name.clone()).collect();
    names.sort();
    assert_eq!(names, vec!["img-0001-tiff.json", "img-0001.tiff"]);
    assert_eq!(
        images
            .iter()
            .find(|e| e.name == "img-0001.tiff")
            .unwrap()
            .size,
        21
    );
    let mut out = Vec::new();
    client
        .retrieve(
            &format!("{OBS}/img-0001-tiff.json"),
            0,
            &mut out,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(out, b"{\"a\":1}");
    let received = server.received();
    assert!(received.iter().any(|l| l == "PASV"));
    assert!(received.iter().any(|l| l.starts_with("LIST")));
    assert_only_read_commands(&server);
}

#[test]
fn the_client_refuses_write_commands_without_sending_them() {
    let server = start(ServerOptions {
        epsv: true,
        mlsd: true,
        drop_first_retr: false,
    });
    let mut client = FtpClient::connect("127.0.0.1", server.port, TIMEOUT).unwrap();
    for verb in WRITE_COMMANDS {
        let error = client.command(verb, Some("/x")).unwrap_err();
        assert!(matches!(error, FtpError::NotReadOnly(_)), "{verb}");
    }
    assert!(matches!(
        client.command("NOOP", Some("\r\nDELE /x")),
        Err(FtpError::NotReadOnly(_))
    ));
    // Nothing was sent: the connection still works.
    assert_eq!(client.list("/").unwrap().len(), 1);
    assert_only_read_commands(&server);
}

#[test]
fn a_connection_that_goes_away_is_lost() {
    let server = start(ServerOptions {
        epsv: true,
        mlsd: true,
        drop_first_retr: true,
    });
    let mut client = FtpClient::connect("127.0.0.1", server.port, TIMEOUT).unwrap();
    let mut out = Vec::new();
    let error = client
        .retrieve(&format!("{OBS}/img-0001.tiff"), 0, &mut out, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, FtpError::Lost(_)), "{error:?}");
    assert!(error.is_connection_loss());
    assert_eq!(VesperaError::from(error).code(), "vespera_lost");

    // A new connection resumes where the first stopped.
    let mut client = FtpClient::connect("127.0.0.1", server.port, TIMEOUT).unwrap();
    client
        .retrieve(
            &format!("{OBS}/img-0001.tiff"),
            out.len() as u64,
            &mut out,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(out, b"TIFF-BYTES-0123456789");
    assert_only_read_commands(&server);
}

#[test]
fn an_absent_server_is_unreachable() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let error = FtpClient::connect("127.0.0.1", port, Duration::from_secs(2)).unwrap_err();
    assert!(matches!(error, FtpError::Unreachable(_)));
    assert_eq!(VesperaError::from(error).code(), "vespera_unreachable");
}

#[test]
fn the_system_refusing_the_local_network_is_told_apart_from_an_absent_vespera() {
    use std::io::{Error, ErrorKind};
    use std::net::{IpAddr, Ipv4Addr};
    let vespera = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
    let on_its_network: Result<IpAddr, ErrorKind> = Ok(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 19)));
    let elsewhere: Result<IpAddr, ErrorKind> = Ok(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)));
    let no_route = Error::from(ErrorKind::HostUnreachable);
    let no_network = Error::from(ErrorKind::NetworkUnreachable);
    // « No route to host » with an address 10.0.0.x: macOS refused.
    assert!(ftp::is_local_network_refusal(
        &no_route,
        &on_its_network,
        vespera
    ));
    assert!(ftp::is_local_network_refusal(
        &no_network,
        &on_its_network,
        vespera
    ));
    // Refused even the route toward it.
    assert!(ftp::is_local_network_refusal(
        &no_route,
        &Err(ErrorKind::HostUnreachable),
        vespera
    ));
    // Not on the Vespera's network: out of reach, not refused.
    assert!(!ftp::is_local_network_refusal(
        &no_route, &elsewhere, vespera
    ));
    assert!(!ftp::is_local_network_refusal(
        &no_network,
        &Err(ErrorKind::NetworkUnreachable),
        vespera
    ));
    // A device off or slow: never the system's refusal.
    for kind in [
        ErrorKind::TimedOut,
        ErrorKind::ConnectionRefused,
        ErrorKind::HostUnreachable,
    ] {
        let error = Error::from(kind);
        let expected = kind == ErrorKind::HostUnreachable;
        assert_eq!(
            ftp::is_local_network_refusal(&error, &on_its_network, vespera),
            expected,
            "{kind:?}"
        );
    }
    let error = FtpError::LocalNetworkBlocked("No route to host".into());
    assert!(!error.is_connection_loss(), "no point in trying again");
    assert_eq!(VesperaError::from(error).code(), "local_network_blocked");
}

#[test]
fn a_blocked_fake_fails_the_copy_with_the_system_refusal() {
    let ftp = MemoryFtp::new();
    ftp.add_file(
        "2026-05-14_observation_M65/01-images-initial/img-0001.tiff",
        vec![1_u8; 10],
    );
    ftp.set_blocked(true);
    let mut connect = ftp.connector();
    let error = connect().err().expect("blocked");
    assert!(matches!(error, FtpError::LocalNetworkBlocked(_)));
    assert_eq!(ftp.connections(), 0);
}

#[test]
fn the_real_client_feeds_the_observation_listing() {
    let server = start(ServerOptions {
        epsv: true,
        mlsd: true,
        drop_first_retr: false,
    });
    let dest = TempDir::new("vespera-real-client");
    let mut client = FtpClient::connect("127.0.0.1", server.port, TIMEOUT).unwrap();
    let observations = list_observations(&mut client, dest.path()).unwrap();
    assert_eq!(observations.len(), 1);
    assert!(observations[0].has_final_image);
    let mut connect = || -> Result<Box<dyn FtpSource>, FtpError> {
        Ok(Box::new(FtpClient::connect(
            "127.0.0.1",
            server.port,
            TIMEOUT,
        )?))
    };
    let outcome = copy_observations(
        &mut connect,
        &observations,
        dest.path(),
        &CancelFlag::new(),
        &RetryPolicy::new(0, Duration::ZERO),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(outcome.files, 2);
    assert_eq!(
        fs::read(
            dest.path()
                .join("2026-05-14_observation_M_27/01-images-initial/img-0001.tiff")
        )
        .unwrap(),
        b"TIFF-BYTES-0123456789"
    );
    assert_only_read_commands(&server);
}

/* ------------------------------ Observations ------------------------------ */

const M27: &str = "2026-05-14_observation_M_27";
const M31: &str = "2026-05-16_observation_M31";

fn device() -> MemoryFtp {
    let ftp = MemoryFtp::new();
    let images = format!("/{M27}/01-images-initial");
    ftp.add_file(&format!("{images}/img-0001.tiff"), vec![1_u8; 10_000]);
    ftp.add_file(&format!("{images}/img-0001-tiff.json"), b"{}".to_vec());
    ftp.add_file(&format!("{images}/raw/light-0001.fits"), vec![2_u8; 3000]);
    ftp.add_file(&format!("{images}/notes.txt"), b"ignored".to_vec());
    ftp.add_file(&format!("/{M27}/02-other/img.tiff"), b"ignored".to_vec());
    let images = format!("/{M31}/01-images-initial");
    ftp.add_file(&format!("{images}/img-0002.tiff"), vec![3_u8; 5000]);
    ftp.add_file(&format!("{images}/stack.fit"), vec![4_u8; 700]);
    ftp.add_file(
        "/2026-05-17_observation_empty/01-images-initial/x.txt",
        b"x".to_vec(),
    );
    ftp.add_file("/system/log.txt", b"ignored".to_vec());
    ftp
}

#[test]
fn observations_are_listed_newest_first_with_their_files() {
    let dest = TempDir::new("vespera-list");
    let mut ftp = device();
    let observations = list_observations(&mut ftp, dest.path()).unwrap();
    let names: Vec<_> = observations.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, vec![M31, M27]);

    let m27 = &observations[1];
    assert_eq!(m27.date.as_deref(), Some("2026-05-14"));
    assert_eq!(m27.target.as_deref(), Some("M_27"));
    assert_eq!(m27.remote_dir, format!("/{M27}"));
    let relative: Vec<_> = m27.files.iter().map(|f| f.relative_path.as_str()).collect();
    assert_eq!(
        relative,
        vec![
            "01-images-initial/img-0001-tiff.json",
            "01-images-initial/img-0001.tiff",
            "01-images-initial/raw/light-0001.fits",
        ]
    );
    assert_eq!(m27.bytes, 10_000 + 2 + 3000);
    assert!(m27.has_final_image);
    assert!(m27.has_fits);
    assert_eq!(m27.fits_count, 1);
    assert_eq!(m27.copied, CopyState::New);

    let m31 = &observations[0];
    assert!(!m31.has_final_image, "no JSON beside the TIFF");
    assert_eq!(m31.fits_count, 1);

    let json = serde_json::to_value(m27).unwrap();
    assert_eq!(json["copied"], "new");
    assert_eq!(json["hasFinalImage"], true);
    assert_eq!(
        json["files"][0]["relativePath"],
        "01-images-initial/img-0001-tiff.json"
    );
}

#[test]
fn observations_one_folder_down_are_found() {
    let dest = TempDir::new("vespera-nested");
    let mut ftp = MemoryFtp::new();
    ftp.add_file(
        &format!("/user/{M27}/01-images-initial/img-0001.tiff"),
        vec![1_u8; 10],
    );
    ftp.add_file("/other/readme.txt", b"x".to_vec());
    let observations = list_observations(&mut ftp, dest.path()).unwrap();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].remote_dir, format!("/user/{M27}"));
    assert_eq!(
        observations[0].files[0].remote_path,
        format!("/user/{M27}/01-images-initial/img-0001.tiff")
    );
}

#[test]
fn observation_names_are_read_tolerantly() {
    use super::copy::parse_observation_name;
    assert_eq!(
        parse_observation_name("2026-05-14_observation_M_27"),
        Some((Some("2026-05-14".into()), "M_27".into()))
    );
    assert_eq!(
        parse_observation_name("2026-05-14-2210_Observation_NGC 7000"),
        Some((Some("2026-05-14".into()), "NGC 7000".into()))
    );
    assert_eq!(
        parse_observation_name("old_observation_M1"),
        Some((None, "M1".into()))
    );
    assert_eq!(parse_observation_name("2026-05-14_observation_"), None);
    assert_eq!(parse_observation_name("2026-05-14_M27"), None);
}

#[test]
fn the_copy_state_follows_the_destination() {
    let dest = TempDir::new("vespera-state");
    let mut ftp = device();
    let folder = dest.path().join(M27).join("01-images-initial");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("img-0001-tiff.json"), b"{}").unwrap();
    let observations = list_observations(&mut ftp, dest.path()).unwrap();
    assert_eq!(observations[1].copied, CopyState::Partial);
    assert_eq!(observations[0].copied, CopyState::New);

    fs::write(folder.join("img-0001.tiff"), vec![1_u8; 10_000]).unwrap();
    fs::create_dir_all(folder.join("raw")).unwrap();
    // The wrong size does not count.
    fs::write(folder.join("raw/light-0001.fits"), vec![2_u8; 10]).unwrap();
    let observations = list_observations(&mut ftp, dest.path()).unwrap();
    assert_eq!(observations[1].copied, CopyState::Partial);
    fs::write(folder.join("raw/light-0001.fits"), vec![2_u8; 3000]).unwrap();
    let observations = list_observations(&mut ftp, dest.path()).unwrap();
    assert_eq!(observations[1].copied, CopyState::Copied);
}

/* ---------------------------------- Copy ---------------------------------- */

fn no_wait() -> (RetryPolicy, Arc<Mutex<Vec<Duration>>>) {
    let sleeps = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&sleeps);
    let policy = RetryPolicy::new(3, Duration::from_secs(5))
        .with_sleeper(move |pause| log.lock().unwrap().push(pause));
    (policy, sleeps)
}

fn every_file(root: &std::path::Path) -> Vec<String> {
    let mut files: Vec<String> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            e.path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    files.sort();
    files
}

#[test]
fn a_full_copy_writes_every_file_and_reports_progress() {
    let dest = TempDir::new("vespera-copy");
    let ftp = device();
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    let (policy, sleeps) = no_wait();
    let mut events: Vec<CopyProgress> = Vec::new();
    let outcome = copy_observations(
        &mut ftp.connector(),
        &observations,
        dest.path(),
        &CancelFlag::new(),
        &policy,
        &mut |p| events.push(p.clone()),
    )
    .unwrap();
    assert_eq!(outcome.files, 5);
    assert_eq!(outcome.bytes, 10_000 + 2 + 3000 + 5000 + 700);
    assert_eq!(outcome.resumed, 0);
    assert_eq!(
        outcome.folders,
        vec![dest.path().join(M31), dest.path().join(M27)]
    );
    assert_eq!(
        every_file(dest.path()),
        vec![
            format!("{M27}/01-images-initial/img-0001-tiff.json"),
            format!("{M27}/01-images-initial/img-0001.tiff"),
            format!("{M27}/01-images-initial/raw/light-0001.fits"),
            format!("{M31}/01-images-initial/img-0002.tiff"),
            format!("{M31}/01-images-initial/stack.fit"),
        ]
    );
    assert_eq!(
        fs::read(
            dest.path()
                .join(M27)
                .join("01-images-initial/img-0001.tiff")
        )
        .unwrap(),
        vec![1_u8; 10_000]
    );
    let last = events.last().unwrap();
    assert_eq!(last.files_done, 5);
    assert_eq!(last.bytes_done, last.bytes_total);
    assert_eq!(last.finished_observations, vec![M31, M27]);
    assert!(events.iter().all(|e| !e.lost));
    assert!(sleeps.lock().unwrap().is_empty());
    assert_eq!(ftp.connections(), 1);
    let json = serde_json::to_value(last).unwrap();
    assert_eq!(json["filesDone"], 5);
    assert_eq!(json["finishedObservations"][0], M31);

    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    assert!(observations.iter().all(|o| o.copied == CopyState::Copied));
}

#[test]
fn files_already_there_are_skipped_and_others_never_replaced() {
    let dest = TempDir::new("vespera-skip");
    let ftp = device();
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    let folder = dest.path().join(M27).join("01-images-initial");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("img-0001.tiff"), vec![1_u8; 10_000]).unwrap();
    fs::write(folder.join("img-0001-tiff.json"), b"theirs, longer").unwrap();
    let (policy, _) = no_wait();
    let outcome = copy_observations(
        &mut ftp.connector(),
        &observations[1..],
        dest.path(),
        &CancelFlag::new(),
        &policy,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(outcome.files, 2);
    assert_eq!(outcome.conflicts, vec![folder.join("img-0001-tiff.json")]);
    assert_eq!(
        fs::read(folder.join("img-0001-tiff.json")).unwrap(),
        b"theirs, longer"
    );
    let fetched: Vec<_> = ftp.retrievals().into_iter().map(|(p, _)| p).collect();
    assert_eq!(
        fetched,
        vec![format!("/{M27}/01-images-initial/raw/light-0001.fits")]
    );
}

#[test]
fn a_dropped_connection_is_resumed_from_its_part_file() {
    let dest = TempDir::new("vespera-resume");
    let ftp = device();
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    let m27 = vec![observations[1].clone()];
    ftp.drop_once_after(4000);
    let (policy, sleeps) = no_wait();
    let mut events: Vec<CopyProgress> = Vec::new();
    let outcome = copy_observations(
        &mut ftp.connector(),
        &m27,
        dest.path(),
        &CancelFlag::new(),
        &policy,
        &mut |p| events.push(p.clone()),
    )
    .unwrap();
    assert_eq!(outcome.files, 3);
    assert_eq!(outcome.resumed, 1);
    assert_eq!(*sleeps.lock().unwrap(), vec![Duration::from_secs(5)]);
    assert_eq!(ftp.connections(), 2);
    let lost: Vec<_> = events.iter().filter(|e| e.lost).collect();
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].file, "01-images-initial/img-0001-tiff.json");
    // The JSON file sorts first: the drop hit it, and the copy went on.
    let image = dest
        .path()
        .join(M27)
        .join("01-images-initial/img-0001.tiff");
    assert_eq!(fs::read(&image).unwrap(), vec![1_u8; 10_000]);
    assert!(!every_file(dest.path()).iter().any(|f| f.ends_with(".part")));
    assert_eq!(events.last().unwrap().bytes_done, m27[0].bytes);
}

#[test]
fn a_large_file_resumes_with_an_offset() {
    let dest = TempDir::new("vespera-offset");
    let ftp = MemoryFtp::new();
    ftp.add_file(
        &format!("/{M27}/01-images-initial/img-0001.tiff"),
        (0..20_000_u32).map(|i| (i % 251) as u8).collect::<Vec<_>>(),
    );
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    ftp.drop_after(6000, 2);
    let (policy, sleeps) = no_wait();
    let outcome = copy_observations(
        &mut ftp.connector(),
        &observations,
        dest.path(),
        &CancelFlag::new(),
        &policy,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(outcome.resumed, 1);
    let offsets: Vec<u64> = ftp.retrievals().into_iter().map(|(_, o)| o).collect();
    assert_eq!(offsets, vec![0, 6000, 12_000]);
    assert_eq!(sleeps.lock().unwrap().len(), 2);
    assert_eq!(
        fs::read(
            dest.path()
                .join(M27)
                .join("01-images-initial/img-0001.tiff")
        )
        .unwrap(),
        (0..20_000_u32).map(|i| (i % 251) as u8).collect::<Vec<_>>()
    );
}

#[test]
fn a_device_that_stays_away_ends_the_copy_as_lost() {
    let dest = TempDir::new("vespera-lost");
    let ftp = device();
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    ftp.drop_after(0, 100);
    let (policy, sleeps) = no_wait();
    let mut lost_events = 0;
    let error = copy_observations(
        &mut ftp.connector(),
        &observations,
        dest.path(),
        &CancelFlag::new(),
        &policy,
        &mut |p| lost_events += usize::from(p.lost),
    )
    .unwrap_err();
    assert_eq!(error.code(), "vespera_lost");
    assert_eq!(sleeps.lock().unwrap().len(), 3, "policy.attempts pauses");
    assert_eq!(lost_events, 3);
    assert_eq!(ftp.retrievals().len(), 4, "the first try and three more");

    // Out of reach from the start: the connections fail the same way.
    let ftp = device();
    ftp.set_unreachable(true);
    let (policy, sleeps) = no_wait();
    let error = copy_observations(
        &mut ftp.connector(),
        &observations,
        dest.path(),
        &CancelFlag::new(),
        &policy,
        &mut |_| {},
    )
    .unwrap_err();
    assert_eq!(error.code(), "vespera_lost");
    assert_eq!(sleeps.lock().unwrap().len(), 3);
}

#[test]
fn a_cancelled_copy_keeps_its_part_file_for_a_resume() {
    let dest = TempDir::new("vespera-cancel");
    let ftp = MemoryFtp::new();
    ftp.add_file(
        &format!("/{M27}/01-images-initial/img-0001.tiff"),
        vec![7_u8; 3 * 1024 * 1024],
    );
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    let cancel = CancelFlag::new();
    let (policy, _) = no_wait();
    let switch = cancel.clone();
    let error = copy_observations(
        &mut ftp.connector(),
        &observations,
        dest.path(),
        &cancel,
        &policy,
        // The first event (one MiB in) stops the copy.
        &mut |_| switch.cancel(),
    )
    .unwrap_err();
    assert_eq!(error.code(), "cancelled");
    let part = dest
        .path()
        .join(M27)
        .join("01-images-initial/img-0001.tiff.part");
    let kept = fs::metadata(&part).unwrap().len();
    assert!((1 << 20..3 * 1024 * 1024).contains(&kept), "{kept}");
    assert!(!part.with_file_name("img-0001.tiff").exists());

    cancel.reset();
    let outcome = copy_observations(
        &mut ftp.connector(),
        &observations,
        dest.path(),
        &cancel,
        &policy,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(outcome.resumed, 1);
    assert_eq!(ftp.retrievals().last().unwrap().1, kept);
    assert_eq!(
        fs::read(
            dest.path()
                .join(M27)
                .join("01-images-initial/img-0001.tiff")
        )
        .unwrap(),
        vec![7_u8; 3 * 1024 * 1024]
    );
}

#[test]
fn unsafe_names_are_refused_before_anything_is_written() {
    let dest = TempDir::new("vespera-unsafe");
    let ftp = device();
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    let (policy, _) = no_wait();
    let mut bad_names = Vec::new();
    for name in ["..", "../escape", "/absolute", "a\\b", ""] {
        let mut observation = observations[0].clone();
        observation.name = name.to_string();
        bad_names.push(observation);
    }
    for path in [
        "../x.tiff",
        "/x.tiff",
        "a/../../x.tiff",
        "a\\x.tiff",
        "a//x.tiff",
    ] {
        let mut observation = observations[0].clone();
        observation.files[0].relative_path = path.to_string();
        bad_names.push(observation);
    }
    for observation in bad_names {
        let error = copy_observations(
            &mut ftp.connector(),
            std::slice::from_ref(&observation),
            dest.path(),
            &CancelFlag::new(),
            &policy,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(error.code(), "unsafe_name", "{observation:?}");
    }
    assert!(every_file(dest.path()).is_empty());
    assert_eq!(ftp.connections(), 0);
}

#[test]
fn the_fake_wifi_is_usable_through_the_trait() {
    let wifi: Box<dyn Wifi> = Box::new(FakeWifi::new());
    assert_eq!(wifi.current_network().unwrap(), None);
    assert!(wifi.visible_networks().unwrap().is_empty());
}

#[test]
fn error_codes_are_stable() {
    assert_eq!(
        VesperaError::from(WifiError::Unsupported).code(),
        "wifi_unavailable"
    );
    assert_eq!(VesperaError::Cancelled.code(), "cancelled");
    assert_eq!(
        VesperaError::from(std::io::Error::other("x")).code(),
        "io_error"
    );
    assert_eq!(VesperaError::UnsafeName("..".into()).code(), "unsafe_name");
    assert_eq!(
        VesperaError::from(FtpError::Protocol("x".into())).code(),
        "ftp_protocol"
    );
    assert_eq!(
        VesperaError::from(FtpError::NotReadOnly("STOR".into())).code(),
        "ftp_protocol"
    );
}

#[test]
fn a_whole_part_file_is_renamed_without_a_retrieval() {
    let dest = TempDir::new("vespera-whole-part");
    let ftp = MemoryFtp::new();
    ftp.add_file(
        &format!("/{M27}/01-images-initial/img-0001.tiff"),
        vec![5_u8; 300],
    );
    let observations = list_observations(&mut ftp.clone(), dest.path()).unwrap();
    let folder = dest.path().join(M27).join("01-images-initial");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("img-0001.tiff.part"), vec![5_u8; 300]).unwrap();
    let (policy, _) = no_wait();
    let outcome = copy_observations(
        &mut ftp.connector(),
        &observations,
        dest.path(),
        &CancelFlag::new(),
        &policy,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!((outcome.files, outcome.resumed), (1, 1));
    assert!(ftp.retrievals().is_empty());
    assert_eq!(
        fs::read(folder.join("img-0001.tiff")).unwrap(),
        vec![5_u8; 300]
    );
}
