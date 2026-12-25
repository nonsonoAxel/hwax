use hwax_protocol::{ClientMessage, ErrorCode, ServerMessage, DEFAULT_PORT, DIAGNOSTICS_QUERY, UI_CLIENT_QUERY, WS_PATH};
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

pub const BACKOFF_MIN: Duration = Duration::from_millis(500);
pub const BACKOFF_MAX: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(100);

pub fn ws_url() -> String {
    format!("ws://127.0.0.1:{DEFAULT_PORT}{WS_PATH}?{UI_CLIENT_QUERY}&{DIAGNOSTICS_QUERY}")
}

pub enum NetEvent {
    Connected,
    Disconnected { retry_in: Duration, error: String },
    Msg(ServerMessage),
}

/// Background WebSocket client. Exits when the UI drops its `Sender`/`Receiver`.
/// A `()` on the second sender cuts a pending retry wait short (resume from sleep, service just started).
pub fn spawn(wake: crate::shell::Waker) -> (Sender<ClientMessage>, Sender<()>, Receiver<NetEvent>) {
    let (cmd_tx, cmd_rx) = channel();
    let (kick_tx, kick_rx) = channel();
    let (ev_tx, ev_rx) = channel();
    if cfg!(test) {
        // Tests must not reach the service installed on this PC: leave the channels open and silent.
        std::mem::forget((cmd_rx, kick_rx, ev_tx));
        return (cmd_tx, kick_tx, ev_rx);
    }
    thread::Builder::new()
        .name("ws-client".into())
        .spawn(move || run(&wake, &cmd_rx, &kick_rx, &ev_tx))
        .expect("spawn ws-client thread");
    (cmd_tx, kick_tx, ev_rx)
}

/// `Ok(())` = UI gone, stop; `Err` = connection failed/lost, retry.
type Session = Result<(), String>;

fn run(wake: &crate::shell::Waker, cmd_rx: &Receiver<ClientMessage>, kick_rx: &Receiver<()>, ev_tx: &Sender<NetEvent>) {
    let mut backoff = BACKOFF_MIN;
    loop {
        let error = match session(wake, cmd_rx, kick_rx, ev_tx, &mut backoff) {
            Ok(()) => return,
            Err(e) => e,
        };
        if ev_tx.send(NetEvent::Disconnected { retry_in: backoff, error }).is_err() {
            return;
        }
        wake();
        let kicked = match kick_rx.recv_timeout(backoff) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Commands issued while offline are stale: drop them.
        loop {
            match cmd_rx.try_recv() {
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        backoff = if kicked { BACKOFF_MIN } else { (backoff * 2).min(BACKOFF_MAX) };
    }
}

fn send(ws: &mut WebSocket<TcpStream>, m: &ClientMessage) -> Session {
    let json = serde_json::to_string(m).map_err(|e| e.to_string())?;
    ws.send(Message::text(json)).map_err(|e| e.to_string())
}

fn session(
    wake: &crate::shell::Waker,
    cmd_rx: &Receiver<ClientMessage>,
    kick_rx: &Receiver<()>,
    ev_tx: &Sender<NetEvent>,
    backoff: &mut Duration,
) -> Session {
    let addr = SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT));
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| e.to_string())?;
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).map_err(|e| e.to_string())?;
    let (mut ws, _) = tungstenite::client(ws_url(), stream).map_err(|e| e.to_string())?;
    ws.get_ref().set_read_timeout(Some(POLL)).map_err(|e| e.to_string())?;
    *backoff = BACKOFF_MIN;
    // Kicks are for the retry wait; one left from before this connection must not skip the next backoff.
    while kick_rx.try_recv().is_ok() {}
    let emit = |ev: NetEvent| {
        let ok = ev_tx.send(ev).is_ok();
        wake();
        ok
    };
    if !emit(NetEvent::Connected) {
        return Ok(());
    }
    send(&mut ws, &ClientMessage::SensorsList)?;
    send(&mut ws, &ClientMessage::SettingsGet)?;
    loop {
        loop {
            match cmd_rx.try_recv() {
                Ok(m) => send(&mut ws, &m)?,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    return Ok(());
                }
            }
        }
        let msg = match ws.read() {
            Ok(Message::Text(t)) => serde_json::from_str::<ServerMessage>(t.as_str()).unwrap_or_else(|e| {
                ServerMessage::Error { code: ErrorCode::Internal, message: (crate::tr::tr().bad_message)(&e.to_string()) }
            }),
            Ok(Message::Close(_)) => return Err(crate::tr::tr().closed.into()),
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
            Err(e) => return Err(e.to_string()),
        };
        if !emit(NetEvent::Msg(msg)) {
            return Ok(());
        }
    }
}
