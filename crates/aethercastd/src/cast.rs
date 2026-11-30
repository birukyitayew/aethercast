//! Running a cast session.
//!
//! The same code serves the command line and the D-Bus API, so the two can
//! never disagree about what a session does.

use std::net::{IpAddr, SocketAddr};

use anyhow::Context;
use gstreamer::prelude::*;

use crate::core::Manager;
use crate::media;
use crate::radio::Radio;
use crate::rtsp;

/// How a session should be run.
#[derive(Debug, Clone)]
pub struct Options {
    /// The RTSP control port to listen on.
    pub port: u16,
    /// How long to wait for a sink to connect, in seconds.
    pub wait: u32,
    /// How long to stream for, in seconds. Zero means until the sink leaves.
    pub seconds: u32,
    /// Form a Wi-Fi Direct group and serve the session on it.
    pub group: bool,
    /// The frequency for the group, in MHz.
    pub freq: Option<u32>,
    /// The sink to cast to, as a control-port address.
    ///
    /// When this is set the source connects out to that sink instead of
    /// waiting for one to connect: the session is for that sink and no
    /// other. This is how a sink on the loopback interface or on the LAN
    /// is named, and how tests name a fake sink.
    pub target: Option<SocketAddr>,
    /// The device to cast to, by its id.
    ///
    /// When this is set — as `StartCast` always sets it — the cast is
    /// for that device: its address is resolved first (from the device
    /// record, or from the Wi-Fi Direct group it joins), the source
    /// connects to it, and a failure names it. A cast with neither this
    /// nor `target` waits for any sink, as before.
    pub target_device: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            port: rtsp::DEFAULT_CONTROL_PORT,
            wait: 60,
            seconds: 30,
            group: false,
            freq: None,
            target: None,
            target_device: None,
        }
    }
}

/// A sink the source has chosen to connect to.
#[derive(Debug, Clone)]
pub struct Target {
    /// The device, as the user named it.
    pub device: String,
    /// Its control-port address.
    pub address: SocketAddr,
}

/// What a cast does about a sink: connect to a chosen one, or wait for one.
#[derive(Debug)]
enum TargetDecision {
    /// Connect out to this sink.
    Connect(Target),
    /// Wait for any sink to connect, as before.
    Listen,
    /// The cast was stopped while the target was being resolved.
    Cancelled,
}

/// Run a cast session: connect to the chosen sink — or wait for one —
/// negotiate with it, and stream.
///
/// `cancel` is the session's cancellation flag, if this run belongs to one:
/// `StopCast` sets it, and the run then tears the pipeline down and returns
/// `Ok(())` instead of streaming to its `seconds` deadline. `None` — the
/// command line — runs to the deadline as before. The flag is the same one
/// `StopCast` uses in the #19 work, so a stop that lands while the source
/// is connecting to its sink, or while it waits for the sink's group
/// address, ends the run instead of starting a stream nobody asked for.
pub fn run(
    manager: &Manager,
    profile: &media::Profile,
    options: &Options,
    log: &mut dyn FnMut(&str),
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> anyhow::Result<()> {
    // On a Wi-Fi Display session the sink reaches us on the group
    // interface, so the group has to exist before the server is bound.
    // The radio is optional: a sink that already found us does not need us
    // to be advertising, and a build server has no adapter at all.
    let mut radio = match Radio::open(manager.interface()) {
        Ok(radio) => Some(radio),
        Err(e) => {
            if options.group {
                return Err(e).context("forming a group needs the wireless adapter");
            }
            log(&format!(
                "note: no wireless adapter ({e}), serving the session anyway"
            ));
            None
        }
    };

    let mut group_address = None;
    let mut group_interface: Option<String> = None;
    if options.group {
        let radio = radio
            .as_mut()
            .expect("the radio was opened for a group request");
        // A group left over from an earlier session can make the next one
        // fail with "Name not unique on network", so clear it first.
        let _ = radio.p2p_group_remove();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let removed = radio.remove_stale_group_interfaces()?;
        if !removed.is_empty() {
            log(&format!(
                "removed stale group interface(s): {}",
                removed.join(", ")
            ));
        } else if !radio.p2p_group_interfaces().is_empty() {
            let stale = radio.p2p_group_interfaces().join(", ");
            log(&format!(
                "note: {stale} is left over and needs 'sudo iw dev {stale} del'"
            ));
        }

        let before = radio.p2p_group_interfaces();
        radio.p2p_group_add(options.freq)?;
        log(&format!("group requested (freq: {:?})", options.freq));
        let interface =
            radio.wait_for_group_interface(&before, std::time::Duration::from_secs(20))?;
        match interface {
            Some((interface, address)) => {
                log(&format!("the group is up on {interface} ({address})"));
                if options.target_device.is_some() {
                    log("the sink must join the group; the cast will then connect to it");
                } else {
                    log(&format!(
                        "a sink must join the group and connect to {address}:{}",
                        options.port
                    ));
                }
                group_interface = Some(interface);
                group_address = Some(address);
            }
            None => {
                log("the group interface has no address yet - it gets one");
                log("when a peer joins, so the session will be served on all");
                log("addresses until then");
                group_interface = radio
                    .p2p_group_interfaces()
                    .into_iter()
                    .find(|interface| !before.contains(interface));
            }
        }
    }

    // The sink has to be discoverable before it can connect, so advertise.
    if let Some(radio) = radio.as_mut() {
        let ie = crate::wfd::source_ie(rtsp::DEFAULT_CONTROL_PORT, 200);
        let _ = radio.set_wfd_ie(&ie);
    }

    // A group that is already up — formed by an earlier cast, or by
    // `p2p group` — is a group the sink can already be on, even when
    // this run did not form one.
    let group_interface = group_interface.or_else(|| {
        radio
            .as_ref()
            .and_then(|radio| radio.p2p_group_interfaces().into_iter().next())
    });

    let session = match resolve_target(manager, options, group_interface.as_deref(), log, cancel)? {
        TargetDecision::Cancelled => return Ok(()),
        TargetDecision::Connect(target) => {
            let session = rtsp::Server::connect_to(
                target.address,
                log,
                std::time::Duration::from_secs(options.wait as u64),
                cancel,
            )
            .map_err(|e| {
                anyhow::anyhow!(
                    "could not connect to device {} at {}: {e}",
                    target.device,
                    target.address
                )
            })?;
            let Some(session) = session else {
                return Ok(());
            };
            session
        }
        TargetDecision::Listen => {
            let server = match group_address {
                Some(address) => rtsp::Server::bind_to(IpAddr::V4(address), options.port),
                None => rtsp::Server::bind(options.port),
            }
            .map_err(|e| anyhow::anyhow!("binding port {} failed: {e}", options.port))?;
            log(&format!(
                "waiting for a sink on port {} for up to {}s",
                server.port(),
                options.wait
            ));
            // The wait is now a real deadline, not just a log line:
            // `handle_once` blocked in `accept()` forever, so a cast
            // waiting for a sink could never be stopped — or end —
            // until one connected.
            let Some(session) = server.wait_for_sink(
                log,
                std::time::Duration::from_secs(options.wait as u64),
                cancel,
            )?
            else {
                // A timeout ends the run; a cancellation ends it too,
                // and either way there is no sink to stream to.
                return Ok(());
            };
            session
        }
    };
    log(&format!("handshake reached {:?}", session.stage));
    if let Some(caps) = &session.capabilities {
        log(&format!("sink capabilities: {caps:?}"));
        if caps.is_primary_sink() {
            log("the sink is a primary sink: it wants a single MPEG-TS stream");
        } else {
            log("the sink is a secondary sink: it wants audio only");
        }
    }
    let Some(rtp_port) = session.rtp_port else {
        anyhow::bail!("the sink did not give us an RTP port, so there is nowhere to stream to");
    };
    // A stop that landed during the handshake must not start a stream the
    // sink will never be told has ended.
    if is_cancelled(cancel) {
        log("the cast was stopped before streaming started");
        return Ok(());
    }
    log(&format!(
        "streaming to {}:{} for {}s",
        session.peer.ip(),
        rtp_port,
        options.seconds
    ));

    let sink = media::Sink::Udp {
        host: session.peer.ip().to_string(),
        port: rtp_port,
    };
    let built = media::build(profile, &sink)?;

    let bus = built.pipeline.bus().expect("the pipeline has a bus");
    if let Err(e) = built.pipeline.set_state(gstreamer::State::Playing) {
        let mut detail = String::new();
        while let Some(message) = bus.timed_pop(gstreamer::ClockTime::ZERO) {
            if let gstreamer::MessageView::Error(err) = message.view() {
                detail = format!("{err}\n{}", err.debug().unwrap_or_default());
                break;
            }
        }
        built.pipeline.set_state(gstreamer::State::Null).ok();
        anyhow::bail!("the pipeline would not start: {e}\n{detail}");
    }

    let deadline = if options.seconds == 0 {
        None
    } else {
        Some(std::time::Instant::now() + std::time::Duration::from_secs(options.seconds as u64))
    };
    if stream_until_done(&built.pipeline, &bus, deadline, cancel)? {
        log("the stream was stopped");
        return Ok(());
    }
    log("the stream finished");
    Ok(())
}

/// Whether a cancellation flag is set, if there is one.
fn is_cancelled(cancel: Option<&std::sync::atomic::AtomicBool>) -> bool {
    cancel
        .map(|flag| flag.load(std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false)
}

/// Run a pipeline that is already `Playing` until its deadline, an error,
/// or a cancellation.
///
/// Returns `true` when cancellation stopped it. Either way the pipeline is
/// left in `Null`: a stopped cast must not keep streaming, and a finished
/// one must not keep its elements alive. The bus is polled every 200 ms,
/// so a stop is noticed within 200 ms plus the time `set_state(Null)`
/// takes — not at the `seconds` deadline, which is the defect this exists
/// to fix.
fn stream_until_done(
    pipeline: &gstreamer::Pipeline,
    bus: &gstreamer::Bus,
    deadline: Option<std::time::Instant>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> anyhow::Result<bool> {
    loop {
        if is_cancelled(cancel) {
            pipeline.set_state(gstreamer::State::Null).ok();
            return Ok(true);
        }
        if let Some(message) = bus.timed_pop(gstreamer::ClockTime::from_mseconds(200)) {
            if let gstreamer::MessageView::Error(err) = message.view() {
                pipeline.set_state(gstreamer::State::Null).ok();
                anyhow::bail!("the stream failed: {err}");
            }
        }
        if let Some(deadline) = deadline {
            if std::time::Instant::now() >= deadline {
                break;
            }
        }
    }
    pipeline.set_state(gstreamer::State::Null).ok();
    Ok(false)
}

/// Decide which sink a cast is for, and where that sink is.
///
/// The order is the point. An explicit address wins: it is how a sink is
/// named for a test, and how a sink on the LAN is named. Next, a device
/// whose address is already known — from its device record, or from the
/// group it has joined. Only when a device is named but its address is
/// not known does the run fail, naming the device: waiting for *any*
/// sink in that case is the defect this exists to fix, and a failure
/// that names the device is what the user needs to act on.
fn resolve_target(
    manager: &Manager,
    options: &Options,
    group_interface: Option<&str>,
    log: &mut dyn FnMut(&str),
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> anyhow::Result<TargetDecision> {
    if let Some(address) = options.target {
        let device = options
            .target_device
            .clone()
            .unwrap_or_else(|| address.to_string());
        return Ok(TargetDecision::Connect(Target { device, address }));
    }
    let Some(device) = options.target_device.clone() else {
        return Ok(TargetDecision::Listen);
    };
    if let Some(address) = manager.resolve_target(&device) {
        return Ok(TargetDecision::Connect(Target { device, address }));
    }
    let Some(interface) = group_interface else {
        anyhow::bail!(
            "device {device} has no known address: it has not been seen with an IP address, \
             and no Wi-Fi Direct group is up for it to join. Discover it first, or cast \
             with --group so a group is formed for it"
        );
    };
    // The sink has joined the group when its hardware address appears in
    // the neighbour table on the group interface; until then there is
    // nothing to connect to, and the wait is bounded by `options.wait`.
    log(&format!(
        "waiting for device {device} to join the group on {interface}"
    ));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(options.wait as u64);
    let macs: Vec<String> = {
        let mut macs = vec![device.clone()];
        if let Some(known) = manager.device(&device) {
            if let Some(address) = known.address {
                macs.push(address);
            }
        }
        macs
    };
    let macs: Vec<&str> = macs.iter().map(String::as_str).collect();
    loop {
        if is_cancelled(cancel) {
            log("the cast was stopped while waiting for the device to join the group");
            return Ok(TargetDecision::Cancelled);
        }
        if let Some(ip) = Radio::peer_group_address(interface, &macs) {
            let address = SocketAddr::new(IpAddr::V4(ip), control_port(manager, &device));
            return Ok(TargetDecision::Connect(Target { device, address }));
        }
        if std::time::Instant::now() >= deadline {
            anyhow::bail!(
                "device {device} did not join the group on {interface} within {}s: \
                 no address appeared for it, so there is nothing to connect to",
                options.wait
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// The control port a device advertised, or the default.
fn control_port(manager: &Manager, device: &str) -> u16 {
    manager
        .device(device)
        .and_then(|device| device.wfd)
        .and_then(|wfd| wfd.get("control_port")?.as_u64())
        .and_then(|port| u16::try_from(port).ok())
        .unwrap_or(rtsp::DEFAULT_CONTROL_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real pipeline, streaming a test pattern to a file: no display, no
    /// sink, no radio — the same shape the streaming loop runs in a cast.
    fn playing_pipeline() -> (media::Pipeline, gstreamer::Bus, String) {
        gstreamer::init().ok();
        let profile = media::Profile {
            test_pattern: true,
            ..media::Profile::default()
        };
        let path = format!(
            "/tmp/aethercast-19-stream-{}.ts",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let built = media::build(&profile, &media::Sink::File(path.clone())).unwrap();
        let bus = built.pipeline.bus().expect("the pipeline has a bus");
        built.pipeline.set_state(gstreamer::State::Playing).unwrap();
        (built, bus, path)
    }

    #[test]
    fn cancellation_stops_a_streaming_pipeline_promptly() {
        let (built, bus, path) = playing_pipeline();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            let started = std::time::Instant::now();
            // A 30 s stream that must end on cancellation, not at its
            // deadline: the defect was a thread that kept the pipeline in
            // `Playing` for the full 30 s after `StopCast`.
            let stopped = stream_until_done(
                &built.pipeline,
                &bus,
                Some(std::time::Instant::now() + std::time::Duration::from_secs(30)),
                Some(&cancel),
            )
            .unwrap();
            assert!(stopped, "the stream should report that it was cancelled");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "cancellation took {:?}, expected well under 5 s",
                started.elapsed()
            );
        });
        assert_eq!(built.pipeline.current_state(), gstreamer::State::Null);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn no_cancellation_runs_to_its_deadline() {
        let (built, bus, path) = playing_pipeline();
        let started = std::time::Instant::now();
        let stopped = stream_until_done(
            &built.pipeline,
            &bus,
            Some(std::time::Instant::now() + std::time::Duration::from_secs(1)),
            None,
        )
        .unwrap();
        assert!(!stopped, "the stream should report that it finished");
        assert!(started.elapsed() >= std::time::Duration::from_secs(1));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(built.pipeline.current_state(), gstreamer::State::Null);
        let _ = std::fs::remove_file(path);
    }

    /// A loopback port nothing is listening on.
    fn unused_port() -> u16 {
        std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    #[test]
    fn an_unreachable_target_fails_naming_the_device() {
        let manager = Manager::new("wlan0");
        let profile = media::Profile::default();
        let address: SocketAddr = format!("127.0.0.1:{}", unused_port()).parse().unwrap();
        let options = Options {
            target: Some(address),
            target_device: Some("Living Room TV".to_string()),
            wait: 5,
            seconds: 1,
            ..Options::default()
        };
        let mut log = |_: &str| {};
        let started = std::time::Instant::now();
        let outcome = run(&manager, &profile, &options, &mut log, None);
        let error = outcome.expect_err("an unreachable sink should fail the cast");
        let error = error.to_string();
        assert!(error.contains("Living Room TV"), "{error}");
        assert!(error.contains(&address.to_string()), "{error}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "the failure took {:?}, expected a prompt refusal",
            started.elapsed()
        );
    }

    #[test]
    fn an_unknown_device_fails_naming_it_instead_of_waiting_for_any_sink() {
        let manager = Manager::new("wlan0");
        let profile = media::Profile::default();
        let options = Options {
            target_device: Some("aa:bb:cc:dd:ee:ff".to_string()),
            wait: 60,
            seconds: 1,
            ..Options::default()
        };
        let mut log = |_: &str| {};
        let started = std::time::Instant::now();
        // The old shape would have bound the control port and waited for
        // whichever sink connected first; the failure must be fast.
        let outcome = run(&manager, &profile, &options, &mut log, None);
        let error = outcome.expect_err("an unknown device should fail the cast");
        assert!(error.to_string().contains("aa:bb:cc:dd:ee:ff"), "{error}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "the failure took {:?}, expected a fast refusal, not a 60 s wait",
            started.elapsed()
        );
    }

    #[test]
    fn a_cancelled_connect_returns_without_a_sink() {
        let manager = Manager::new("wlan0");
        let profile = media::Profile::default();
        let address: SocketAddr = format!("127.0.0.1:{}", unused_port()).parse().unwrap();
        let options = Options {
            target: Some(address),
            target_device: Some("Living Room TV".to_string()),
            wait: 5,
            seconds: 1,
            ..Options::default()
        };
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let mut log = |_: &str| {};
        let outcome = run(&manager, &profile, &options, &mut log, Some(&cancel));
        assert!(outcome.is_ok(), "a stopped cast ends cleanly: {outcome:?}");
    }
}
