use crate::subscription::{ClientId, Hub, Registration};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hwax_protocol::{ClientMessage, ErrorCode, ServerMessage, CLOSE_ACCESS_DISABLED, DIAGNOSTICS_QUERY, UI_CLIENT_QUERY, WS_PATH};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tracing::{debug, info, warn};

const MAX_CLIENTS: usize = 64;
const MAX_MESSAGE: usize = 64 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Real clients (UI, Stream Deck) send a request right after connecting; silent ones are dropped so they cannot hold the
/// MAX_CLIENTS slots. Pings do not count.
const FIRST_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn serve(addr: SocketAddr, hub: Arc<Hub>) -> anyhow::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    info!("WebSocket server listening on ws://{addr}{WS_PATH}");
    let active = Arc::new(AtomicUsize::new(0));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                warn!(error = %e, "accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        if active.load(Ordering::Relaxed) >= MAX_CLIENTS {
            warn!(%peer, "too many clients, connection refused");
            continue;
        }
        active.fetch_add(1, Ordering::Relaxed);
        let (hub, active) = (hub.clone(), active.clone());
        tokio::spawn(async move {
            if let Err(e) = handle(stream, peer, &hub).await {
                debug!(%peer, error = %e, "connection closed with error");
            }
            active.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn reject(code: StatusCode, msg: &str) -> ErrorResponse {
    let mut r = ErrorResponse::new(Some(msg.to_string()));
    *r.status_mut() = code;
    r
}

/// Browsers always send Origin: only local pages may connect (blocks cross-site WebSocket hijacking).
fn origin_allowed(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")) else {
        return false;
    };
    let (host, port) = match rest.strip_prefix("[::1]") {
        Some(p) => ("[::1]", p),
        None => rest.split_at(rest.find(':').unwrap_or(rest.len())),
    };
    let port_ok = port.is_empty()
        || port.strip_prefix(':').is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    matches!(host, "localhost" | "127.0.0.1" | "[::1]") && port_ok
}

fn check_handshake(req: &Request, resp: Response) -> Result<Response, ErrorResponse> {
    if req.uri().path() != WS_PATH {
        return Err(reject(StatusCode::NOT_FOUND, "not found"));
    }
    if let Some(o) = req.headers().get("origin") {
        if !origin_allowed(o.to_str().unwrap_or("")) {
            return Err(reject(StatusCode::FORBIDDEN, "origin not allowed"));
        }
    }
    Ok(resp)
}

fn has_query(req: &Request, pair: &str) -> bool {
    req.uri().query().is_some_and(|q| q.split('&').any(|kv| kv == pair))
}

fn handle_text(hub: &Hub, id: ClientId, ui: bool, text: &str) -> Option<ServerMessage> {
    match serde_json::from_str::<ClientMessage>(text) {
        Ok(ClientMessage::SensorsList) => Some(hub.sensors_list()),
        Ok(ClientMessage::SensorsRefresh) if !ui => Some(ServerMessage::Error {
            code: ErrorCode::Forbidden,
            message: "Hardware refresh can only be requested from the HWAX UI".into(),
        }),
        Ok(ClientMessage::SensorsRefresh) => {
            hub.request_refresh();
            None
        }
        Ok(ClientMessage::Subscribe { interval_ms, sensors }) => hub.subscribe(id, sensors, interval_ms),
        Ok(ClientMessage::SettingsGet) => Some(ServerMessage::Settings(hub.settings())),
        // Not a security boundary (any local process can claim to be the UI): keeps external tools from flipping settings by accident.
        Ok(ClientMessage::SettingsSet { .. }) if !ui => {
            Some(ServerMessage::Error { code: ErrorCode::Forbidden, message: "Settings can only be changed from the HWAX UI".into() })
        }
        Ok(ClientMessage::SettingsSet { external_access, pawnio_enabled }) => {
            hub.set_settings(external_access, pawnio_enabled);
            None
        }
        Err(e) => Some(ServerMessage::Error { code: ErrorCode::InvalidRequest, message: format!("Invalid request: {e}") }),
    }
}

/// Tells a client that external access is disabled and closes. Reads until the client closes too: dropping a socket
/// with unread data resets the connection on Windows, and the client would lose the close code.
async fn dismiss(
    sink: &mut SplitSink<WebSocketStream<TcpStream>, Message>,
    source: &mut SplitStream<WebSocketStream<TcpStream>>,
    hub: &Hub,
) -> anyhow::Result<()> {
    let bye = async {
        sink.send(Message::text(serde_json::to_string(&hub.access_disabled_message())?)).await?;
        let frame = CloseFrame { code: CloseCode::from(CLOSE_ACCESS_DISABLED), reason: "external access disabled".into() };
        sink.send(Message::Close(Some(frame))).await?;
        while let Some(Ok(_)) = source.next().await {}
        anyhow::Ok(())
    };
    // A stalled client does not get to hold the connection open.
    tokio::time::timeout(Duration::from_secs(1), bye).await.unwrap_or(Ok(()))
}

async fn handle(stream: TcpStream, peer: SocketAddr, hub: &Hub) -> anyhow::Result<()> {
    stream.set_nodelay(true)?;
    let cfg = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
    let mut ui = false;
    let mut diagnostics = false;
    let callback = |req: &Request, resp: Response| {
        // Browser pages (any Origin) never get UI rights: no settings changes, no bypass of external access.
        ui = has_query(req, UI_CLIENT_QUERY) && req.headers().get("origin").is_none();
        diagnostics = ui && has_query(req, DIAGNOSTICS_QUERY);
        check_handshake(req, resp)
    };
    let ws = tokio::time::timeout(HANDSHAKE_TIMEOUT, tokio_tungstenite::accept_hdr_async_with_config(stream, callback, Some(cfg)))
        .await??;
    let (mut sink, mut source) = ws.split();
    if !ui && !hub.settings().external_access {
        debug!(%peer, "external client refused: access disabled");
        return dismiss(&mut sink, &mut source, hub).await;
    }
    let Registration { id, tx, mut rx, kicked, catalog_changed } = hub.register(ui, diagnostics);
    info!(client = id, %peer, ui, "client connected");
    tx.send(hub.status_message()).await?;
    if diagnostics {
        tx.send(hub.diagnostics_message()).await?;
    }

    let writer = async {
        loop {
            // Queue first: a list still waiting there is older than the one a change sends.
            let batch = tokio::select! {
                biased;
                m = rx.recv() => match m {
                    Some(m) => vec![m],
                    None => break,
                },
                () = catalog_changed.notified() => hub.catalog_update(id),
            };
            for m in batch {
                sink.send(Message::text(serde_json::to_string(&m)?)).await?;
            }
        }
        anyhow::Ok(())
    };
    let reader = async {
        let deadline = tokio::time::Instant::now() + FIRST_REQUEST_TIMEOUT;
        let mut greeted = false;
        loop {
            let next = source.next();
            let msg = if greeted {
                next.await
            } else if let Ok(m) = tokio::time::timeout_at(deadline, next).await {
                m
            } else {
                debug!(client = id, "no request within the deadline, closing");
                break;
            };
            let Some(msg) = msg else { break };
            let reply = match msg? {
                Message::Text(t) => {
                    greeted = true;
                    handle_text(hub, id, ui, t.as_str())
                }
                Message::Binary(_) => Some(ServerMessage::Error {
                    code: ErrorCode::InvalidRequest,
                    message: "Binary frames are not supported".into(),
                }),
                Message::Close(_) => break,
                _ => None,
            };
            if let Some(r) = reply {
                tx.send(r).await?;
            }
        }
        anyhow::Ok(())
    };
    let (res, kick) = tokio::select! {
        r = writer => (r, false),
        r = reader => (r, false),
        () = kicked.notified() => (Ok(()), true),
    };
    hub.unregister(id);
    if kick {
        let _ = dismiss(&mut sink, &mut source, hub).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), sink.close()).await;
    info!(client = id, "client disconnected");
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwax_protocol::{DaemonSettings, KernelStatus, SensorCategory, SensorDescriptor, SensorUnit};
    use std::time::Instant;

    /// Switching external access off must cut off a connected client even if it never drains its queue.
    #[tokio::test]
    async fn disabling_external_access_kicks_a_stalled_client_but_not_the_ui() {
        crate::settings::disable_save();
        let hub = Arc::new(Hub::new(Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, DaemonSettings::default()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let connect = |query: &'static str| {
            let (hub, listener) = (hub.clone(), &listener);
            async move {
                let (client, server) = tokio::join!(TcpStream::connect(addr), listener.accept());
                let (stream, peer) = server.unwrap();
                let conn = tokio::spawn(async move { handle(stream, peer, &hub).await });
                let url = format!("ws://{addr}{WS_PATH}{query}");
                (tokio_tungstenite::client_async(url, client.unwrap()).await.unwrap().0, conn)
            }
        };
        let (mut plugin, plugin_conn) = connect("").await;
        let (mut ui, ui_conn) = connect("?client=ui").await;
        // Both are past the handshake once the first status arrives.
        plugin.next().await.unwrap().unwrap();
        ui.next().await.unwrap().unwrap();

        // Single-threaded runtime: the connection tasks cannot drain anything between these two calls.
        while hub.fill_queues() {}
        hub.set_settings(Some(false), None);

        let mut disabled = false;
        let until_close = async {
            loop {
                match plugin.next().await.unwrap().unwrap() {
                    Message::Text(t) => disabled |= t.as_str().contains("ACCESS_DISABLED"),
                    Message::Close(c) => break c.unwrap(),
                    _ => {}
                }
            }
        };
        let close = tokio::time::timeout(Duration::from_secs(3), until_close).await.expect("client not disconnected");
        assert!(disabled);
        assert_eq!(u16::from(close.code), CLOSE_ACCESS_DISABLED);
        tokio::time::timeout(Duration::from_secs(3), plugin_conn).await.unwrap().unwrap().unwrap();
        assert!(!ui_conn.is_finished());
    }

    /// A client whose queue is full when the hardware changes must still get the new list once it drains.
    #[tokio::test]
    async fn a_stalled_client_gets_the_new_sensor_list_once_it_drains() {
        let hub = Arc::new(Hub::new(Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, DaemonSettings::default()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, server) = tokio::join!(TcpStream::connect(addr), listener.accept());
        let (stream, peer) = server.unwrap();
        let served = hub.clone();
        tokio::spawn(async move { handle(stream, peer, &served).await });
        let mut client = tokio_tungstenite::client_async(format!("ws://{addr}{WS_PATH}"), client.unwrap()).await.unwrap().0;
        client.next().await.unwrap().unwrap();

        // Single-threaded runtime: the connection task cannot drain anything between these two calls.
        while hub.fill_queues() {}
        let added = SensorDescriptor {
            id: "new.0.x".into(),
            device: "d".into(),
            name: "x".into(),
            category: SensorCategory::Cpu,
            unit: SensorUnit::Percent,
            min_expected: 0.0,
            max_expected: 100.0,
        };
        hub.set_catalog(vec![added], Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, Vec::new());

        let until_list = async {
            while !client.next().await.unwrap().unwrap().to_text().unwrap().contains("new.0.x") {}
        };
        tokio::time::timeout(Duration::from_secs(3), until_list).await.expect("new sensor list lost");
    }

    /// A client that sends its requests on open (the plugin does) must still learn why it is being disconnected:
    /// dropping the socket with that request unread resets the connection, which discards the close frame.
    #[tokio::test]
    async fn refused_client_that_already_sent_a_request_still_gets_the_close_code() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let settings = DaemonSettings { external_access: false, ..Default::default() };
        let hub = Arc::new(Hub::new(Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, settings));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, server) = tokio::join!(TcpStream::connect(addr), listener.accept());
        let (mut client, (stream, peer)) = (client.unwrap(), server.unwrap());
        let conn = tokio::spawn(async move { handle(stream, peer, &hub).await });
        // Raw socket: nothing is read into user space before the request goes out.
        let upgrade = format!(
            "GET {WS_PATH} HTTP/1.1\r\nHost: {addr}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        client.write_all(upgrade.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        // Masked (zero key) text frame.
        let request = br#"{"op":"sensors.list"}"#;
        let mut frame = vec![0x81, 0x80 | request.len() as u8, 0, 0, 0, 0];
        frame.extend_from_slice(request);
        client.write_all(&frame).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;

        let mut received = Vec::new();
        client.read_to_end(&mut received).await.expect("connection reset");
        assert!(received.windows(2).any(|w| w == CLOSE_ACCESS_DISABLED.to_be_bytes()), "no close code");
        drop(client);
        tokio::time::timeout(Duration::from_secs(3), conn).await.unwrap().unwrap().unwrap();
    }

    #[test]
    fn origin_policy() {
        for ok in ["http://localhost", "http://localhost:5173", "https://127.0.0.1:8443", "http://[::1]:3000"] {
            assert!(origin_allowed(ok), "{ok}");
        }
        for bad in [
            "null",
            "file://",
            "https://evil.com",
            "http://localhost.evil.com",
            "http://localhost:80@evil.com",
            "http://127.0.0.1.nip.io",
            "http://localhost:",
        ] {
            assert!(!origin_allowed(bad), "{bad}");
        }
    }

    /// Seeded, deterministic: mangled and hostile messages from several clients, with disconnects and time passing.
    #[test]
    fn fuzz_messages_and_client_state() {
        crate::settings::disable_save();
        let ids = ["a.0.x", "a.0.y", "b.0.z"];
        let descriptors = ids
            .iter()
            .map(|id| SensorDescriptor {
                id: id.to_string(),
                device: "d".into(),
                name: id.to_string(),
                category: SensorCategory::Cpu,
                unit: SensorUnit::Percent,
                min_expected: 0.0,
                max_expected: 100.0,
            })
            .collect();
        let hub = Hub::new(descriptors, KernelStatus::Active { driver: "pawnio".into() }, DaemonSettings::default());
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        const TEMPLATES: [&str; 6] = [
            r#"{"op":"sensors.list"}"#,
            r#"{"op":"sensors.refresh"}"#,
            r#"{"op":"subscribe","interval_ms":N,"sensors":S}"#,
            r#"{"op":"subscribe","sensors":S,"extra":{"future":[1,2]}}"#,
            r#"{"op":"settings.get"}"#,
            r#"{"op":"settings.set","external_access":true,"pawnio_enabled":false}"#,
        ];
        const NUMBERS: [&str; 9] = ["0", "1", "250", "1000", "18446744073709551615", "18446744073709551616", "-1", "1e400", "null"];
        const BYTES: &[u8] = b"{}[]\",:0123456789.eE+-\\ aop";
        let mut now = Instant::now();
        let mut clients = Vec::new();
        for round in 0..40_000 {
            if clients.len() < 2 || (clients.len() < 8 && rnd(20) == 0) {
                clients.push((hub.register(rnd(3) == 0, false), rnd(3) == 0));
            } else if rnd(30) == 0 {
                let (c, _) = clients.swap_remove(rnd(clients.len()));
                hub.unregister(c.id);
            }
            let list: Vec<String> = (0..rnd(6))
                .map(|_| if rnd(4) == 0 { format!("\"nope.{}\"", rnd(100)) } else { format!("\"{}\"", ids[rnd(ids.len())]) })
                .collect();
            let mut text = TEMPLATES[rnd(TEMPLATES.len())]
                .replace('N', NUMBERS[rnd(NUMBERS.len())])
                .replace('S', &format!("[{}]", list.join(",")))
                .into_bytes();
            if rnd(2) == 0 {
                for _ in 0..rnd(5) + 1 {
                    let at = rnd(text.len() + 1);
                    match rnd(3) {
                        0 => text.insert(at, BYTES[rnd(BYTES.len())]),
                        1 => text.truncate(at),
                        _ => {
                            if let Some(b) = text.get_mut(at) {
                                *b = BYTES[rnd(BYTES.len())];
                            }
                        }
                    }
                }
            }
            let text = match round % 1000 {
                7 => "[".repeat(MAX_MESSAGE),
                8 => format!(r#"{{"op":"subscribe","sensors":{}"#, r#"{"a":"#.repeat(10_000)),
                9 => format!(r#"{{"op":"subscribe","sensors":[{}"a.0.x"]}}"#, r#""a.0.x","#.repeat(8_000)),
                10 => format!(r#"{{"op":"subscribe","sensors":[{}"a.0.x"]}}"#, (0..5_000).map(|i| format!("\"{i}\",")).collect::<String>()),
                _ => String::from_utf8_lossy(&text).into_owned(),
            };
            let at = rnd(clients.len());
            let (client, ui) = &mut clients[at];
            if let Some(reply) = handle_text(&hub, client.id, *ui, &text) {
                serde_json::to_string(&reply).unwrap();
            }
            while client.rx.try_recv().is_ok() {}
            now += Duration::from_millis(rnd(400) as u64);
            hub.step_and_check(now);
        }
    }

    #[test]
    fn sensors_refresh_ui_only() {
        let hub = Hub::new(Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, DaemonSettings::default());
        let msg = r#"{"op":"sensors.refresh"}"#;

        let err = handle_text(&hub, 1, false, msg);
        assert!(matches!(err, Some(ServerMessage::Error { code: ErrorCode::Forbidden, .. })));
        assert!(!hub.refresh_requested());

        assert_eq!(handle_text(&hub, 2, true, msg), None);
        assert!(hub.refresh_requested());
    }
}
