/// 1フレーム（4バイト長プレフィックス付きパケット）の最大サイズ。
///
/// 受信側はこの上限を超える長さを宣言された時点で接続を切る。
/// 長さだけを信じて確保すると、不正なプレフィックスで
/// 大容量アロケーションを強制されてしまうため。
pub const MAX_FRAME_SIZE: usize = 512 * 1024 * 1024;

/// ネットワークハンドラ。パケット型と状態型を関連型に持ち送受信を抽象化
pub trait NetworkHandler: Send + Sync + 'static {
    /// 送受信するパケット（リクエストまたはレスポンス）の型です。
    type Packet: Send + Sync + 'static;
    /// サーバーまたはクライアントの状態の型です。
    type State: Send + Sync + 'static;
}
