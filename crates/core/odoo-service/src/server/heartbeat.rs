//! The cross-process heartbeat of the workers (unit service-server /
//! service-workers integration).
//!
//! Python's `os.fork()` shares the worker's watchdog pipe between the parent
//! and the forked child, so `pipe_ping(self.watchdog_pipe)` in `Worker.
//! _runloop` is visible to `PreforkServer.sleep`'s `select()`. The port
//! re-executes the worker binary instead (no `fork` in Rust), so the
//! heartbeat travels over a loopback TCP connection:
//!
//! - the parent opens an ephemeral listener per spawned worker
//!   ([`listen`]) and hands the address to the child in the environment;
//! - the child connects at startup ([`connect`]) and sends one byte per
//!   watchdog ping ([`Heartbeat::ping`]);
//! - the parent's reader task ([`serve`]) forwards every received byte to the
//!   worker's local [`SignalPipe`], the end `PreforkServer::sleep` already
//!   selects on.
//!
//! A worker that hangs stops pinging — the connection goes idle, exactly like
//! a forked child that stopped writing into the shared pipe, and the parent's
//! watchdog kills it after `watchdog_timeout`.

use std::sync::Arc;

use odoo::prelude::*;
use tokio::io::AsyncReadExt;

use super::{pipe_ping, SignalPipe};

/// The environment variable carrying the parent heartbeat address
/// (`host:port`), read by the re-executed worker.
pub const HEARTBEAT_ENV: &str = "ODOO_WORKER_HEARTBEAT";

/// The environment variable carrying the pid of the spawning server, read by
/// the re-executed worker (`Worker.ppid`: Python sets it to `os.getpid()` of
/// the parent image before `os.fork()`).
pub const PARENT_PID_ENV: &str = "ODOO_WORKER_PPID";

/// The parent side: open the ephemeral listener a spawned worker will connect
/// its heartbeat to. Returns the listener and the address to put in
/// [`HEARTBEAT_ENV`].
pub fn listen() -> OdooResult<(std::net::TcpListener, std::net::SocketAddr)> {
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| OdooError::internal(format!("heartbeat bind: {e}")))?;
    let addr = listener
        .local_addr()
        .map_err(|e| OdooError::internal(format!("heartbeat getsockname: {e}")))?;
    Ok((listener, addr))
}

/// The parent side: serve the heartbeat of one worker — accept its connection
/// and forward every received byte as a ping into ``pipe`` (the watchdog pipe
/// of the worker's [`super::WorkerHandle`]). Spawned by `PreforkServer::
/// worker_spawn`; the task ends when the connection closes (the worker exited
/// or was killed) and takes the listener with it, freeing the port.
pub fn serve(listener: std::net::TcpListener, pipe: Arc<SignalPipe>) {
    tokio::spawn(async move {
        // tokio's from_std requires a non-blocking socket (bind() gives a
        // blocking one)
        if listener.set_nonblocking(true).is_err() {
            // no heartbeat: the parent watchdog will time the worker out
            return;
        }
        let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
            // no reactor: same consequence
            return;
        };
        // one heartbeat connection per worker
        if let Ok((mut connection, _peer)) = listener.accept().await {
            let mut buffer = [0u8; 512];
            loop {
                match connection.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        for _ in 0..count {
                            pipe_ping(&pipe);
                        }
                    }
                }
            }
        }
    });
}

/// The child side: the heartbeat of a re-executed worker.
pub struct Heartbeat {
    stream: tokio::net::TcpStream,
}

impl Heartbeat {
    /// `pipe_ping(self.watchdog_pipe)` for the parent: one byte on the
    /// heartbeat connection. A lost connection stops the pings (the parent's
    /// watchdog then kills the worker, like a stopped forked child would);
    /// a full send buffer drops the ping, like the `BlockingIOError` of
    /// `pipe_ping`.
    pub fn ping(&self) {
        let _ = self.stream.try_write(b".");
    }
}

/// Connect the heartbeat of a re-executed worker: read [`HEARTBEAT_ENV`] and
/// open the connection. `None` when the worker was not spawned by a prefork
/// parent (no variable — the unit tests) or the connection failed.
pub async fn connect() -> Option<Heartbeat> {
    let addr = std::env::var(HEARTBEAT_ENV).ok().filter(|addr| !addr.is_empty())?;
    // consumed once: the variable is not for the worker's own children
    std::env::remove_var(HEARTBEAT_ENV);
    match tokio::net::TcpStream::connect(&addr).await {
        Ok(stream) => Some(Heartbeat { stream }),
        Err(err) => {
            log::warn!("heartbeat connect to {addr} failed, the watchdog of the parent will not see us: {err}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parent/child round trip over a real loopback connection: the bytes
    /// the child pings land as pending pings on the parent's pipe.
    #[tokio::test]
    async fn heartbeat_round_trip_pings_the_parent_pipe() {
        let (listener, addr) = listen().unwrap();
        let pipe = Arc::new(SignalPipe::new());
        serve(listener, Arc::clone(&pipe));
        // the child side: connect and ping three times
        let heartbeat = Heartbeat { stream: tokio::net::TcpStream::connect(addr).await.unwrap() };
        heartbeat.ping();
        heartbeat.ping();
        heartbeat.ping();
        // the parent side: the pings arrive on the pipe
        // the parent side: the pings arrive on the pipe (poll the pending
        // counter — the Notify of the pipe keeps a single permit for the
        // collapsed wakeups, `PreforkServer::sleep` reads the counters too)
        let deadline = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while pending_count(&pipe) < 3 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(deadline.is_ok(), "the heartbeat pings did not reach the pipe");
        assert!(pipe.has_pending());
        assert_eq!(pending_count(&pipe), 3);
    }

    /// The pipe internals are private to `server` and its submodules; the
    /// pending counter is read through the same atomic the pings fill.
    fn pending_count(pipe: &SignalPipe) -> usize {
        std::sync::atomic::AtomicUsize::load(&pipe.pending, std::sync::atomic::Ordering::SeqCst)
    }
}
