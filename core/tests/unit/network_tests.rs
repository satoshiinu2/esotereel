use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use esotereel_lib::dirs::Directories;
use esotereel_lib::responces::Response;
use rkyv::{Deserialize, check_archived_root};
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::timeout;

use crate::state::ServerState;

/// A response frame must arrive within this long, otherwise the test
/// treats the server as unresponsive.
const RECV_TIMEOUT: Duration = Duration::from_secs(5);

/// Builds a `ServerState` backed by a fresh temporary directory.
///
/// The directory is returned so the caller can remove it when done.
fn test_server_state(tag: &str) -> (Arc<ServerState>, PathBuf) {
    let working_dir = std::env::temp_dir().join(format!(
        "esotereel-network-test-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&working_dir);
    let dirs = Directories::new(None, Some(working_dir.clone()));
    (Arc::new(ServerState::new(dirs, None)), working_dir)
}

/// Starts the server on an ephemeral port and returns the bound address.
///
/// The address comes from `run()` itself, which reports the port the OS
/// actually assigned.
async fn start_server(state: &Arc<ServerState>) -> String {
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let network = Arc::clone(&state.network);
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let _ = network
            .run(state, "127.0.0.1:0", Some(|ok, addr: &str| {
                if ok {
                    let _ = tx.send(addr.to_string());
                }
            }))
            .await;
    });
    timeout(RECV_TIMEOUT, rx)
        .await
        .expect("server did not start")
        .expect("server did not report an address")
}

async fn connect_client(addr: &str) -> (OwnedWriteHalf, OwnedReadHalf) {
    let stream = TcpStream::connect(addr)
        .await
        .expect("connect to test server");
    let (reader, writer) = stream.into_split();
    (writer, reader)
}

/// Reads one length-prefixed frame from the server.
async fn read_frame(reader: &mut OwnedReadHalf) -> Vec<u8> {
    let mut len_buf = [0u8; 4];
    reader
        .read_exact(&mut len_buf)
        .await
        .expect("reading frame length");
    let len = u32::from_le_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .await
        .expect("reading frame payload");
    buf
}

/// Calls `send` until a frame arrives, then returns it.
///
/// The server only registers a client after `run()` accepts its
/// connection, so a send issued before registration is dropped.
/// Retrying until a frame lands is what makes the test observe the
/// delivery instead of the registration race.
async fn read_frame_after_send(send: impl Fn(), reader: &mut OwnedReadHalf) -> Vec<u8> {
    send();
    for _ in 0..50 {
        match timeout(Duration::from_millis(200), read_frame(reader)).await {
            Ok(frame) => return frame,
            Err(_) => send(),
        }
    }
    panic!("no frame arrived after 50 sends");
}

/// Decodes one frame the way a client does: `check_archived_root`
/// followed by `deserialize`.
fn decode_response(frame: &[u8]) -> Response {
    let archived =
        check_archived_root::<Response>(frame).expect("server frame must decode as a Response");
    archived
        .deserialize(&mut rkyv::Infallible)
        .expect("archived Response must deserialize")
}

/// A response the server sends must arrive on the wire and read back
/// as the same response.
///
/// This pins the `serialize_response` → `send` / `send_to_many` →
/// `check_archived_root` round-trip from issue #34 (RF-011), over a
/// real TCP connection, for both send paths.
#[tokio::test]
async fn sent_response_reads_back_as_the_same_response() {
    let (state, dir) = test_server_state("round-trip");
    let addr = start_server(&state).await;
    let (_writer, mut reader) = connect_client(&addr).await;

    let frame = read_frame_after_send(
        || state.network.send(0, &Response::Test),
        &mut reader,
    )
    .await;
    assert!(matches!(decode_response(&frame), Response::Test));

    let frame = read_frame_after_send(
        || state.network.send_to_many(&[0], &Response::Test),
        &mut reader,
    )
    .await;
    assert!(matches!(decode_response(&frame), Response::Test));

    let _ = std::fs::remove_dir_all(&dir);
}
