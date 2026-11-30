//! The WFD RTSP handshake.
//!
//! After the P2P group is up, the two sides have to find each other on the
//! control port (7236 by default), and there are two ways to do that:
//!
//! * **Source-initiated (primary).** The source connects out to the sink's
//!   control port at the sink's group address and runs M1–M7 against that
//!   sink. This is what GNOME Network Displays does, and it is the only
//!   shape in which `StartCast(device)` can mean the device it was given:
//!   the source chooses the peer, so a second sink cannot steal the
//!   session by connecting first.
//! * **Reverse-connect (fallback).** The sink opens a TCP connection to
//!   the source's control port and the source is the RTSP *server*
//!   [1 §4.5.4]. This is the shape the WFD specification describes, and
//!   the shape the reference sink in `spike/18-reference-sink.py` plays —
//!   which is why it is kept: `rtsp serve` and a `cast` with no target
//!   still wait for a sink, and the handshake itself is identical either
//!   way. A session started this way is for *whichever* sink connected,
//!   and the log says so.
//!
//! Either way, once a TCP connection exists the message flow is the same.
//! WFD's method set is a profile of RFC 2326:
//!
//! ```text
//! sink -> source : TCP connect          (reverse-connect only)
//! source -> sink : TCP connect          (source-initiated only)
//! source -> sink : M1  OPTIONS, Require: org.wfa.wfd1.0
//! sink -> source : 200 OK
//! sink -> source : M2  OPTIONS
//! source -> sink : 200 OK          (the source's public device information)
//! source -> sink : M3  GET_PARAMETER (ports, codecs, formats, UIBC, protection)
//! sink -> source : 200 OK with the sink's capabilities
//! source -> source: intersect codec, level, resolution, audio and ports
//! source -> sink : M4  SET_PARAMETER (formats, codecs, URL, ports)
//! sink -> source : 200 OK, or 415 / 457
//! source -> sink : M5  SET_PARAMETER (wfd_trigger_method: SETUP)
//! sink -> source : M6  SETUP with Transport: client-port=...
//! source -> sink : 200 OK with Session: <id>;timeout=60
//! sink -> source : M7  PLAY
//! source -> sink : 100 Continue
//! ```
//!
//! Timeouts [1 §6.5]: 6 s to send M1 after the connection, 5 s per exchange,
//! 6 s between messages before the session is up. The keep-alive timeout goes
//! in the `Session:` header, and M16 has to be sent more often than
//! `timeout - 5 s`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The WFD protocol identifier used in the `Require` and `Public` headers.
pub const WFD_PUBLIC: &str = "org.wfa.wfd1.0";

/// The default WFD session management control port.
pub const DEFAULT_CONTROL_PORT: u16 = 7236;

/// A parsed RTSP request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub uri: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    /// Parse a complete RTSP request.
    pub fn parse(raw: &str) -> Result<Self, ParseError> {
        let raw = raw.replace("\r\n", "\n");
        let (head, body) = match raw.split_once("\n\n") {
            Some((head, body)) => (head, body.to_string()),
            None => (raw.as_str(), String::new()),
        };
        let mut lines = head.lines();
        let request_line = lines.next().ok_or(ParseError::Empty)?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next().ok_or(ParseError::Malformed)?.to_string();
        let uri = parts.next().ok_or(ParseError::Malformed)?.to_string();
        let version = parts.next().unwrap_or("RTSP/1.0").to_string();

        let mut headers = Vec::new();
        for line in lines {
            if line.is_empty() {
                continue;
            }
            if let Some((key, value)) = line.split_once(':') {
                headers.push((key.trim().to_string(), value.trim().to_string()));
            }
        }
        Ok(Self {
            method,
            uri,
            version,
            headers,
            body,
        })
    }

    /// The value of a header, case insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The `CSeq` header, if present.
    pub fn cseq(&self) -> Option<&str> {
        self.header("CSeq")
    }

    /// The body, split into `key=value` lines.
    pub fn body_pairs(&self) -> Vec<(String, String)> {
        self.body
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() {
                    return None;
                }
                line.split_once('=')
                    .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            })
            .collect()
    }
}

/// Why a request could not be parsed.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("the request was empty")]
    Empty,
    #[error("the request line was malformed")]
    Malformed,
}

/// Build an RTSP response.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
}

impl Response {
    /// A `200 OK` with the given headers.
    pub fn ok() -> Self {
        Self {
            status: 200,
            reason: "OK".into(),
            headers: Vec::new(),
        }
    }

    /// A response with a status code and reason.
    pub fn with_status(status: u16, reason: &str) -> Self {
        Self {
            status,
            reason: reason.into(),
            headers: Vec::new(),
        }
    }

    /// Add a header.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// Render the response.
    pub fn to_wire(&self) -> String {
        let mut out = format!("RTSP/1.0 {} {}\r\n", self.status, self.reason);
        for (key, value) in &self.headers {
            out.push_str(&format!("{key}: {value}\r\n"));
        }
        out.push_str("\r\n");
        out
    }
}

/// The capabilities a sink reports in its M3 response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SinkCapabilities {
    /// The sink's RTP ports, as `rtp-port0` and `rtp-port1`.
    pub rtp_port0: Option<u16>,
    /// The second RTP port. This is **not** RTCP: a value of zero means the
    /// sink wants a single MPEG-TS stream [1 Tables 89-90].
    pub rtp_port1: Option<u16>,
    /// The video formats the sink accepts, as the raw string.
    pub video_formats: Option<String>,
    /// The audio codecs the sink accepts.
    pub audio_codecs: Option<String>,
    /// Whether the sink wants input backchannel.
    pub uibc_capability: Option<String>,
    /// The content protection the sink requires.
    pub content_protection: Option<String>,
    /// The sink's display EDID.
    pub display_edid: Option<String>,
}

impl SinkCapabilities {
    /// Parse the body of an M3 response.
    pub fn parse(body: &str) -> Self {
        let mut caps = SinkCapabilities::default();
        for (key, value) in Request::parse(&format!("GET_PARAMETER x RTSP/1.0\r\n\r\n{body}"))
            .unwrap_or_default()
            .body_pairs()
            .into_iter()
            .map(|(key, value)| (key.to_ascii_lowercase(), value))
        {
            match key.as_str() {
                "wfd_client_rtp_ports" => {
                    caps.rtp_port0 = parse_rtp_port(&value, "rtp-port0");
                    caps.rtp_port1 = parse_rtp_port(&value, "rtp-port1");
                }
                "wfd_video_formats" => caps.video_formats = Some(value),
                "wfd_audio_codecs" => caps.audio_codecs = Some(value),
                "wfd_uibc_capability" => caps.uibc_capability = Some(value),
                "wfd_content_protection" => caps.content_protection = Some(value),
                "wfd_display_edid" => caps.display_edid = Some(value),
                _ => {}
            }
        }
        caps
    }

    /// True when the sink asked for a single MPEG-TS stream.
    pub fn is_primary_sink(&self) -> bool {
        self.rtp_port0.is_some() && self.rtp_port1.unwrap_or(0) == 0
    }
}

/// Pull one `rtp-portN=` value out of a `wfd_client_rtp_ports` value.
fn parse_rtp_port(value: &str, name: &str) -> Option<u16> {
    value.split(';').find_map(|part| {
        let (key, val) = part.split_once('=')?;
        if key.trim().eq_ignore_ascii_case(name) {
            val.trim().parse().ok()
        } else {
            None
        }
    })
}

/// The outcome of a handshake with a sink.
#[derive(Debug, Clone)]
pub struct Session {
    /// How far the handshake got.
    pub stage: Stage,
    /// The sink's address.
    pub peer: std::net::SocketAddr,
    /// What the sink told us it can accept.
    pub capabilities: Option<SinkCapabilities>,
    /// The RTP port the sink wants our media on, if it gave one.
    pub rtp_port: Option<u16>,
}

/// What the handshake reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Waiting for the sink to connect.
    Connected,
    /// M1 sent, M2 answered.
    M1M2,
    /// M3 answered, the sink's capabilities are known.
    M3,
    /// M4 accepted: the sink accepted our format selection.
    M4,
    /// M6 answered: the transport is set up.
    M6,
    /// M7: the sink is playing.
    Playing,
}

/// The WFD RTSP server.
pub struct Server {
    listener: TcpListener,
}

impl Server {
    /// Bind the control port on a specific address.
    ///
    /// For a Wi-Fi Display session the sink reaches us on the **group
    /// interface's** address, not on the station's, so the server has to
    /// be bound there.
    pub fn bind_to(address: std::net::IpAddr, port: u16) -> std::io::Result<Self> {
        Ok(Self {
            listener: TcpListener::bind((address, port))?,
        })
    }

    /// Put the listener in non-blocking mode.
    pub fn set_nonblocking(&self, nonblocking: bool) -> std::io::Result<()> {
        self.listener.set_nonblocking(nonblocking)
    }

    /// Bind the control port.
    pub fn bind(port: u16) -> std::io::Result<Self> {
        Ok(Self {
            listener: TcpListener::bind(("0.0.0.0", port))?,
        })
    }

    /// The port the server is listening on.
    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// Connect out to one sink's control port and run the WFD handshake
    /// against it — the source-initiated path.
    ///
    /// This is the primary path for a cast to a chosen device: the caller
    /// has already resolved that device's address (its group address, or
    /// an explicit `--sink`), so the handshake is with that sink and no
    /// other. A connection failure is an error, not a wait: the caller
    /// turns it into "could not reach device X at <address>".
    ///
    /// Returns `Ok(None)` when `cancel` is set before the connection is
    /// made, so a `StopCast` that lands while connecting ends the run the
    /// same way a stop while waiting for a sink does. The connect itself
    /// runs on a thread, because `TcpStream::connect_timeout` cannot be
    /// interrupted: the caller polls the flag every 200 ms while the
    /// thread connects, and the thread is bounded by `timeout`.
    pub fn connect_to(
        target: SocketAddr,
        log: &mut dyn FnMut(&str),
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> std::io::Result<Option<Session>> {
        if cancel
            .map(|flag| flag.load(Ordering::SeqCst))
            .unwrap_or(false)
        {
            log("the cast was stopped before connecting to the sink");
            return Ok(None);
        }
        log(&format!("connecting to the sink at {target}"));
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(TcpStream::connect_timeout(&target, timeout));
        });
        let stream = loop {
            match receiver.recv_timeout(Duration::from_millis(200)) {
                Ok(stream) => break stream?,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if cancel
                        .map(|flag| flag.load(Ordering::SeqCst))
                        .unwrap_or(false)
                    {
                        log("the cast was stopped while connecting to the sink");
                        return Ok(None);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(std::io::Error::other(
                        "the connection thread ended without a result",
                    ));
                }
            }
        };
        Self::handshake(stream, target, log).map(Some)
    }

    /// Accept one sink and run the WFD handshake against it.
    ///
    /// Returns the session: how far the handshake got, what the sink can
    /// accept, and the RTP port it wants our media on.
    pub fn handle_once(&self, log: &mut dyn FnMut(&str)) -> std::io::Result<Session> {
        let (stream, peer) = self.listener.accept()?;
        self.handle_stream(stream, peer, log)
    }

    /// Wait for a sink to connect, for up to `wait`, or until `cancel` is
    /// set — whichever comes first.
    ///
    /// Returns `Ok(None)` on a timeout or a cancellation, so the caller can
    /// tell "no sink came" from "the cast was stopped": `handle_once`
    /// blocks in `accept()` forever, which is what left a cast waiting for
    /// a sink unstoppable even after this fix landed in the streaming loop.
    /// The listener is left in blocking mode on every exit, so the
    /// handshake that follows a successful accept reads as before.
    pub fn wait_for_sink(
        &self,
        log: &mut dyn FnMut(&str),
        wait: std::time::Duration,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> std::io::Result<Option<Session>> {
        self.set_nonblocking(true)?;
        let deadline = std::time::Instant::now() + wait;
        let outcome = loop {
            match self.listener.accept() {
                Ok((stream, peer)) => break Ok(Some((stream, peer))),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if cancel
                        .map(|flag| flag.load(std::sync::atomic::Ordering::SeqCst))
                        .unwrap_or(false)
                    {
                        log("the cast was stopped while waiting for a sink");
                        break Ok(None);
                    }
                    if std::time::Instant::now() >= deadline {
                        log("no sink connected before the deadline");
                        break Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Err(e) => break Err(e),
            }
        };
        // The handshake does blocking reads with timeouts; a non-blocking
        // listener would turn those into `WouldBlock` errors instead.
        let _ = self.set_nonblocking(false);
        match outcome {
            Ok(Some((stream, peer))) => self.handle_stream(stream, peer, log).map(Some),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Run the WFD handshake against a sink that has already connected.
    fn handle_stream(
        &self,
        stream: std::net::TcpStream,
        peer: std::net::SocketAddr,
        log: &mut dyn FnMut(&str),
    ) -> std::io::Result<Session> {
        log(&format!("sink connected from {}", peer));
        Self::handshake(stream, peer, log)
    }

    /// Run the WFD handshake (M1–M7) over a connection to a sink, however
    /// that connection was made: accepted from a sink, or connected out
    /// to one. The message flow is the same either way.
    fn handshake(
        mut stream: TcpStream,
        peer: SocketAddr,
        log: &mut dyn FnMut(&str),
    ) -> std::io::Result<Session> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;

        // M1: the source asks the sink whether it speaks WFD.
        let m1 = format!(
            "OPTIONS rtsp://{}/wfd RTSP/1.0\r\nCSeq: 1\r\nRequire: {WFD_PUBLIC}\r\nUser-Agent: AetherCast/0.1\r\n\r\n",
            peer.ip()
        );
        write_line(&mut stream, &m1)?;
        log("-> M1 OPTIONS (Require: org.wfa.wfd1.0)");
        let reply = read_message(&mut stream)?;
        log(&format!("<- {}", reply.lines().next().unwrap_or_default()));

        // M2: the sink asks us the same question.
        let request = match read_message(&mut stream) {
            Ok(text) => match Request::parse(&text) {
                Ok(request) => request,
                Err(e) => {
                    log(&format!("unparsable request: {e}"));
                    return Ok(Self::session(peer, Stage::Connected, None));
                }
            },
            Err(e) => {
                log(&format!("no M2 from the sink: {e}"));
                return Ok(Self::session(peer, Stage::Connected, None));
            }
        };
        log(&format!("<- M2 {} {}", request.method, request.uri));
        let response = Response::ok()
            .header("CSeq", request.cseq().unwrap_or("2"))
            .header("Server", "AetherCast/0.1")
            .header("Public", WFD_PUBLIC)
            .header("WFD-Content-Protection", "none");
        write_line(&mut stream, &response.to_wire())?;
        log("-> M2 200 OK (Public: org.wfa.wfd1.0)");

        // M3: ask the sink what it can accept.
        let m3 = format!(
            "GET_PARAMETER rtsp://{}/wfd?wfd_client_rtp_ports;wfd_video_formats;wfd_audio_codecs;wfd_uibc_capability;wfd_display_edid;wfd_content_protection RTSP/1.0\r\nCSeq: 3\r\nRequire: {WFD_PUBLIC}\r\n\r\n",
            peer.ip()
        );
        write_line(&mut stream, &m3)?;
        log("-> M3 GET_PARAMETER (ports, formats, codecs, UIBC, protection)");
        let reply = match read_message(&mut stream) {
            Ok(reply) => reply,
            Err(e) => {
                log(&format!("no M3 from the sink: {e}"));
                return Ok(Self::session(peer, Stage::M1M2, None));
            }
        };
        log(&format!("<- {}", reply.lines().next().unwrap_or_default()));
        let capabilities = SinkCapabilities::parse(&reply);
        log(&format!(
            "   sink capabilities: ports={:?}/{:?} video={:?} audio={:?}",
            capabilities.rtp_port0,
            capabilities.rtp_port1,
            capabilities.video_formats,
            capabilities.audio_codecs
        ));

        // M4: choose a format and tell the sink.
        let m4 = format!(
            "SET_PARAMETER rtsp://{}/wfd RTSP/1.0\r\nCSeq: 4\r\nRequire: {WFD_PUBLIC}\r\nContent-Type: application/wfd\r\nContent-Length: 0\r\nwfd_video_formats=32,640x480p30-1\r\nwfd_audio_codecs=LPCM/44100/2\r\nwfd_presentation_URL=rtsp://{}/wfd\r\n\r\n",
            peer.ip(),
            peer.ip()
        );
        write_line(&mut stream, &m4)?;
        log("-> M4 SET_PARAMETER (video formats, audio codecs, presentation URL)");
        let reply = read_message(&mut stream)?;
        log(&format!("<- {}", reply.lines().next().unwrap_or_default()));
        let accepted = reply.starts_with("RTSP/1.0 200");
        if !accepted {
            log("the sink refused our format selection");
            return Ok(Self::session(peer, Stage::M3, Some(capabilities)));
        }

        // M5: trigger the sink's SETUP.
        let m5 = format!(
            "SET_PARAMETER rtsp://{}/wfd RTSP/1.0\r\nCSeq: 5\r\nRequire: {WFD_PUBLIC}\r\nContent-Type: application/wfd\r\nContent-Length: 0\r\nwfd_trigger_method=SETUP\r\n\r\n",
            peer.ip()
        );
        write_line(&mut stream, &m5)?;
        log("-> M5 SET_PARAMETER (wfd_trigger_method: SETUP)");
        let reply = read_message(&mut stream)?;
        log(&format!("<- {}", reply.lines().next().unwrap_or_default()));

        // M6: the sink sets the transport up.
        let request = match read_message(&mut stream) {
            Ok(text) => match Request::parse(&text) {
                Ok(request) => request,
                Err(e) => {
                    log(&format!("unparsable SETUP: {e}"));
                    return Ok(Self::session(peer, Stage::M4, Some(capabilities)));
                }
            },
            Err(e) => {
                log(&format!("no SETUP from the sink: {e}"));
                return Ok(Self::session(peer, Stage::M4, Some(capabilities)));
            }
        };
        log(&format!(
            "<- M6 {} (Transport: {})",
            request.method,
            request.header("Transport").unwrap_or("-")
        ));
        let session = format!("{};timeout=60", session_id(&peer));
        let response = Response::ok()
            .header("CSeq", request.cseq().unwrap_or("6"))
            .header("Server", "AetherCast/0.1")
            .header("Public", WFD_PUBLIC)
            .header("Session", &session);
        write_line(&mut stream, &response.to_wire())?;
        log(&format!("-> M6 200 OK (Session: {session})"));

        // M7: the sink starts playing.
        let request = match read_message(&mut stream) {
            Ok(text) => match Request::parse(&text) {
                Ok(request) => request,
                Err(e) => {
                    log(&format!("unparsable PLAY: {e}"));
                    return Ok(Self::session(peer, Stage::M6, Some(capabilities)));
                }
            },
            Err(e) => {
                log(&format!("no PLAY from the sink: {e}"));
                return Ok(Self::session(peer, Stage::M6, Some(capabilities)));
            }
        };
        log(&format!("<- M7 {}", request.method));
        let response = Response::with_status(100, "Continue")
            .header("CSeq", request.cseq().unwrap_or("7"))
            .header("Session", &session);
        write_line(&mut stream, &response.to_wire())?;
        log("-> M7 100 Continue");

        Ok(Self::session(peer, Stage::Playing, Some(capabilities)))
    }

    /// Build a session description from a handshake outcome.
    fn session(
        peer: std::net::SocketAddr,
        stage: Stage,
        capabilities: Option<SinkCapabilities>,
    ) -> Session {
        let rtp_port = capabilities
            .as_ref()
            .and_then(|c| c.rtp_port0)
            .filter(|port| *port != 0);
        Session {
            stage,
            peer,
            capabilities,
            rtp_port,
        }
    }
}

/// A deterministic session identifier for a peer.
fn session_id(peer: &std::net::SocketAddr) -> String {
    let mut hash: u32 = 2166136261;
    for byte in peer.ip().to_string().as_bytes() {
        hash ^= *byte as u32;
        hash = hash.wrapping_mul(16777619);
    }
    format!("{hash:08X}")
}

/// Read one complete RTSP message: headers, then the body if the headers
/// announce one.
fn read_message(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut raw = Vec::new();
    let mut byte = [0u8; 1];
    // Read until the end of the headers.
    loop {
        if stream.read(&mut byte)? == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "the sink closed the connection",
            ));
        }
        raw.push(byte[0]);
        if raw.ends_with(b"\r\n\r\n") || raw.ends_with(b"\n\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&raw).to_string();
    let length = head
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.trim().eq_ignore_ascii_case("Content-Length") {
                value.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    if length == 0 {
        return Ok(head);
    }
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body)?;
    Ok(format!("{head}{}", String::from_utf8_lossy(&body)))
}

/// Write a message to the sink.
fn write_line(stream: &mut TcpStream, message: &str) -> std::io::Result<()> {
    stream.write_all(message.as_bytes())?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_options_request() {
        let raw =
            "OPTIONS rtsp://192.168.1.2/wfd RTSP/1.0\r\nCSeq: 2\r\nRequire: org.wfa.wfd1.0\r\n\r\n";
        let request = Request::parse(raw).unwrap();
        assert_eq!(request.method, "OPTIONS");
        assert_eq!(request.uri, "rtsp://192.168.1.2/wfd");
        assert_eq!(request.cseq(), Some("2"));
        assert_eq!(request.header("require"), Some("org.wfa.wfd1.0"));
    }

    #[test]
    fn parses_a_request_with_a_body() {
        let raw = "GET_PARAMETER rtsp://x/wfd RTSP/1.0\r\nCSeq: 3\r\n\r\nwfd_client_rtp_ports=RTP/AVP/UDP;unicast;rtp-port0=50000;rtp-port1=0\n";
        let request = Request::parse(raw).unwrap();
        assert_eq!(request.method, "GET_PARAMETER");
        assert_eq!(request.body_pairs().len(), 1);
    }

    #[test]
    fn parses_the_sink_rtp_ports() {
        let caps = SinkCapabilities::parse(
            "wfd_client_rtp_ports=RTP/AVP/UDP;unicast;rtp-port0=50000;rtp-port1=0\n\
             wfd_video_formats=32,1280x720p30-1\n\
             wfd_audio_codecs=LPCM/44100/2\n",
        );
        assert_eq!(caps.rtp_port0, Some(50000));
        assert_eq!(caps.rtp_port1, Some(0));
        assert!(caps.is_primary_sink());
        assert_eq!(caps.video_formats.as_deref(), Some("32,1280x720p30-1"));
    }

    #[test]
    fn a_secondary_sink_reports_only_the_second_port() {
        let caps = SinkCapabilities::parse(
            "wfd_client_rtp_ports=RTP/AVP/UDP;unicast;rtp-port0=0;rtp-port1=50002\n",
        );
        assert_eq!(caps.rtp_port0, Some(0));
        assert_eq!(caps.rtp_port1, Some(50002));
        assert!(!caps.is_primary_sink());
    }

    #[test]
    fn renders_a_response() {
        let response = Response::ok()
            .header("CSeq", "2")
            .header("Public", WFD_PUBLIC);
        let wire = response.to_wire();
        assert!(wire.starts_with("RTSP/1.0 200 OK\r\n"));
        assert!(wire.contains("CSeq: 2\r\n"));
        assert!(wire.contains("Public: org.wfa.wfd1.0\r\n"));
    }

    /// A fake sink, in Rust: the sink side of the handshake from
    /// `spike/18-reference-sink.py`, listening on loopback. It answers M1,
    /// asks M2, answers M3 with its capabilities, accepts M4 and M5, sends
    /// M6 and M7 — and records whether anything ever connected to it, so
    /// a test can prove the source talked to *this* sink and no other.
    struct FakeSink {
        address: SocketAddr,
        contacted: std::sync::Arc<AtomicBool>,
        stop: std::sync::Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeSink {
        fn spawn(rtp_port: u16) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let contacted = std::sync::Arc::new(AtomicBool::new(false));
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let contacted_in_thread = contacted.clone();
            let stop_in_thread = stop.clone();
            let thread = std::thread::spawn(move || {
                // One connection, then stop: a sink serves one session.
                while !stop_in_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            contacted_in_thread.store(true, Ordering::SeqCst);
                            Self::serve(&mut stream, rtp_port);
                            return;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => return,
                    }
                }
            });
            Self {
                address,
                contacted,
                stop,
                thread: Some(thread),
            }
        }

        /// The sink side of M1–M7, mirroring the reference sink.
        fn serve(stream: &mut TcpStream, rtp_port: u16) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
            // M1: the source asks whether we speak WFD.
            if read_message(stream).is_err() {
                return;
            }
            let _ = write_line(
                stream,
                "RTSP/1.0 200 OK\r\nCSeq: 1\r\nServer: FakeSink/1.0\r\nPublic: org.wfa.wfd1.0\r\n\r\n",
            );
            // M2: we ask the same question in return.
            let _ = write_line(
                stream,
                "OPTIONS rtsp://127.0.0.1/wfd RTSP/1.0\r\nCSeq: 2\r\nRequire: org.wfa.wfd1.0\r\n\r\n",
            );
            if read_message(stream).is_err() {
                return;
            }
            // M3: the source asks what we can accept.
            if read_message(stream).is_err() {
                return;
            }
            let capabilities = format!(
                "wfd_client_rtp_ports=RTP/AVP/UDP;unicast;rtp-port0={rtp_port};rtp-port1=0\r\n\
                 wfd_video_formats=32,640x480p30-1\r\n\
                 wfd_audio_codecs=LPCM/44100/2\r\n"
            );
            let _ = write_line(
                stream,
                &format!(
                    "RTSP/1.0 200 OK\r\nCSeq: 3\r\nContent-Type: application/wfd\r\nContent-Length: {}\r\n\r\n{}",
                    capabilities.len(),
                    capabilities
                ),
            );
            // M4: the source chooses a format.
            if read_message(stream).is_err() {
                return;
            }
            let _ = write_line(stream, "RTSP/1.0 200 OK\r\nCSeq: 4\r\n\r\n");
            // M5: the source triggers the setup.
            if read_message(stream).is_err() {
                return;
            }
            let _ = write_line(stream, "RTSP/1.0 200 OK\r\nCSeq: 5\r\n\r\n");
            // M6: we set the transport up.
            let _ = write_line(
                stream,
                &format!(
                    "SETUP rtsp://127.0.0.1/wfd RTSP/1.0\r\nCSeq: 6\r\nTransport: RTP/AVP/UDP;unicast;client-port={rtp_port}-{}\r\n\r\n",
                    rtp_port + 1
                ),
            );
            let reply = match read_message(stream) {
                Ok(reply) => reply,
                Err(_) => return,
            };
            let session = reply
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    if key.trim().eq_ignore_ascii_case("Session") {
                        Some(value.trim().to_string())
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            // M7: we start playing.
            let _ = write_line(
                stream,
                &format!(
                    "PLAY rtsp://127.0.0.1/wfd RTSP/1.0\r\nCSeq: 7\r\nSession: {session}\r\n\r\n"
                ),
            );
            let _ = read_message(stream);
        }
    }

    impl Drop for FakeSink {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// A loopback port nothing is listening on.
    fn unused_port() -> u16 {
        TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    #[test]
    fn connect_to_handshakes_with_the_target_sink() {
        let sink = FakeSink::spawn(50000);
        let mut log = |_: &str| {};
        let session = Server::connect_to(sink.address, &mut log, Duration::from_secs(5), None)
            .unwrap()
            .expect("the handshake should have run");
        assert_eq!(session.stage, Stage::Playing);
        assert_eq!(session.peer, sink.address);
        assert_eq!(session.rtp_port, Some(50000));
        assert!(session.capabilities.unwrap().is_primary_sink());
        assert!(sink.contacted.load(Ordering::SeqCst));
    }

    #[test]
    fn connect_to_does_not_use_a_different_sink() {
        let target = FakeSink::spawn(50000);
        let other = FakeSink::spawn(50002);
        let mut log = |_: &str| {};
        let session = Server::connect_to(target.address, &mut log, Duration::from_secs(5), None)
            .unwrap()
            .expect("the handshake should have run");
        assert_eq!(session.peer, target.address);
        assert!(target.contacted.load(Ordering::SeqCst));
        // The other sink was never even connected to: with the old
        // wait-for-any-sink shape, whichever sink connected first won.
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !other.contacted.load(Ordering::SeqCst),
            "the source connected to the wrong sink"
        );
    }

    #[test]
    fn connect_to_an_unreachable_sink_fails() {
        let address = SocketAddr::from(([127, 0, 0, 1], unused_port()));
        let mut log = |_: &str| {};
        let outcome = Server::connect_to(address, &mut log, Duration::from_secs(5), None);
        assert!(outcome.is_err(), "connecting to nothing should fail");
    }

    #[test]
    fn connect_to_returns_none_when_cancelled_before_connecting() {
        let sink = FakeSink::spawn(50000);
        let cancel = AtomicBool::new(true);
        let mut log = |_: &str| {};
        let outcome = Server::connect_to(
            sink.address,
            &mut log,
            Duration::from_secs(5),
            Some(&cancel),
        )
        .unwrap();
        assert!(outcome.is_none(), "a stopped cast connects to nobody");
        assert!(
            !sink.contacted.load(Ordering::SeqCst),
            "the cancelled connect still reached the sink"
        );
    }

    #[test]
    fn waiting_for_a_sink_returns_none_when_cancelled() {
        let server = Server::bind(0).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            let mut log = |_: &str| {};
            let started = std::time::Instant::now();
            // A 60 s wait that must end promptly on cancellation, not at
            // its deadline: this is the wait phase `StopCast` could never
            // interrupt before.
            let outcome = server
                .wait_for_sink(&mut log, std::time::Duration::from_secs(60), Some(&cancel))
                .unwrap();
            assert!(outcome.is_none());
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "cancellation took {:?}, expected well under 5 s",
                started.elapsed()
            );
        });
    }

    #[test]
    fn waiting_for_a_sink_times_out_without_a_cancellation() {
        let server = Server::bind(0).unwrap();
        let mut log = |_: &str| {};
        let started = std::time::Instant::now();
        let outcome = server
            .wait_for_sink(&mut log, std::time::Duration::from_secs(1), None)
            .unwrap();
        assert!(outcome.is_none());
        assert!(started.elapsed() >= std::time::Duration::from_secs(1));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
