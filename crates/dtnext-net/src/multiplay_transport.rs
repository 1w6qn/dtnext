use std::borrow::Borrow;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{tcp::OwnedWriteHalf, TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinSet;
use tokio::time;

use crate::autochess::codec::Writer;
use crate::frame::{Frame, RoomReader};

pub(super) const MAX_CLIENTS: usize = 512;
const MAX_FRAME: usize = 256 * 1024;
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) async fn listen<F>(
    listener: TcpListener,
    protocol: &'static str,
    mut connection: impl FnMut(TcpStream, SocketAddr) -> F,
    background: impl Future<Output = io::Result<()>>,
) -> io::Result<()>
where
    F: Future<Output = io::Result<()>> + Send + 'static,
{
    let clients = Arc::new(Semaphore::new(MAX_CLIENTS));
    let mut tasks = JoinSet::new();
    tokio::pin!(background);
    loop {
        tokio::select! {
            accepted = crate::accept(&listener) => {
                let (socket, peer) = accepted?;
                let Ok(permit) = Arc::clone(&clients).try_acquire_owned() else { continue };
                let session = connection(socket, peer);
                tasks.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = session.await {
                        tracing::debug!(%peer, %error, "{protocol} connection closed");
                    }
                });
            }
            result = &mut background => return result,
            _ = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

pub(super) async fn run_ticks(mut tick: impl FnMut(&mut JoinSet<()>)) -> io::Result<()> {
    let mut commits = JoinSet::new();
    let mut interval = time::interval(Duration::from_millis(100));
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        tick(&mut commits);
    }
}

pub(super) fn available<T: 'static>(commits: &mut JoinSet<T>, limit: usize) -> usize {
    while commits.try_join_next().is_some() {}
    limit.saturating_sub(commits.len())
}

// 单发直接转移所有权。广播和锁步历史共用一次编码的正文。
pub(super) enum Packet {
    Direct(Frame),
    Shared(Arc<Frame>),
}

impl From<Frame> for Packet {
    fn from(frame: Frame) -> Self {
        Self::Direct(frame)
    }
}

impl From<Arc<Frame>> for Packet {
    fn from(frame: Arc<Frame>) -> Self {
        Self::Shared(frame)
    }
}

impl Borrow<Frame> for Packet {
    fn borrow(&self) -> &Frame {
        match self {
            Self::Direct(frame) => frame,
            Self::Shared(frame) => frame,
        }
    }
}

// 空历史也要发送长度为零的列表，客户端据此结束追帧。
pub(super) fn send_history(
    id: u32,
    history: &[Arc<Frame>],
    start: usize,
    limit: usize,
    mut send: impl FnMut(Frame) -> io::Result<()>,
) -> io::Result<()> {
    let mut emit = |batch: &[Arc<Frame>], bytes| {
        let mut writer = Writer::with_capacity(bytes);
        writer.write_list2(batch, |writer, frame| {
            writer.write_bytes(&frame.body);
            Ok(())
        })?;
        send(writer.into_frame(id))
    };
    let frames = history.get(start..).unwrap_or_default();
    let mut bytes = 2;
    let mut first = 0;
    for (index, frame) in frames.iter().enumerate() {
        if bytes + frame.body.len() > limit && index > first {
            emit(&frames[first..index], bytes)?;
            first = index;
            bytes = 2;
        }
        bytes += frame.body.len();
    }
    emit(&frames[first..], bytes)
}

pub(super) async fn write_queue<T, B: Borrow<Frame>>(
    mut writer: OwnedWriteHalf,
    mut receive: mpsc::Receiver<T>,
    encode: impl Fn(T) -> io::Result<B>,
    timeout_error: fn(time::error::Elapsed) -> io::Error,
) -> io::Result<()> {
    while let Some(message) = receive.recv().await {
        let frame = encode(message)?;
        let frame: &Frame = frame.borrow();
        time::timeout(WRITE_TIMEOUT, frame.write_to(&mut writer))
            .await
            .map_err(timeout_error)??;
    }
    Ok(())
}

pub(super) struct Replies {
    handshake: Option<mpsc::Sender<Packet>>,
    sender: mpsc::WeakSender<Packet>,
}

impl Replies {
    pub(super) fn sender(&self) -> Option<mpsc::Sender<Packet>> {
        self.sender.upgrade()
    }

    pub(super) fn joined(&mut self) {
        // 入场后只有席位长期持有发送端。重连换席时，旧连接发完队尾即可退出。
        self.handshake = None;
    }
}

pub(super) async fn serve<F>(
    stream: TcpStream,
    read: impl FnOnce(RoomReader, Replies) -> F,
) -> io::Result<()>
where
    F: Future<Output = io::Result<()>>,
{
    stream.set_nodelay(true)?;
    let (reader, writer) = stream.into_split();
    let reader = RoomReader::new(reader, MAX_FRAME);
    let (send, receive) = mpsc::channel(96);
    let read = read(reader, Replies { sender: send.downgrade(), handshake: Some(send) });
    let write = write_queue(writer, receive, Ok, io::Error::from);
    tokio::pin!(write);
    tokio::select! {
        result = &mut write => result,
        result = read => {
            result?;
            // 正常 EOF 或拒绝入场时保留最后的回包，但不无限等待大厅处理断开。
            time::timeout(WRITE_TIMEOUT, write).await?
        }
    }
}
