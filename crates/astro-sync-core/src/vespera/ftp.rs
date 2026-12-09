//! A minimal passive FTP client for the Vespera, read only.
//!
//! The Vespera is never modified: [`FtpClient::command`], the one function
//! that writes to the control connection, refuses any command outside
//! [`READ_ONLY_COMMANDS`] (and any argument holding a line break, which
//! would smuggle a second command) before a byte is sent.
//!
//! The copy needs to tell a Vespera that went away (its Wi-Fi dropped, it
//! was switched off: [`FtpError::Lost`], worth a reconnection) from a server
//! that answered "no" ([`FtpError::Refused`]) or something unreadable
//! ([`FtpError::Protocol`]).

use std::io::ErrorKind;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The only commands the client sends: none of them changes the server.
pub const READ_ONLY_COMMANDS: [&str; 19] = [
    "USER", "PASS", "TYPE", "PASV", "EPSV", "CWD", "PWD", "LIST", "NLST", "MLSD", "SIZE", "MDTM",
    "REST", "RETR", "NOOP", "FEAT", "SYST", "OPTS", "QUIT",
];

/// What the FTP exchange could not do.
#[derive(Debug, Error)]
pub enum FtpError {
    /// The server could not be reached at all.
    #[error("the server could not be reached: {0}")]
    Unreachable(String),
    /// The system refused the connection itself: on macOS, Astro Sync is not
    /// allowed on the local network (Privacy & Security, Local Network).
    #[error("the system refused the local network: {0}")]
    LocalNetworkBlocked(String),
    /// The connection was reset, timed out or closed: the device went away.
    #[error("the connection was lost: {0}")]
    Lost(String),
    /// The server answered with a refusal.
    #[error("the server refused {command}: {code} {message}")]
    Refused {
        command: String,
        code: u16,
        message: String,
    },
    /// The server answered something this client cannot read.
    #[error("unexpected answer: {0}")]
    Protocol(String),
    /// A command outside [`READ_ONLY_COMMANDS`] was asked; it was not sent.
    #[error("{0} is not a read-only command and was not sent")]
    NotReadOnly(String),
    /// The local side (the writer given to a retrieval) failed.
    #[error("local write failed: {0}")]
    Local(std::io::Error),
}

impl FtpError {
    /// Whether a new connection may get further: the device went away or
    /// could not be reached.
    #[must_use]
    pub fn is_connection_loss(&self) -> bool {
        matches!(self, Self::Lost(_) | Self::Unreachable(_))
    }

    fn from_io(error: std::io::Error) -> Self {
        Self::Lost(error.to_string())
    }
}

/// An entry of a remote folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// What the copy reads from: the real [`FtpClient`], or an in-memory fake
/// ([`super::fake::MemoryFtp`]).
pub trait FtpSource: Send {
    /// The entries of the remote folder `dir` (`/` for the root).
    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>, FtpError>;
    /// Writes the remote file `path` from byte `offset` to its end into
    /// `out`, calling `progress` with the byte count of each piece written.
    /// Returns the bytes written.
    fn retrieve(
        &mut self,
        path: &str,
        offset: u64,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64, FtpError>;
}

/// A reply of the server: its code and its text (every line of a
/// multi-line reply).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub code: u16,
    pub text: String,
}

impl Reply {
    fn is_preliminary(&self) -> bool {
        (100..200).contains(&self.code)
    }

    fn is_success(&self) -> bool {
        (200..400).contains(&self.code)
    }
}

/// The client. After any error but [`FtpError::Refused`] and
/// [`FtpError::NotReadOnly`], the connection is in an unknown state: drop it
/// and connect again.
pub struct FtpClient {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    peer: IpAddr,
    timeout: Duration,
    epsv: bool,
    mlsd: bool,
}

impl std::fmt::Debug for FtpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FtpClient")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

/// The verb and the argument as one line, if the verb is read only and the
/// argument holds no line break; else [`FtpError::NotReadOnly`].
pub fn read_only_line(verb: &str, argument: Option<&str>) -> Result<String, FtpError> {
    let upper = verb.trim().to_ascii_uppercase();
    if !READ_ONLY_COMMANDS.contains(&upper.as_str()) {
        return Err(FtpError::NotReadOnly(upper));
    }
    match argument {
        Some(argument) if argument.contains(['\r', '\n', '\0']) => {
            Err(FtpError::NotReadOnly(format!("{upper} with a line break")))
        }
        Some(argument) => Ok(format!("{upper} {argument}\r\n")),
        None => Ok(format!("{upper}\r\n")),
    }
}

impl FtpClient {
    /// Connects to `host:port`, logs in as anonymous and asks for binary
    /// transfers. `timeout` bounds the connection and every read and write.
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self, FtpError> {
        let addresses: Vec<SocketAddr> = (host, port)
            .to_socket_addrs()
            .map_err(|e| FtpError::Unreachable(e.to_string()))?
            .collect();
        let mut last = String::from("no address");
        let mut last_error = None;
        let mut stream = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, timeout) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => {
                    last = e.to_string();
                    last_error = Some((e, address));
                }
            }
        }
        let stream = match stream {
            Some(stream) => stream,
            None => {
                let refused = last_error.as_ref().is_some_and(|(error, address)| {
                    cfg!(target_os = "macos")
                        && is_local_network_refusal(
                            error,
                            &local_address_toward(*address),
                            address.ip(),
                        )
                });
                return Err(if refused {
                    FtpError::LocalNetworkBlocked(last)
                } else {
                    FtpError::Unreachable(last)
                });
            }
        };
        let unreachable = |e: std::io::Error| FtpError::Unreachable(e.to_string());
        stream
            .set_read_timeout(Some(timeout))
            .map_err(unreachable)?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(unreachable)?;
        let _ = stream.set_nodelay(true);
        let peer = stream.peer_addr().map_err(unreachable)?.ip();
        let writer = stream.try_clone().map_err(unreachable)?;
        let mut client = Self {
            reader: BufReader::new(stream),
            writer,
            peer,
            timeout,
            epsv: true,
            mlsd: true,
        };
        let mut greeting = client.read_reply()?;
        while greeting.is_preliminary() {
            greeting = client.read_reply()?;
        }
        if greeting.code != 220 {
            return Err(FtpError::Protocol(format!(
                "greeting {} {}",
                greeting.code, greeting.text
            )));
        }
        let user = client.command("USER", Some("anonymous"))?;
        if user.code == 331 {
            client.expect("PASS", Some("anonymous@"), &[230, 202])?;
        } else if user.code != 230 {
            return Err(refused("USER", &user));
        }
        client.expect("TYPE", Some("I"), &[200])?;
        Ok(client)
    }

    /// Sends one command and reads its reply. The single place that writes
    /// to the control connection: a command outside [`READ_ONLY_COMMANDS`]
    /// is refused here, before anything is sent.
    pub fn command(&mut self, verb: &str, argument: Option<&str>) -> Result<Reply, FtpError> {
        let line = read_only_line(verb, argument)?;
        self.writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.flush())
            .map_err(FtpError::from_io)?;
        self.read_reply()
    }

    fn expect(
        &mut self,
        verb: &str,
        argument: Option<&str>,
        codes: &[u16],
    ) -> Result<Reply, FtpError> {
        let reply = self.command(verb, argument)?;
        if codes.contains(&reply.code) {
            Ok(reply)
        } else {
            Err(refused(verb, &reply))
        }
    }

    /// Reads one reply, a multi-line one (`211-…` up to `211 …`) whole.
    fn read_reply(&mut self) -> Result<Reply, FtpError> {
        let first = self.read_line()?;
        let code = reply_code(&first)?;
        let mut text = first.get(4..).unwrap_or("").to_string();
        if first.as_bytes().get(3) == Some(&b'-') {
            let end = format!("{code} ");
            loop {
                let line = self.read_line()?;
                text.push('\n');
                if line.starts_with(&end) || line == code.to_string() {
                    text.push_str(line.get(4..).unwrap_or(""));
                    break;
                }
                text.push_str(&line);
            }
        }
        Ok(Reply { code, text })
    }

    fn read_line(&mut self) -> Result<String, FtpError> {
        let mut bytes = Vec::new();
        let read = self
            .reader
            .by_ref()
            .take(64 * 1024)
            .read_until(b'\n', &mut bytes)
            .map_err(FtpError::from_io)?;
        if read == 0 {
            return Err(FtpError::Lost("the server closed the connection".into()));
        }
        let line = String::from_utf8_lossy(&bytes);
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    }

    /// Opens a passive data connection: EPSV first, PASV when refused. The
    /// data address is always the control connection's own host.
    fn open_data(&mut self) -> Result<TcpStream, FtpError> {
        let port = if self.epsv {
            let reply = self.command("EPSV", None)?;
            if reply.code == 229 {
                Some(parse_epsv_port(&reply.text)?)
            } else {
                self.epsv = false;
                None
            }
        } else {
            None
        };
        let port = match port {
            Some(port) => port,
            None => {
                let reply = self.expect("PASV", None, &[227])?;
                parse_pasv_port(&reply.text)?
            }
        };
        let stream = TcpStream::connect_timeout(&SocketAddr::new(self.peer, port), self.timeout)
            .map_err(FtpError::from_io)?;
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(FtpError::from_io)?;
        Ok(stream)
    }

    /// Sends a transfer command over a fresh data connection; returns the
    /// data connection once the server announced the transfer.
    fn start_transfer(&mut self, verb: &str, argument: &str) -> Result<TcpStream, FtpError> {
        let data = self.open_data()?;
        let reply = self.command(verb, Some(argument))?;
        if reply.is_preliminary() {
            Ok(data)
        } else {
            Err(transfer_refusal(verb, &reply))
        }
    }

    /// Reads the reply that closes a transfer (226 or 250).
    fn finish_transfer(&mut self, verb: &str) -> Result<(), FtpError> {
        let reply = self.read_reply()?;
        if reply.is_success() {
            Ok(())
        } else {
            Err(transfer_refusal(verb, &reply))
        }
    }

    fn read_listing(&mut self, verb: &str, dir: &str) -> Result<String, FtpError> {
        let mut data = self.start_transfer(verb, dir)?;
        let mut bytes = Vec::new();
        data.read_to_end(&mut bytes).map_err(FtpError::from_io)?;
        drop(data);
        self.finish_transfer(verb)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The entries of `dir`: MLSD when the server knows it, LIST otherwise.
    pub fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>, FtpError> {
        if self.mlsd {
            match self.read_listing("MLSD", dir) {
                Ok(listing) => return Ok(parse_mlsd(&listing)),
                Err(FtpError::Refused { code, .. }) if (500..=504).contains(&code) => {
                    self.mlsd = false;
                }
                Err(other) => return Err(other),
            }
        }
        let listing = self.read_listing("LIST", dir)?;
        Ok(parse_list(&listing))
    }

    /// Writes `path` from byte `offset` (REST) to its end into `out`.
    pub fn retrieve(
        &mut self,
        path: &str,
        offset: u64,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64, FtpError> {
        if offset > 0 {
            self.expect("REST", Some(&offset.to_string()), &[350])?;
        }
        let mut data = self.start_transfer("RETR", path)?;
        let mut buffer = vec![0_u8; 64 * 1024];
        let mut total = 0_u64;
        loop {
            let read = match data.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(FtpError::from_io(e)),
            };
            out.write_all(&buffer[..read]).map_err(FtpError::Local)?;
            total += read as u64;
            progress(read as u64);
        }
        drop(data);
        out.flush().map_err(FtpError::Local)?;
        self.finish_transfer("RETR")?;
        Ok(total)
    }

    /// Says goodbye; the connection closes either way.
    pub fn quit(mut self) {
        let _ = self.command("QUIT", None);
    }
}

impl FtpSource for FtpClient {
    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>, FtpError> {
        FtpClient::list(self, dir)
    }

    fn retrieve(
        &mut self,
        path: &str,
        offset: u64,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64, FtpError> {
        FtpClient::retrieve(self, path, offset, out, progress)
    }
}

/// The computer's own address toward `address`: a UDP socket only asks the
/// system for its route (nothing is sent). An error when the system refuses
/// even that.
fn local_address_toward(address: SocketAddr) -> Result<IpAddr, ErrorKind> {
    let any: SocketAddr = if address.is_ipv4() {
        (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let socket = UdpSocket::bind(any).map_err(|e| e.kind())?;
    socket.connect(address).map_err(|e| e.kind())?;
    socket.local_addr().map(|a| a.ip()).map_err(|e| e.kind())
}

/// Whether a failed connection to `host` is the system's refusal of the local
/// network (macOS's Local Network privacy) rather than a device out of reach:
/// "No route to host" (`EHOSTUNREACH`) or "Network is unreachable"
/// (`ENETUNREACH`) while this computer has an address on the host's network
/// (`local`, the same `/24`), or when the system refuses even the route
/// toward it as unreachable host. A device that is simply off times out or
/// answers "Host is down" instead.
#[must_use]
pub fn is_local_network_refusal(
    error: &std::io::Error,
    local: &Result<IpAddr, ErrorKind>,
    host: IpAddr,
) -> bool {
    if !matches!(
        error.kind(),
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable
    ) {
        return false;
    }
    match local {
        Ok(local) => same_network(*local, host),
        Err(kind) => *kind == ErrorKind::HostUnreachable,
    }
}

/// The same IPv4 `/24` (the Vespera's network is `10.0.0.0/24`).
fn same_network(a: IpAddr, b: IpAddr) -> bool {
    match (a, b) {
        (IpAddr::V4(a), IpAddr::V4(b)) => a.octets()[..3] == b.octets()[..3],
        _ => false,
    }
}

fn refused(command: &str, reply: &Reply) -> FtpError {
    FtpError::Refused {
        command: command.to_string(),
        code: reply.code,
        message: reply.text.clone(),
    }
}

/// A refusal around a transfer: 421 (closing), 425 (no data connection) and
/// 426 (transfer aborted) mean the connection went away.
fn transfer_refusal(command: &str, reply: &Reply) -> FtpError {
    if matches!(reply.code, 421 | 425 | 426) {
        FtpError::Lost(format!("{command}: {} {}", reply.code, reply.text))
    } else {
        refused(command, reply)
    }
}

fn reply_code(line: &str) -> Result<u16, FtpError> {
    line.get(..3)
        .filter(|code| code.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| FtpError::Protocol(format!("not a reply: {line}")))
}

/// The port of `229 Entering Extended Passive Mode (|||<port>|)`.
pub fn parse_epsv_port(text: &str) -> Result<u16, FtpError> {
    let inside = text
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(inside, _)| inside)
        .ok_or_else(|| FtpError::Protocol(format!("EPSV: {text}")))?;
    inside
        .split(|c: char| !c.is_ascii_digit())
        .find(|part| !part.is_empty())
        .and_then(|port| port.parse().ok())
        .ok_or_else(|| FtpError::Protocol(format!("EPSV: {text}")))
}

/// The port of `227 Entering Passive Mode (h1,h2,h3,h4,p1,p2)`.
pub fn parse_pasv_port(text: &str) -> Result<u16, FtpError> {
    let numbers: Vec<u16> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect();
    if numbers.len() < 6 {
        return Err(FtpError::Protocol(format!("PASV: {text}")));
    }
    let tail = &numbers[numbers.len() - 6..];
    if tail.iter().any(|n| *n > 255) {
        return Err(FtpError::Protocol(format!("PASV: {text}")));
    }
    Ok(tail[4] * 256 + tail[5])
}

/// The entries of an MLSD listing (`type=file;size=12; name`), without the
/// folder itself and its parent.
#[must_use]
pub fn parse_mlsd(listing: &str) -> Vec<RemoteEntry> {
    listing
        .lines()
        .filter_map(|line| {
            let line = line.trim_end_matches('\r');
            let (facts, name) = line.split_once(' ')?;
            if name.is_empty() || name == "." || name == ".." {
                return None;
            }
            let mut kind = "";
            let mut size = 0;
            for fact in facts.split(';') {
                if let Some((key, value)) = fact.split_once('=') {
                    match key.to_ascii_lowercase().as_str() {
                        "type" => kind = value,
                        "size" => size = value.parse().unwrap_or(0),
                        _ => {}
                    }
                }
            }
            let kind = kind.to_ascii_lowercase();
            if kind == "cdir" || kind == "pdir" {
                return None;
            }
            Some(RemoteEntry {
                name: name.to_string(),
                is_dir: kind == "dir",
                size,
            })
        })
        .collect()
}

/// The entries of a LIST listing, Unix style
/// (`drwxr-xr-x 1 owner group 4096 Jan 01 12:00 name`) or DOS style
/// (`12-01-26  10:00PM  <DIR>  name`).
#[must_use]
pub fn parse_list(listing: &str) -> Vec<RemoteEntry> {
    listing
        .lines()
        .filter_map(|line| parse_list_line(line.trim_end_matches('\r')))
        .filter(|entry| entry.name != "." && entry.name != "..")
        .collect()
}

/// Splits off `count` whitespace-separated words; the rest of the line,
/// spaces kept, is the last element.
fn split_words(line: &str, count: usize) -> Option<(Vec<&str>, &str)> {
    let mut words = Vec::with_capacity(count);
    let mut rest = line.trim_start();
    for _ in 0..count {
        let end = rest.find(char::is_whitespace)?;
        words.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    Some((words, rest))
}

fn parse_list_line(line: &str) -> Option<RemoteEntry> {
    let first = line.chars().next()?;
    if matches!(first, 'd' | '-' | 'l') {
        let (words, name) = split_words(line, 8)?;
        if name.is_empty() {
            return None;
        }
        let size = words[4].parse().unwrap_or(0);
        let name = if first == 'l' {
            name.split(" -> ").next().unwrap_or(name)
        } else {
            name
        };
        return Some(RemoteEntry {
            name: name.to_string(),
            is_dir: first == 'd',
            size,
        });
    }
    if first.is_ascii_digit() {
        let (words, name) = split_words(line, 3)?;
        if name.is_empty() {
            return None;
        }
        let is_dir = words[2].eq_ignore_ascii_case("<DIR>");
        let size = if is_dir { 0 } else { words[2].parse().ok()? };
        return Some(RemoteEntry {
            name: name.to_string(),
            is_dir,
            size,
        });
    }
    None
}
