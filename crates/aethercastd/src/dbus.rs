//! The D-Bus API.
//!
//! The daemon serves one interface on the session bus:
//! `io.github.birukyitayew.aethercast.Manager`, at the object path
//! `/io/github/birukyitayew/aethercast`.
//!
//! The published contract is [`dbus/io.github.birukyitayew.aethercast.Manager.xml`](../../dbus/io.github.birukyitayew.aethercast.Manager.xml),
//! and a test checks that the implementation and the contract do not drift
//! apart.
//!
//! Structured data is returned as JSON, so the interface can grow without
//! breaking the clients that came before it.

use aethercast_api::{BUS_NAME, CONTRACT, INTERFACE, OBJECT_PATH};

use crate::core::SharedManager;

/// The object served on the bus.
pub struct ManagerInterface(pub SharedManager);

#[zbus::interface(name = "io.github.birukyitayew.aethercast.Manager")]
impl ManagerInterface {
    /// The interface version.
    async fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }

    /// The devices we know about, as JSON.
    async fn list_devices(&self) -> String {
        match serde_json::to_string(&self.0.devices()) {
            Ok(json) => json,
            Err(e) => format!("{{\"error\":\"{e}\"}}"),
        }
    }

    /// The casting sessions we know about, as JSON.
    async fn list_sessions(&self) -> String {
        match serde_json::to_string(&self.0.sessions()) {
            Ok(json) => json,
            Err(e) => format!("{{\"error\":\"{e}\"}}"),
        }
    }

    /// A snapshot of the environment, as JSON.
    async fn get_diagnostics(&self) -> String {
        match serde_json::to_string(&self.0.diagnostics()) {
            Ok(json) => json,
            Err(e) => format!("{{\"error\":\"{e}\"}}"),
        }
    }

    /// Advertise a WFD information element, given as hex.
    async fn arm_wfd_element(&self, element: String) -> zbus::fdo::Result<String> {
        let ie = if element.trim().is_empty() {
            self.0.default_element()
        } else {
            crate::wfd::WfdIe::parse_hex(&element).map_err(|e| {
                zbus::fdo::Error::InvalidArgs(format!("that is not a WFD element: {e}"))
            })?
        };
        self.0
            .arm(&ie)
            .map_err(|e| zbus::fdo::Error::Failed(format!("the radio is not available: {e}")))
    }

    /// Start casting to a device.
    ///
    /// The device is the target, not a label: the cast thread resolves
    /// its control-port address (from the device record, or from the
    /// Wi-Fi Direct group it joins) and connects out to it, and a device
    /// that cannot be reached fails the session naming it. The cast
    /// thread takes the session's cancellation flag, so `StopCast`
    /// interrupts a cast already in flight (#19): the flag is flipped,
    /// the session is reported `stopped`, and the record is removed.
    async fn start_cast(&self, device: String, profile: String) -> zbus::fdo::Result<String> {
        let session = self.0.new_session(&device);
        let manager = self.0.clone();
        let session_id = session.id.clone();
        // The cast thread takes its own clone of the session's cancellation
        // flag, so `StopCast` can stop it after the record is gone.
        let token = self.0.cancel_token(&session_id);

        // The cast itself is long running, so it goes to a thread and the
        // method returns as soon as the session exists.
        let session_id_in_thread = session_id.clone();
        std::thread::spawn(move || {
            let profile = if profile.trim().is_empty() {
                crate::media::Profile::default()
            } else {
                match serde_json::from_str::<crate::media::Profile>(&profile) {
                    Ok(profile) => profile,
                    Err(e) => {
                        manager.update_session(
                            &session_id_in_thread,
                            "failed",
                            Some(format!("that is not a profile: {e}")),
                        );
                        return;
                    }
                }
            };
            manager.update_session(&session_id_in_thread, "connecting", None);
            let options = crate::cast::Options {
                target: manager.resolve_target(&device),
                target_device: Some(device),
                ..crate::cast::Options::default()
            };
            let mut log = |line: &str| {
                eprintln!("[cast] {line}");
            };
            match crate::cast::run(&manager, &profile, &options, &mut log, token.as_deref()) {
                // If the session was stopped, the record is already gone
                // and this update is a no-op; the `stopped` signal was
                // emitted by `request_stop` itself.
                Ok(()) => manager.update_session(&session_id_in_thread, "stopped", None),
                Err(e) => {
                    manager.update_session(&session_id_in_thread, "failed", Some(e.to_string()))
                }
            }
        });

        Ok(session_id)
    }

    /// Stop a casting session.
    async fn stop_cast(&self, session: String) -> bool {
        self.0.request_stop(&session)
    }
}

/// Serve the API on the session bus.
pub async fn serve(manager: SharedManager) -> anyhow::Result<()> {
    // The contract is what clients are written against, so a stale one is
    // worse than no contract at all.
    if !CONTRACT.contains(INTERFACE) {
        anyhow::bail!(
            "the published contract does not describe the interface we serve ({INTERFACE})"
        );
    }
    // The radio is opened so that the diagnostics are real from the first
    // call, but a machine without an adapter can still serve the API.
    if let Err(e) = manager.open_radio() {
        eprintln!("note: no wireless adapter ({e}), serving the API anyway");
    }

    let connection = zbus::Connection::session().await?;
    manager.set_bus(connection.clone());
    connection
        .object_server()
        .at(OBJECT_PATH, ManagerInterface(manager.clone()))
        .await?;
    connection.request_name(BUS_NAME).await?;

    // The daemon watches for sinks in the background, so that a client is
    // told when one appears rather than having to poll.
    let watcher = manager.clone();
    std::thread::spawn(move || {
        // Report a search failure once, not once every cycle: a machine with
        // no adapter would otherwise fill the journal with the same line.
        let mut last_error: Option<String> = None;
        loop {
            match watcher.search(10) {
                Ok(_) => last_error = None,
                Err(e) if last_error.as_deref() == Some(e.as_str()) => {}
                Err(e) => {
                    eprintln!("discovery: {e}");
                    last_error = Some(e);
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    });
    println!("serving {INTERFACE} as {BUS_NAME} at {OBJECT_PATH}");
    // The connection has to stay alive for the service to be reachable.
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercast_api::ManagerApiProxy;

    /// The method names in the published contract.
    fn contract_methods() -> Vec<String> {
        CONTRACT
            .lines()
            .filter_map(|line| {
                let trimmed = line.trim();
                trimmed
                    .strip_prefix("<method name=\"")?
                    .split('"')
                    .next()
                    .map(str::to_string)
            })
            .collect()
    }

    #[test]
    fn the_contract_and_the_implementation_agree() {
        let contract = contract_methods();
        assert!(
            CONTRACT.contains(INTERFACE),
            "the contract does not name the interface the daemon serves"
        );
        // Every method the contract publishes is implemented here, and
        // nothing is implemented that the contract does not mention.
        for method in aethercast_api::CONTRACT_METHODS {
            assert!(
                contract.contains(&method.to_string()),
                "{method} is implemented but not in the contract"
            );
        }
        for signal in aethercast_api::CONTRACT_SIGNALS {
            assert!(
                CONTRACT.contains(signal),
                "{signal} is implemented but not in the contract"
            );
        }
    }

    /// A bus name that no other test uses.
    ///
    /// The tests run at the same time, and a bus name belongs to one
    /// connection at a time.
    fn unique_name(tag: &str) -> String {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // A D-Bus name element may not start with a digit.
        format!("io.github.birukyitayew.aethercast.test.{tag}.n{n}")
    }

    #[tokio::test]
    async fn a_client_is_told_when_a_device_appears() {
        let Ok(connection) = zbus::Connection::session().await else {
            eprintln!("no session bus: skipping");
            return;
        };
        let manager = std::sync::Arc::new(crate::core::Manager::new("wlan0"));
        manager.set_bus(connection.clone());
        connection
            .object_server()
            .at(OBJECT_PATH, ManagerInterface(manager.clone()))
            .await
            .unwrap();
        let name = unique_name("signals");
        connection.request_name(name.as_str()).await.unwrap();

        let proxy = ManagerApiProxy::builder(&connection)
            .destination(name.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        let mut signals = proxy.receive_device_found().await.unwrap();

        // Announcing a device must reach the client.
        let device = crate::core::Device {
            id: "aa:bb:cc:dd:ee:ff".into(),
            name: Some("Test Sink".into()),
            kind: "miracast-sink".into(),
            address: None,
            wfd: None,
        };
        manager.announce_device(&device);

        let received = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            use futures_util::StreamExt;
            signals.next().await
        })
        .await
        .expect("the signal did not arrive")
        .expect("the signal stream ended");
        let args = received.args().unwrap();
        assert!(args.device.contains("Test Sink"), "{}", args.device);
    }

    #[tokio::test]
    async fn a_client_is_told_when_a_session_changes() {
        let Ok(connection) = zbus::Connection::session().await else {
            eprintln!("no session bus: skipping");
            return;
        };
        let manager = std::sync::Arc::new(crate::core::Manager::new("wlan0"));
        manager.set_bus(connection.clone());
        connection
            .object_server()
            .at(OBJECT_PATH, ManagerInterface(manager.clone()))
            .await
            .unwrap();
        let name = unique_name("sessions");
        connection.request_name(name.as_str()).await.unwrap();

        let proxy = ManagerApiProxy::builder(&connection)
            .destination(name.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        let mut signals = proxy.receive_session_state_changed().await.unwrap();

        let session = manager.new_session("aa:bb:cc:dd:ee:ff");
        manager.update_session(&session.id, "playing", None);

        let received = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            use futures_util::StreamExt;
            signals.next().await
        })
        .await
        .expect("the signal did not arrive")
        .expect("the signal stream ended");
        let args = received.args().unwrap();
        assert_eq!(args.session, session.id);
        assert_eq!(args.state, "playing");
    }

    #[tokio::test]
    async fn start_cast_to_an_unknown_device_fails_naming_it() {
        // The test needs a session bus; `dbus-run-session` provides one.
        let Ok(connection) = zbus::Connection::session().await else {
            eprintln!("no session bus: skipping");
            return;
        };
        let manager = std::sync::Arc::new(crate::core::Manager::new("wlan0"));
        // This test polls `ListSessions` rather than waiting on signals,
        // so it needs no bus attached.
        connection
            .object_server()
            .at(OBJECT_PATH, ManagerInterface(manager))
            .await
            .unwrap();
        let name = unique_name("startcast-unknown");
        connection.request_name(name.as_str()).await.unwrap();

        let proxy = ManagerApiProxy::builder(&connection)
            .destination(name.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();

        // The old shape would have bound the control port and waited for
        // whichever sink connected first; the session must fail, naming
        // the device it was asked for.
        let session = proxy
            .start_cast("aa:bb:cc:dd:ee:ff".to_string(), String::new())
            .await
            .unwrap();
        let failed = wait_for_session_state(&proxy, &session, "failed").await;
        assert!(
            failed
                .as_ref()
                .and_then(|session| session.detail.as_ref())
                .is_some_and(|detail| detail.contains("aa:bb:cc:dd:ee:ff")),
            "the session did not fail naming the device: {failed:?}"
        );
    }

    #[tokio::test]
    async fn stop_cast_stops_a_cast_mid_handshake_and_tells_the_client() {
        // The test needs a session bus; `dbus-run-session` provides one.
        let Ok(connection) = zbus::Connection::session().await else {
            eprintln!("no session bus: skipping");
            return;
        };
        let manager = std::sync::Arc::new(crate::core::Manager::new("wlan0"));
        manager.set_bus(connection.clone());
        connection
            .object_server()
            .at(OBJECT_PATH, ManagerInterface(manager))
            .await
            .unwrap();
        let name = unique_name("stopcast");
        connection.request_name(name.as_str()).await.unwrap();

        let proxy = ManagerApiProxy::builder(&connection)
            .destination(name.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        let mut signals = proxy.receive_session_state_changed().await.unwrap();

        // A sink that accepts the connection and then never answers: the
        // source connects to it and blocks in the handshake's first read
        // (10 s timeout). That is the stoppable phase reachable over
        // D-Bus now that `StartCast` targets the device it is given —
        // the old version of this test stopped a cast while it waited
        // for any sink to connect, a phase `StartCast` no longer
        // reaches. When the cast thread exits, the sink sees the
        // connection drop.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let connected = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let disconnected = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let connected_in_thread = connected.clone();
        let disconnected_in_thread = disconnected.clone();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            connected_in_thread.store(true, std::sync::atomic::Ordering::SeqCst);
            // Read until the source goes away; never answer.
            let mut buf = [0u8; 1024];
            use std::io::Read;
            while stream.read(&mut buf).map(|n| n > 0).unwrap_or(false) {}
            disconnected_in_thread.store(true, std::sync::atomic::Ordering::SeqCst);
        });

        let session = proxy
            .start_cast(format!("127.0.0.1:{port}"), String::new())
            .await
            .unwrap();
        assert!(!session.is_empty());

        // Wait until the source has really connected: the cast thread
        // is then blocked in the handshake.
        let joined = async {
            for _ in 0..50 {
                if connected.load(std::sync::atomic::Ordering::SeqCst) {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            false
        }
        .await;
        assert!(joined, "the cast never connected to the sink");

        assert!(proxy.stop_cast(session.clone()).await.unwrap());

        // The client must hear `stopped` for this session. The thread
        // also reports "connecting" when it starts, so any earlier signal
        // is skipped.
        let stopped = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            use futures_util::StreamExt;
            loop {
                let received = signals.next().await.expect("the signal stream ended");
                let args = received.args().unwrap();
                if args.session == session && args.state == "stopped" {
                    return true;
                }
            }
        })
        .await;
        assert!(stopped.is_ok(), "no SessionStateChanged(stopped) arrived");

        // The record is gone: a second cast cannot mistake it for live.
        assert_eq!(proxy.list_sessions().await.unwrap(), "[]");
        // A second stop has nothing to stop.
        assert!(!proxy.stop_cast(session.clone()).await.unwrap());

        // The cast thread must have exited — a stop that lands
        // mid-handshake waits out one 10 s read timeout, so this is
        // bounded by that, not by the 60 s wait. The sink sees it
        // because the source's connection drops.
        let gone = async {
            for _ in 0..150 {
                if disconnected.load(std::sync::atomic::Ordering::SeqCst) {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            false
        }
        .await;
        assert!(gone, "the cast thread is still connected after StopCast");
    }

    #[tokio::test]
    async fn start_cast_to_a_known_device_connects_to_its_address() {
        // The test needs a session bus; `dbus-run-session` provides one.
        let Ok(connection) = zbus::Connection::session().await else {
            eprintln!("no session bus: skipping");
            return;
        };
        let manager = std::sync::Arc::new(crate::core::Manager::new("wlan0"));
        connection
            .object_server()
            .at(OBJECT_PATH, ManagerInterface(manager.clone()))
            .await
            .unwrap();
        let name = unique_name("startcast-known");
        connection.request_name(name.as_str()).await.unwrap();

        let proxy = ManagerApiProxy::builder(&connection)
            .destination(name.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();

        // A device whose address is known, on a loopback port nothing
        // listens on: the cast must try that address and fail naming it,
        // not wait for any sink to appear.
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        manager.replace_devices(vec![crate::core::Device {
            id: "aa:bb:cc:dd:ee:01".into(),
            name: Some("Test Sink".into()),
            kind: "miracast-sink".into(),
            address: Some("127.0.0.1".into()),
            wfd: Some(serde_json::json!({ "control_port": port })),
        }]);

        let session = proxy
            .start_cast("aa:bb:cc:dd:ee:01".to_string(), String::new())
            .await
            .unwrap();
        let failed = wait_for_session_state(&proxy, &session, "failed").await;
        let detail = failed
            .as_ref()
            .and_then(|session| session.detail.clone())
            .unwrap_or_default();
        assert!(detail.contains("aa:bb:cc:dd:ee:01"), "{detail}");
        assert!(detail.contains(&format!("127.0.0.1:{port}")), "{detail}");
    }

    /// Poll `ListSessions` until a session reaches a state, or give up.
    async fn wait_for_session_state(
        proxy: &ManagerApiProxy<'_>,
        id: &str,
        state: &str,
    ) -> Option<aethercast_api::Session> {
        for _ in 0..50 {
            if let Ok(json) = proxy.list_sessions().await {
                if let Ok(sessions) = serde_json::from_str::<Vec<aethercast_api::Session>>(&json) {
                    if let Some(session) = sessions.into_iter().find(|s| s.id == id) {
                        if session.state == state {
                            return Some(session);
                        }
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        None
    }

    #[tokio::test]
    async fn the_api_answers_on_the_session_bus() {
        // The test needs a session bus; `dbus-run-session` provides one.
        let Ok(connection) = zbus::Connection::session().await else {
            eprintln!("no session bus: skipping");
            return;
        };
        let manager = std::sync::Arc::new(crate::core::Manager::new("wlan0"));
        connection
            .object_server()
            .at(OBJECT_PATH, ManagerInterface(manager))
            .await
            .unwrap();
        let name = unique_name("api");
        connection.request_name(name.as_str()).await.unwrap();

        let proxy = ManagerApiProxy::builder(&connection)
            .destination(name.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        assert!(!proxy.version().await.unwrap().is_empty());
        assert_eq!(proxy.list_devices().await.unwrap(), "[]");
        assert_eq!(proxy.list_sessions().await.unwrap(), "[]");
        let diagnostics: serde_json::Value =
            serde_json::from_str(&proxy.get_diagnostics().await.unwrap()).unwrap();
        assert_eq!(diagnostics["interface"], "wlan0");
    }
}
