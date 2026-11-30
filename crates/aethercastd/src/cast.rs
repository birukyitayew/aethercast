//! Running a cast session.
//!
//! The same code serves the command line and the D-Bus API, so the two can
//! never disagree about what a session does.

use std::net::IpAddr;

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
}

impl Default for Options {
    fn default() -> Self {
        Self {
            port: rtsp::DEFAULT_CONTROL_PORT,
            wait: 60,
            seconds: 30,
            group: false,
            freq: None,
        }
    }
}

/// Run a cast session: wait for a sink, negotiate with it, and stream.
///
/// `cancel` is the session's cancellation flag, if this run belongs to one:
/// `StopCast` sets it, and the run then tears the pipeline down and returns
/// `Ok(())` instead of streaming to its `seconds` deadline. `None` — the
/// command line — runs to the deadline as before.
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
                log(&format!(
                    "a sink must join the group and connect to {address}:{}",
                    options.port
                ));
                group_address = Some(address);
            }
            None => {
                log("the group interface has no address yet - it gets one");
                log("when a peer joins, so the session will be served on all");
                log("addresses until then");
            }
        }
    }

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

    // The sink has to be discoverable before it can connect, so advertise.
    if let Some(radio) = radio.as_mut() {
        let ie = crate::wfd::source_ie(rtsp::DEFAULT_CONTROL_PORT, 200);
        let _ = radio.set_wfd_ie(&ie);
    }

    // The wait is now a real deadline, not just a log line: `handle_once`
    // blocked in `accept()` forever, so a cast waiting for a sink could
    // never be stopped — or end — until one connected.
    let Some(session) = server.wait_for_sink(
        log,
        std::time::Duration::from_secs(options.wait as u64),
        cancel,
    )?
    else {
        // A timeout ends the run; a cancellation ends it too, and either
        // way there is no sink to stream to.
        return Ok(());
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
}
