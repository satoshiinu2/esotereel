use esotereel_lib::network::{MAX_FRAME_SIZE, NetworkHandler};
use esotereel_lib::project::ids::{ClientId, TimelineId};
use esotereel_lib::requests::Request;
use esotereel_lib::responses::Response;
use esotereel_lib::util::result::{ErrorHandling, EsotereelError, LockExt, MutexExt};
use rkyv::ser::Serializer;
use rkyv::ser::serializers::AllocSerializer;
use rkyv::{AlignedVec, check_archived_root};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use tokio::io::{AsyncReadExt, AsyncWriteExt, split};
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc};

use crate::requests::on_request_receive;
use crate::state::ServerState;

type ClientSender = mpsc::UnboundedSender<AlignedVec>;

/// `Hello` 前の接続上限。挨拶は接続直後なので正規の同時参加には
/// 十分で、フレーム確保（1接続最大 512MiB）の母数を抑える
pub(crate) const MAX_PENDING_CLIENTS: usize = 16;

pub struct ServerNetworkHandler {
    pub dirty_signal: Arc<Notify>,
    clients: RwLock<HashMap<ClientId, ClientSender>>,
    client_views: RwLock<HashMap<ClientId, HashMap<TimelineId, Range<i64>>>>,
}

impl NetworkHandler for ServerNetworkHandler {
    type Packet = Response;

    type State = ServerState;
}

impl ServerNetworkHandler {
    pub fn new(dirty_signal: Arc<Notify>) -> Self {
        Self {
            dirty_signal,
            clients: RwLock::new(HashMap::new()),
            client_views: RwLock::new(HashMap::new()),
        }
    }

    pub async fn run<F>(
        self: Arc<Self>,
        state: Arc<ServerState>,
        addr: &str,
        on_server_ready: Option<F>,
    ) -> Result<(), std::io::Error>
    where
        F: FnOnce(bool, &str),
    {
        // 非 loopback bind は明示フラグ必須。TLS は無いので、
        // 開ける判断は起動側が意識して行う
        let allow_remote = state
            .session_config
            .read_or_err()
            .map(|config| config.allow_remote_bind)
            .unwrap_or(false);
        if !allow_remote && !is_loopback_addr(addr) {
            log::error!("refusing non-loopback bind {addr} without explicit allow flag");
            if let Some(f) = on_server_ready {
                f(false, addr);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("non-loopback bind {addr} requires explicit allow flag"),
            ));
        }
        let listener = match TcpListener::bind(&addr).await {
            Ok(l) => {
                // Report the address the OS actually bound. This matters
                // when addr requests an ephemeral port (e.g. 127.0.0.1:0):
                // the caller must connect to the assigned port, not port 0.
                let bound_addr = l
                    .local_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|_| addr.to_string());
                if let Some(f) = on_server_ready {
                    f(true, &bound_addr);
                }
                log::info!("Server listening on {}", bound_addr);
                Ok(l)
            }
            Err(e) => {
                if let Some(f) = on_server_ready {
                    f(false, addr);
                }
                Err(e)
            }
        }?;

        let mut client_id_counter = 0;
        // Hello 前の接続数。挨拶完了か切断で1つ戻す（受信タスク側）
        let pending_clients = Arc::new(AtomicUsize::new(0));

        loop {
            let (stream, _) = listener.accept().await?;
            if pending_clients.fetch_add(1, Ordering::SeqCst) >= MAX_PENDING_CLIENTS {
                pending_clients.fetch_sub(1, Ordering::SeqCst);
                log::warn!(
                    "rejecting connection: {MAX_PENDING_CLIENTS} clients already waiting for Hello"
                );
                drop(stream);
                continue;
            }
            let client_id = client_id_counter;
            client_id_counter += 1;

            let (tx, mut rx) = mpsc::unbounded_channel::<AlignedVec>();

            // CLIENTSに登録
            let Ok(mut guard) = self.clients.write_or_err() else {
                log::warn!("network: clients write lock poisoned, skipping client");
                pending_clients.fetch_sub(1, Ordering::SeqCst);
                continue;
            };
            guard.insert(client_id, tx);

            // Hello 前は未挨拶セッション。権限は挨拶で確定する
            state.register_pending_client(client_id);

            let instance = Arc::clone(&self);
            let state = Arc::clone(&state);
            let pending_clients = Arc::clone(&pending_clients);

            // クライアントごとのメインタスク
            tokio::spawn(async move {
                log::info!("Client {} connected", client_id);

                let (mut reader, mut writer) = split(stream);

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

                // B. 受信専用ループ（TCP -> HandleRequest）

                tokio::spawn(async move {
                    // pending 枠の所有。挨拶完了か切断で1回だけ戻す
                    let mut pending_counted = true;
                    let mut size_buf = [0u8; 4];
                    while reader.read_exact(&mut size_buf).await.is_ok() {
                        let size = u32::from_le_bytes(size_buf) as usize;
                        if size > MAX_FRAME_SIZE {
                            log::error!(
                                "Client {client_id}: frame size {size} exceeds limit {MAX_FRAME_SIZE}, disconnecting"
                            );
                            instance.send_session_ended(
                                client_id,
                                EsotereelError::Unclassified(format!(
                                    "frame size {size} exceeds limit {MAX_FRAME_SIZE}"
                                )),
                            );
                            break;
                        }
                        let mut buf = vec![0u8; size];
                        if reader.read_exact(&mut buf).await.is_err() {
                            break;
                        }

                        if !instance.parse_and_handle_request(&state, &buf, client_id) {
                            break;
                        }
                        if pending_counted
                            && state
                                .client_session(client_id)
                                .is_some_and(|session| session.greeted)
                        {
                            pending_clients.fetch_sub(1, Ordering::SeqCst);
                            pending_counted = false;
                        }
                    }

                    if pending_counted {
                        pending_clients.fetch_sub(1, Ordering::SeqCst);
                    }
                    // クリーンアップ
                    log::info!("Client {} disconnected", client_id);
                    send_task.abort(); // 送信タスクを終了させる

                    if let Ok(mut guard) = instance.clients.write_or_err() {
                        guard.remove(&client_id);
                    }
                    instance.remove_client_view(client_id);
                    state.remove_client_session(client_id);
                    // 未完了のアップロードも残さない（読み側は中断で目覚める）
                    if let Ok(mut uploads) = state.uploads.lock_or_err() {
                        uploads.abort_client_sessions(client_id);
                    }
                    // 接続単位の undo 履歴も残さない。client_id は再利用
                    // されないため誤爆はしないが、死んだ接続のスタックを
                    // 溜め続ける理由もない。
                    if let Ok(mut histories) = state.histories.lock_or_err() {
                        histories.retain(|(owner, _), _| *owner != client_id);
                    }
                });
            });
        }
    }

    /// セッション終了を通知します。送信後に呼び出し側が切断します。
    pub fn send_session_ended(&self, client_id: ClientId, reason: EsotereelError) {
        let error = match reason {
            EsotereelError::SessionEnded { .. } => reason,
            other => EsotereelError::SessionEnded {
                reason: Box::new(other),
            },
        };
        self.send(client_id, &Response::SessionEnded { error });
    }

    /// リクエストを処理します。`false` はセッション終了のため
    /// 切断すべきことを示します。
    fn parse_and_handle_request(
        &self,
        state: &Arc<ServerState>,
        bytes: &Vec<u8>,
        client_id: ClientId,
    ) -> bool {
        match check_archived_root::<Request>(bytes) {
            Ok(archived_req) => {
                if let Err(e) = on_request_receive(archived_req, client_id, state) {
                    log::error!("Handler Error: {:?}", e);
                    let typed = EsotereelError::from_anyhow(&e);
                    if typed.handling() == ErrorHandling::EndSession {
                        self.send_session_ended(client_id, typed);
                        return false;
                    }
                }
                true
            }
            Err(e) => {
                // プロトコル違反は再同期では取り返せない。
                log::error!("Invalid data format: {:?}", e);
                self.send_session_ended(
                    client_id,
                    EsotereelError::Unclassified(format!("invalid data format: {e:?}")),
                );
                false
            }
        }
    }

    /// FetchClipsInRange受信時に呼び出し、クライアントの表示範囲を更新する
    pub fn update_client_view(
        &self,
        client_id: ClientId,
        timeline_id: TimelineId,
        range: Range<i64>,
    ) {
        if let Ok(mut views) = self.client_views.write_or_err() {
            views
                .entry(client_id)
                .or_default()
                .insert(timeline_id, range);
        }
    }

    /// 指定したtimeline上のposition_rangeに範囲が重なっているクライアントID一覧を返す
    pub fn clients_watching_in(
        &self,
        timeline_id: TimelineId,
        position_range: &Range<i64>,
    ) -> Vec<u32> {
        let Ok(views) = self.client_views.read_or_err() else {
            return vec![];
        };
        views
            .iter()
            .filter_map(|(client_id, timelines)| {
                let view_range = timelines.get(&timeline_id)?;
                // 範囲が重なっているか
                let overlap =
                    view_range.start < position_range.end && position_range.start < view_range.end;
                overlap.then_some(*client_id)
            })
            .collect()
    }

    /// 指定したtimelineを見ているクライアントID一覧を返す
    pub fn clients_watching_timeline(&self, timeline_id: TimelineId) -> Vec<u32> {
        let Ok(views) = self.client_views.read_or_err() else {
            return vec![];
        };
        views
            .iter()
            .filter_map(|(client_id, timelines)| timelines.get(&timeline_id).map(|_| *client_id))
            .collect()
    }

    fn remove_client_view(&self, client_id: ClientId) {
        if let Ok(mut views) = self.client_views.write_or_err() {
            views.remove(&client_id);
        }
    }

    pub fn notify_dirty(&self) {
        self.dirty_signal.notify_one();
    }

    /// Response をシリアライズして AlignedVec に変換するヘルパー
    fn serialize_response(response: &Response) -> anyhow::Result<AlignedVec> {
        // 1024バイトの事前確保バッファを持つシリアライザ
        let mut serializer = AllocSerializer::<1024>::default();

        serializer.serialize_value(response).map_err(|e| {
            anyhow::anyhow!(EsotereelError::SerializationFailed(format!(
                "Serialization error: {:?}",
                e
            )))
        })?;

        Ok(serializer.into_serializer().into_inner())
    }

    pub fn send(&self, client_id: ClientId, response: &Response) {
        match Self::serialize_response(response) {
            Ok(bytes) => self.send_bytes(client_id, bytes),
            Err(e) => log::error!("Failed to serialize response: {}", e),
        }
    }

    pub fn send_all(&self, response: &Response) {
        match Self::serialize_response(response) {
            Ok(bytes) => self.send_bytes_all(bytes),
            Err(e) => log::error!("Failed to serialize response: {}", e),
        }
    }

    pub fn send_to_many(&self, client_ids: &[u32], response: &Response) {
        let bytes = match Self::serialize_response(response) {
            Ok(b) => b,
            Err(e) => {
                log::error!("Failed to serialize response: {}", e);
                return;
            }
        };

        if let Ok(clients) = self.clients.read_or_err() {
            let mut targets: Vec<(&u32, &ClientSender)> = client_ids
                .iter()
                .filter_map(|id| clients.get_key_value(id))
                .collect();
            // 最後の送信先へは clone せず move する
            let last = targets.pop();
            for (id, tx) in &targets {
                if tx.send(bytes.clone()).is_err() {
                    log::error!("Failed to send to client {}: channel closed", id);
                }
            }
            if let Some((id, tx)) = last {
                if tx.send(bytes).is_err() {
                    log::error!("Failed to send to client {}: channel closed", id);
                }
            }
        }
    }

    fn send_bytes_all(&self, bytes: AlignedVec) {
        if let Ok(clients) = self.clients.read_or_err() {
            let mut targets: Vec<(&u32, &ClientSender)> = clients.iter().collect();
            // 最後の送信先へは clone せず move する
            let last = targets.pop();
            for (client_id, tx) in &targets {
                if tx.send(bytes.clone()).is_err() {
                    log::error!("Failed to send to client {}: channel closed", client_id);
                }
            }
            if let Some((client_id, tx)) = last {
                if tx.send(bytes).is_err() {
                    log::error!("Failed to send to client {}: channel closed", client_id);
                }
            }
        }
    }

    fn send_bytes(&self, client_id: ClientId, bytes: AlignedVec) {
        if let Ok(clients) = self.clients.read_or_err() {
            if let Some(tx) = clients.get(&client_id) {
                if let Err(_) = tx.send(bytes) {
                    log::error!("Failed to send to client {}: channel closed", client_id);
                }
            } else {
                log::error!("Failed to send to client {}: not found", client_id);
            }
        }
    }
}

/// bind アドレスが loopback か。IP リテラルと `localhost` だけ真。
/// 名前解決はしない（解決結果次第で開く形を避ける）。
pub(crate) fn is_loopback_addr(addr: &str) -> bool {
    let host = match addr.rsplit_once(':') {
        Some((host, _port)) => host.trim().trim_start_matches('[').trim_end_matches(']'),
        None => addr.trim(),
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

#[cfg(test)]
#[path = "../tests/unit/network_tests.rs"]
mod tests;
