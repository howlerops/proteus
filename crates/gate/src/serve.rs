//! Takes connections. Strangers open them, and each one costs a file handle and some memory, so none may
//! stand still for long and there is a most.

use std::{
    future::Future,
    io,
    net::SocketAddr,
    pin::{Pin, pin},
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use axum::{Router, body::Body, extract::ConnectInfo};
use hyper::{Request, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    signal::unix::{SignalKind, signal},
    sync::{Semaphore, watch},
    time::{Instant, Sleep, sleep},
};
use tower::ServiceExt;

use crate::log;

/// From the end of one answer, or the start, until the whole head of the next request is here. A front server
/// keeps connections open to use them again, and should be the one that lets go first.
const QUIET: Duration = Duration::from_secs(120);
/// How long an answer may wait for a visitor who takes none of it. The system only says that some was taken
/// once a good part of what it holds has gone, so it may not hold much, or a slow visitor looks like a stuck one.
const TAKEN: Duration = Duration::from_secs(120);
const HELD: usize = 256 * 1024;
/// What's under way when the gate is told to stop may take this long. Anyone can have something under way.
const LAST: Duration = Duration::from_secs(5);

/// How many connections fit. Each can need a second file, for what it asks for, and the gate needs some itself.
fn most() -> usize {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let now = getrlimit(Resource::Nofile);
    // The usual limit is from a time when programs couldn't handle more. macOS refuses more than this one.
    let want = now.maximum.unwrap_or(u64::MAX).min(if cfg!(target_os = "macos") { 10_240 } else { 65_536 });
    if now.current.is_some_and(|c| c < want) {
        let _ = setrlimit(Resource::Nofile, Rlimit { current: Some(want), maximum: now.maximum });
    }
    (getrlimit(Resource::Nofile).current.unwrap_or(65_536).saturating_sub(512) / 2).clamp(32, 16_384) as usize
}

pub async fn run(l: TcpListener, app: Router) {
    let most = most();
    let places = Arc::new(Semaphore::new(most));
    let (stop, stopping) = watch::channel(());
    let mut told = signal(SignalKind::terminate()).expect("the system has signals");
    let mut end = pin!(async {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = told.recv() => {} }
    });
    loop {
        if places.available_permits() == 0 {
            log::limited("new visitors have to wait", &format!("all {most} connections are in use"));
        }
        let next = async {
            let place = places.clone().acquire_owned().await.expect("never closed");
            (l.accept().await, place)
        };
        let (got, place) = tokio::select! { x = next => x, () = &mut end => break };
        let (stream, from) = match got {
            Ok(x) => x,
            // One that left again says nothing about the next.
            Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset) => continue,
            Err(e) => {
                log::limited("taking a connection failed", &e.to_string());
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let (app, mut stopping) = (app.clone(), stopping.clone());
        tokio::spawn(async move {
            let _place = place;
            let _ = stream.set_nodelay(true);
            let _ = rustix::net::sockopt::set_socket_send_buffer_size(&stream, HELD);
            let answer = service_fn(move |req: Request<Incoming>| {
                let mut req = req.map(Body::new);
                req.extensions_mut().insert(ConnectInfo::<SocketAddr>(from));
                app.clone().oneshot(req)
            });
            let one = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(QUIET)
                .max_buf_size(64 * 1024)
                .serve_connection(TokioIo::new(Patient { stream, wait: Box::pin(sleep(TAKEN)), waiting: false }), answer);
            let mut one = pin!(one);
            // Whatever goes wrong here is the visitor's side hanging up.
            tokio::select! {
                _ = one.as_mut() => return,
                _ = stopping.changed() => one.as_mut().graceful_shutdown(),
            }
            let _ = one.await;
        });
    }
    drop(l);
    let _ = stop.send(());
    let _ = tokio::time::timeout(LAST, places.acquire_many(most as u32)).await;
}

/// A connection that ends when the other side has taken nothing for too long.
struct Patient {
    stream: TcpStream,
    wait: Pin<Box<Sleep>>,
    waiting: bool,
}
impl Patient {
    fn timed<T>(&mut self, cx: &mut Context<'_>, got: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if got.is_ready() {
            self.waiting = false;
            return got;
        }
        if !self.waiting {
            self.waiting = true;
            self.wait.as_mut().reset(Instant::now() + TAKEN);
        }
        self.wait.as_mut().poll(cx).map(|()| Err(io::ErrorKind::TimedOut.into()))
    }
}
impl AsyncRead for Patient {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl AsyncWrite for Patient {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let got = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.timed(cx, got)
    }
    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let got = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.timed(cx, got)
    }
    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
