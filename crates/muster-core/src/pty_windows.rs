//! A viewer's connection to a session host. The host sends plain terminal output; what
//! goes to it is framed, since it carries sizes besides input.

use std::io::{self, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedReadHalf;
use tokio::sync::{mpsc, oneshot, Mutex};

use crate::winhost::{FRAME_INPUT, FRAME_RESIZE};

type Frame = (Vec<u8>, Option<oneshot::Sender<()>>);

pub struct Pty {
    output: Mutex<OwnedReadHalf>,
    frames: mpsc::UnboundedSender<Frame>,
}

/// Ends the connection.
pub struct ClientHandle(TcpStream);

impl ClientHandle {
    pub fn start_kill(&mut self) -> io::Result<()> {
        self.0.shutdown(Shutdown::Both)
    }

    /// There is no client process.
    pub fn id(&self) -> Option<u32> {
        None
    }
}

fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(data.len() + 5);
    f.push(kind);
    f.extend_from_slice(&(data.len() as u32).to_be_bytes());
    f.extend_from_slice(data);
    f
}

impl Pty {
    pub(crate) fn connect(port: u16, request: &str) -> io::Result<(Pty, ClientHandle)> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
        s.set_nodelay(true)?;
        s.write_all(request.as_bytes())?;
        let handle = ClientHandle(s.try_clone()?);
        s.set_nonblocking(true)?;
        let (output, mut input) = tokio::net::TcpStream::from_std(s)?.into_split();
        let (frames, mut rx) = mpsc::unbounded_channel::<Frame>();
        tokio::spawn(async move {
            while let Some((data, done)) = rx.recv().await {
                if input.write_all(&data).await.is_err() {
                    return;
                }
                if let Some(done) = done {
                    let _ = done.send(());
                }
            }
        });
        Ok((Pty { output: Mutex::new(output), frames }, handle))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let [a, b] = cols.to_be_bytes();
        let [c, d] = rows.to_be_bytes();
        self.frames.send((frame(FRAME_RESIZE, &[a, b, c, d]), None)).map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    /// Reads available output. `Ok(0)` means the host closed the connection.
    pub async fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        self.output.lock().await.read(buf).await
    }

    pub async fn write_all(&self, data: &[u8]) -> io::Result<()> {
        let (tx, rx) = oneshot::channel();
        let gone = || io::Error::from(io::ErrorKind::BrokenPipe);
        self.frames.send((frame(FRAME_INPUT, data), Some(tx))).map_err(|_| gone())?;
        rx.await.map_err(|_| gone())
    }
}
