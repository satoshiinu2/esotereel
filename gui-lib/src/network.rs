use std::sync::{Arc, RwLock};

use esotereel_lib::network::{MAX_FRAME_SIZE, NetworkHandler};
use esotereel_lib::requests::Request;
use esotereel_lib::responses::Response;
use esotereel_lib::util::result::{EsotereelError, LockExt};
use rkyv::ser::Serializer;
use rkyv::ser::serializers::AllocSerializer;
use rkyv::{AlignedVec, check_archived_root};
use tokio::io::{AsyncReadExt, AsyncWriteExt, split};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::responses::on_responce_recveve;
use crate::state::ClientState;

type ClientSender = mpsc::UnboundedSender<AlignedVec>;

pub struct ClientNetworkHandler {
    tx: RwLock<Option<ClientSender>>,
    /// セッション終了後は送信を止めるための旗。`ClientState` の
    /// セッション状態と同期させる（終了時に false になる）。
    session_active: std::sync::atomic::AtomicBool,
    /// 意図的切断（プロジェクトを閉じる等）。受信ループ終了時に
    /// セッション終了として報告しないための旗
    intentional_disconnect: std::sync::atomic::AtomicBool,
    /// 接続世代。再接続後に旧受信ループの終了処理が
    /// 新セッションを殺さないための識別子
    connection_generation: std::sync::atomic::AtomicU64,
    /// 送信失敗の置き場。GUI のエラー回収（take_async_error）が
    /// ここから取り出して表示する。同じ失敗は重ねない。
    send_errors: RwLock<std::collections::VecDeque<EsotereelError>>,
}

impl NetworkHandler for ClientNetworkHandler {
    type Packet = Request;

    type State = ClientState;
}

impl ClientNetworkHandler {
    pub fn new() -> Self {
        Self {
            tx: RwLock::new(None),
            session_active: std::sync::atomic::AtomicBool::new(true),
            intentional_disconnect: std::sync::atomic::AtomicBool::new(false),
            connection_generation: std::sync::atomic::AtomicU64::new(0),
            send_errors: RwLock::new(std::collections::VecDeque::new()),
        }
    }
    pub async fn run(
        self: Arc<Self>,
        state: Arc<ClientState>,
        addr: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.intentional_disconnect
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let generation = self
            .connection_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let stream = TcpStream::connect(addr).await?;
        let (mut reader, mut writer) = split(stream);

        // 送信用のチャンネルを作成
        let (tx, mut rx) = mpsc::unbounded_channel::<AlignedVec>();

        // 送信チャンネルを保存
        if let Ok(mut guard) = self.tx.write_or_err() {
            *guard = Some(tx);
        }

        // 最初のフレームは Hello。内蔵サーバー接続ならトークン付きで
        // Local 軸を取り、Remote 接続はトークン無しで参加する。
        // on_connected が送るリクエストより前にキューへ入れる
        self.send(&Request::Hello {
            local_token: state.local_token(),
        });

        self.on_connected(&state);

        let instance = Arc::clone(&self);

        // A. 送信専用ループ（mpsc -> TCP）
        let send_task = tokio::spawn(async move {
            while let Some(data) = rx.recv().await {
                let size = (data.len() as u32).to_le_bytes();
                if writer.write_all(&size).await.is_err() {
                    break;
                }
                if writer.write_all(&data).await.is_err() {
                    break;
                }
                let _ = writer.flush().await;
            }
        });

        // B. 受信専用ループ（TCP -> HandleResponse）
        // ここで spawn せず、接続が維持されている間はこの関数をブロックする
        let mut size_buf = [0u8; 4];
        while reader.read_exact(&mut size_buf).await.is_ok() {
            let size = u32::from_le_bytes(size_buf) as usize;
            if size > MAX_FRAME_SIZE {
                log::error!(
                    "Client: frame size {size} exceeds limit {MAX_FRAME_SIZE}, disconnecting"
                );
                if self.is_current_generation(generation) {
                    state.end_session(EsotereelError::Unclassified(format!(
                        "server frame size {size} exceeds limit {MAX_FRAME_SIZE}"
                    )));
                }
                break;
            }
            let mut buf = vec![0u8; size];
            if reader.read_exact(&mut buf).await.is_err() {
                break;
            }

            // 旧世代の応答は捨てる（再接続後の混入防止）
            if self.is_current_generation(generation) {
                self.parse_and_handle_responce(&state, &buf);
            }
        }

        // クリーンアップ。切断はセッション終了として明示し、GUI が
        // 操作できない状態と理由を表示できるようにする（既に終了
        // 理由が入っている場合は最初の理由が保たれる）。
        log::info!("Client: Server disconnected");
        // 意図的切断・旧世代はセッション終了として報告しない
        if self.is_current_generation(generation)
            && !self
                .intentional_disconnect
                .load(std::sync::atomic::Ordering::SeqCst)
        {
            state.end_session(EsotereelError::Unclassified(
                "disconnected from server".to_string(),
            ));
        }
        send_task.abort(); // 送信ループを強制終了
        // 旧世代は新接続の送信チャンネルを消さない
        if instance.is_current_generation(generation) {
            if let Ok(mut guard) = instance.tx.write_or_err() {
                *guard = None; // 送信チャンネルをクリア
            }
        }

        Ok(())
    }

    fn parse_and_handle_responce(&self, state: &Arc<ClientState>, bytes: &Vec<u8>) {
        match check_archived_root::<Response>(bytes) {
            Ok(archived_req) => {
                // ハンドラ内の panic で受信タスクごと死なないよう、ここで回収する
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    on_responce_recveve(archived_req, state)
                }));
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        log::error!("Handler Error: {:?}", e);
                        state.report_async_error(EsotereelError::from_anyhow(&e));
                    }
                    Err(e) => {
                        log::error!("Response handler panicked: {:?}", e);
                        state.end_session(EsotereelError::Panic(format!(
                            "response handler panicked: {}",
                            esotereel_lib::util::result::format_panic_payload(&*e)
                        )));
                    }
                }
            }
            Err(e) => {
                log::error!("Invalid data format: {:?}", e);
                state.end_session(EsotereelError::Unclassified(format!(
                    "invalid data from server: {e:?}"
                )));
            }
        }
    }

    /// Response をシリアライズして AlignedVec に変換するヘルパー
    fn serialize_response(request: &Request) -> anyhow::Result<AlignedVec> {
        let mut serializer = AllocSerializer::<1024>::default();
        serializer.serialize_value(request).map_err(|e| {
            anyhow::anyhow!(EsotereelError::SerializationFailed(format!(
                "Serialization error: {:?}",
                e
            )))
        })?;
        Ok(serializer.into_serializer().into_inner())
    }

    /// 意図的切断。送信チャンネルを落として接続を閉じる。
    /// セッション終了エラーは報告しない
    fn is_current_generation(&self, generation: u64) -> bool {
        self.connection_generation
            .load(std::sync::atomic::Ordering::SeqCst)
            == generation
    }

    pub fn disconnect(&self) {
        // 旧受信ループを無効化
        self.connection_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.intentional_disconnect
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.set_session_active(false);
        if let Ok(mut guard) = self.tx.write_or_err() {
            *guard = None;
        }
    }

    pub fn set_session_active(&self, active: bool) {
        self.session_active
            .store(active, std::sync::atomic::Ordering::SeqCst);
    }

    fn record_send_error(&self, error: EsotereelError) {
        if let Ok(mut queue) = self.send_errors.write() {
            if queue
                .iter()
                .any(|queued| queued.to_string() == error.to_string())
            {
                return;
            }
            queue.push_back(error);
        }
    }

    pub fn take_send_errors(&self) -> Vec<EsotereelError> {
        self.send_errors
            .write()
            .map(|mut queue| queue.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn send(&self, request: &Request) {
        if !self
            .session_active
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            // セッション終了後の送信は落とす。理由は終了時に表示済みで、
            // ここで毎回報告すると連打になるためログのみに留める。
            log::warn!("Dropped request: session has ended");
            return;
        }
        match Self::serialize_response(request) {
            Ok(bytes) => self.send_bytes(bytes),
            Err(e) => {
                log::error!("Failed to serialize response: {}", e);
                self.record_send_error(EsotereelError::from_anyhow(&e));
            }
        }
    }

    fn send_bytes(&self, bytes: AlignedVec) {
        if let Ok(guard) = self.tx.read_or_err() {
            if let Some(tx) = guard.as_ref() {
                if let Err(_) = tx.send(bytes) {
                    log::error!("Failed to send to server: channel closed");
                    self.record_send_error(EsotereelError::Unclassified(
                        "failed to send to server: channel closed".to_string(),
                    ));
                }
            } else {
                log::warn!(
                    "Dropped request: Client transmitter is not ready. (Connection might not be established yet)"
                );
                self.record_send_error(EsotereelError::Unclassified(
                    "request dropped: not connected to server yet".to_string(),
                ));
            }
        }
    }

    fn on_connected(&self, state: &Arc<ClientState>) {
        // gui_callbacks は生成後に変更されないので、ロックなしで呼べる。
        (state.gui_callbacks.on_connected)()
    }
}
