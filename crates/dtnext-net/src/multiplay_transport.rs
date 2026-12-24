use crate::autochess::codec::Frame;
use std::future::Future;
use std::io;
use std::time::Duration;
use tokio::net::{tcp::OwnedReadHalf, TcpStream};
use tokio::sync::mpsc;
use tokio::time;

const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct Replies {
    handshake: Option<mpsc::Sender<Frame>>,
    sender: mpsc::WeakSender<Frame>,
}

impl Replies {
    pub(super) fn sender(&self) -> Option<mpsc::Sender<Frame>> {
        self.sender.upgrade()
    }

    pub(super) fn joined(&mut self) {
        // 入场后只有席位长期持有发送端。重连换席时，旧连接发完队尾即可退出。
        self.handshake = None;
    }
}

pub(super) async fn serve<F>(
    stream: TcpStream,
    read: impl FnOnce(OwnedReadHalf, Replies) -> F,
) -> io::Result<()>
where
    F: Future<Output = io::Result<()>>,
{
    stream.set_nodelay(true)?;
    let (reader, mut writer) = stream.into_split();
    let (send, mut receive) = mpsc::channel::<Frame>(96);
    let read = read(reader, Replies { sender: send.downgrade(), handshake: Some(send) });
    let write = async {
        while let Some(frame) = receive.recv().await {
            time::timeout(WRITE_TIMEOUT, frame.write_to(&mut writer)).await??;
        }
        Ok(())
    };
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
