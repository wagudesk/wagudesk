// Vendored from Westixy/nixontab core/relay/src/wisp.rs (669d2a2): the WISP relay
// of nixontab, same author. Keep in step by hand.

//! WISP v1 server: the VM's TCP connections, multiplexed over one WebSocket.
//! unkernel's network device (a `wisp` backend on "ws://…/wisp/") runs a TCP/IP
//! stack in the browser and hands each guest connection to us as a stream.
//!
//! Frame: `u8 type | u32 stream id (LE) | payload`
//!   0x01 CONNECT  `u8 stream type (1 = TCP) | u16 port (LE) | hostname`
//!   0x02 DATA     bytes
//!   0x03 CONTINUE `u32 buffer remaining (LE)` (flow control, server → client)
//!   0x04 CLOSE    `u8 reason`

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use bytes::{BufMut, Bytes, BytesMut};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::policy::Egress;

/// A boxed future, for an internal service's connection.
pub type Serving = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// Hosts served by the relay itself, never by a socket: a distribution's
/// in-guest endpoints (Mowgli's `llm.internal`, which adds the user's key).
/// `route` sees every CONNECT before the egress policy.
pub trait Internal: Send + Sync {
    /// None: not ours (the Internet, under the egress policy). Some(None): ours,
    /// refused (blocked). Some(Some(serve)): ours, served over an in-memory pipe.
    fn route(&self, host: &str, port: u16) -> Option<Option<Box<dyn FnOnce(tokio::io::DuplexStream) -> Serving + Send>>>;
}

/// What this WISP connection may reach: the Internet under `egress`, and
/// the internal hosts, if any.
#[derive(Clone)]
pub struct Session {
    pub egress: Arc<Egress>,
    pub internal: Option<Arc<dyn Internal>>,
}

const CONNECT: u8 = 0x01;
const DATA: u8 = 0x02;
const CONTINUE: u8 = 0x03;
const CLOSE: u8 = 0x04;

const TCP: u8 = 0x01;

// Close reasons.
const VOLUNTARY: u8 = 0x02;
const NETWORK_ERROR: u8 = 0x03;
const INVALID: u8 = 0x41;
const UNREACHABLE: u8 = 0x42;
const TIMEOUT: u8 = 0x43;
const REFUSED: u8 = 0x44;
const BLOCKED: u8 = 0x48;
const THROTTLED: u8 = 0x49;

/// Packets the client may send per stream before waiting for a CONTINUE.
/// A client that sends more (ignores flow control) has the stream closed.
const BUFFER: u32 = 128;
const MAX_STREAMS: usize = 128;
/// Frames waiting for the WebSocket: past this, the remotes wait (backpressure
/// on a client that does not read), instead of the server's memory growing.
const OUT_QUEUE: usize = 256;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A stream with no traffic either way for this long is closed (an idle SSH
/// session without keepalives too: `ServerAliveInterval` keeps one open).
const IDLE: Duration = Duration::from_secs(30 * 60);
const IDLE_CHECK: Duration = Duration::from_secs(30);

fn frame(kind: u8, stream: u32, payload: &[u8]) -> Message {
    let mut b = BytesMut::with_capacity(5 + payload.len());
    b.put_u8(kind);
    b.put_u32_le(stream);
    b.put_slice(payload);
    Message::Binary(b.freeze())
}

fn close(stream: u32, reason: u8) -> Message {
    frame(CLOSE, stream, &[reason])
}

pub async fn serve(socket: WebSocket, session: Session) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Message>(OUT_QUEUE);

    // Single writer to the WebSocket.
    let writer = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if ws_tx.send(msg).await.is_err() {
                break;
            }
        }
    });

    let _ = out_tx.send(frame(CONTINUE, 0, &BUFFER.to_le_bytes())).await;
    let mut streams: HashMap<u32, mpsc::Sender<Bytes>> = HashMap::new();

    while let Some(Ok(msg)) = ws_rx.next().await {
        let Message::Binary(buf) = msg else { continue };
        if buf.len() < 5 {
            continue;
        }
        let kind = buf[0];
        let stream = u32::from_le_bytes([buf[1], buf[2], buf[3], buf[4]]);
        let payload = buf.slice(5..);
        match kind {
            CONNECT => {
                if streams.len() >= MAX_STREAMS {
                    let _ = out_tx.send(close(stream, THROTTLED)).await;
                    continue;
                }
                if payload.len() < 3 || payload[0] != TCP {
                    let _ = out_tx.send(close(stream, INVALID)).await; // UDP: DNS goes over DoH
                    continue;
                }
                let port = u16::from_le_bytes([payload[1], payload[2]]);
                let host = String::from_utf8_lossy(&payload[3..]).into_owned();
                let (data_tx, data_rx) = mpsc::channel(2 * BUFFER as usize);
                streams.insert(stream, data_tx);
                tokio::spawn(run_stream(stream, host, port, data_rx, out_tx.clone(), session.clone()));
            }
            DATA => {
                if let Some(tx) = streams.get(&stream) {
                    match tx.try_send(payload) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(_)) => {
                            // Past its window: the client ignores flow control.
                            streams.remove(&stream);
                            let _ = out_tx.send(close(stream, THROTTLED)).await;
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => {
                            streams.remove(&stream);
                        }
                    }
                }
            }
            CLOSE => {
                streams.remove(&stream); // dropping the sender ends the stream
            }
            _ => {}
        }
        streams.retain(|_, tx| !tx.is_closed());
    }
    drop(streams);
    drop(out_tx);
    let _ = writer.await;
}

async fn run_stream(
    stream: u32,
    host: String,
    port: u16,
    data_rx: mpsc::Receiver<Bytes>,
    out: mpsc::Sender<Message>,
    session: Session,
) {
    // A distribution's internal hosts: served here, over an in-memory pipe, never a socket.
    if let Some(route) = session.internal.as_ref().and_then(|i| i.route(&host, port)) {
        match route {
            Some(serve) => {
                let (ours, theirs) = tokio::io::duplex(64 * 1024);
                tokio::spawn(serve(theirs));
                pump(stream, ours, data_rx, out).await;
            }
            None => {
                let _ = out.send(close(stream, BLOCKED)).await;
            }
        }
        return;
    }
    let egress = &session.egress;
    if !egress.port_allowed(port) {
        tracing::info!(stream, %host, port, "wisp: blocked port");
        let _ = out.send(close(stream, BLOCKED)).await;
        return;
    }
    // Resolve, then check every address: a public name may point inside.
    let addrs: Vec<_> = match tokio::net::lookup_host((host.as_str(), port)).await {
        Ok(a) => a.collect(),
        Err(_) => {
            let _ = out.send(close(stream, UNREACHABLE)).await;
            return;
        }
    };
    let allowed: Vec<_> = addrs.into_iter().filter(|a| egress.addr_allowed(a.ip())).collect();
    if allowed.is_empty() {
        tracing::info!(stream, %host, port, "wisp: blocked destination");
        let _ = out.send(close(stream, BLOCKED)).await;
        return;
    }
    let tcp = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&allowed[..])).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            let _ = out.send(close(stream, REFUSED)).await;
            return;
        }
        Ok(Err(_)) => {
            let _ = out.send(close(stream, UNREACHABLE)).await;
            return;
        }
        Err(_) => {
            let _ = out.send(close(stream, TIMEOUT)).await;
            return;
        }
    };
    let _ = tcp.set_nodelay(true);
    tracing::debug!(stream, %host, port, "wisp: connected");
    pump(stream, tcp, data_rx, out).await;
}

/// Relay a connected stream and the client's WISP stream, both ways.
async fn pump<S>(stream: u32, io: S, mut data_rx: mpsc::Receiver<Bytes>, out: mpsc::Sender<Message>)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (mut rd, mut wr) = tokio::io::split(io);
    // Last traffic either way (ms since `start`): a stream idle past IDLE is closed.
    let start = tokio::time::Instant::now();
    let active = Arc::new(AtomicU64::new(0));
    let touch = move |a: &AtomicU64| a.store(start.elapsed().as_millis() as u64, Ordering::Relaxed);

    // remote → client
    let out_rd = out.clone();
    let active_rd = active.clone();
    let mut reader = tokio::spawn(async move {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) => return VOLUNTARY,
                Ok(n) => {
                    touch(&active_rd);
                    if out_rd.send(frame(DATA, stream, &buf[..n])).await.is_err() {
                        return VOLUNTARY;
                    }
                }
                Err(_) => return NETWORK_ERROR,
            }
        }
    });

    // client → remote (with flow control), until either side closes
    let mut since_continue = 0u32;
    loop {
        tokio::select! {
            data = data_rx.recv() => match data {
                Some(bytes) => {
                    touch(&active);
                    if wr.write_all(&bytes).await.is_err() {
                        reader.abort();
                        let _ = out.send(close(stream, NETWORK_ERROR)).await;
                        return;
                    }
                    since_continue += 1;
                    if since_continue >= BUFFER / 2 {
                        since_continue = 0;
                        let _ = out.send(frame(CONTINUE, stream, &BUFFER.to_le_bytes())).await;
                    }
                }
                None => {
                    // The client closed the stream: tear down, nothing to report.
                    reader.abort();
                    let _ = wr.shutdown().await;
                    return;
                }
            },
            done = &mut reader => {
                // The remote closed (or failed): tell the client.
                let _ = wr.shutdown().await;
                let _ = out.send(close(stream, done.unwrap_or(NETWORK_ERROR))).await;
                return;
            }
            _ = tokio::time::sleep(IDLE_CHECK) => {
                let idle = start.elapsed().saturating_sub(Duration::from_millis(active.load(Ordering::Relaxed)));
                if idle >= IDLE {
                    tracing::debug!(stream, "wisp: idle, closed");
                    reader.abort();
                    let _ = wr.shutdown().await;
                    let _ = out.send(close(stream, TIMEOUT)).await;
                    return;
                }
            }
        }
    }
}
