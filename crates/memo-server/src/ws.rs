//! WebSocket 广播中心。
//!
//! 与旧版 `ws` 的行为基本一致，只有一处**故意的收紧**：
//! * 路径 `/ws`，不强制登录，但广播**只发给登录连接** ——
//!   未登录的匿名连接能收到全站广播，等于把班级动态对任何人开放；
//! * 服务端**不读**客户端发来的任何内容（客户端只是单向接收）；
//! * 推送是纯 JSON 文本帧，事件对象自带 `type` 字段。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::mpsc;

/// 每条连接自己的发送队列容量
const QUEUE_CAPACITY: usize = 64;

/// WebSocket 广播中心
#[derive(Clone)]
pub struct WsHub {
    inner: Arc<Inner>,
}

struct Inner {
    /// 连接 id → 连接
    conns: parking_lot::RwLock<HashMap<u64, WsConn>>,
    /// 连接自增 id
    next_id: AtomicU64,
    /// 每个用户的在线连接数
    online: parking_lot::RwLock<HashMap<i64, usize>>,
}

struct WsConn {
    user_id: Option<i64>,
    tx: mpsc::Sender<String>,
}

impl Default for WsHub {
    fn default() -> Self {
        Self::new()
    }
}

impl WsHub {
    /// 新建广播中心
    pub fn new() -> Self {
        WsHub {
            inner: Arc::new(Inner {
                conns: parking_lot::RwLock::new(HashMap::new()),
                next_id: AtomicU64::new(1),
                online: parking_lot::RwLock::new(HashMap::new()),
            }),
        }
    }

    /// 注册一条新连接。返回（连接 id, 接收端）。
    ///
    /// 调用方负责把接收端的内容写回 socket。
    pub fn register(&self, user_id: Option<i64>) -> (u64, mpsc::Receiver<String>) {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
        self.inner.conns.write().insert(id, WsConn { user_id, tx });
        if let Some(uid) = user_id {
            let mut online = self.inner.online.write();
            *online.entry(uid).or_insert(0) += 1;
        }
        (id, rx)
    }

    /// 注销连接（断开时调用）。
    pub fn unregister(&self, id: u64) {
        let conn = self.inner.conns.write().remove(&id);
        if let Some(conn) = conn {
            if let Some(uid) = conn.user_id {
                let mut online = self.inner.online.write();
                if let Some(c) = online.get_mut(&uid) {
                    *c = c.saturating_sub(1);
                    if *c == 0 {
                        online.remove(&uid);
                    }
                }
            }
        }
    }

    /// 广播给所有**已登录**连接
    pub fn broadcast(&self, event: &Value) {
        let Ok(text) = serde_json::to_string(event) else {
            return;
        };
        for conn in self.inner.conns.read().values() {
            // 没登录的连接不该收到任何班级内容
            if conn.user_id.is_none() {
                continue;
            }
            // 队列满了说明这个连接太慢，丢弃这一条（不阻塞广播）
            let _ = conn.tx.try_send(text.clone());
        }
    }

    /// 定向发给某个用户，返回送达的连接数
    pub fn send_to(&self, user_id: i64, event: &Value) -> usize {
        let Ok(text) = serde_json::to_string(event) else {
            return 0;
        };
        let mut n = 0;
        for conn in self.inner.conns.read().values() {
            if conn.user_id == Some(user_id) && conn.tx.try_send(text.clone()).is_ok() {
                n += 1;
            }
        }
        n
    }

    /// 某个用户当前是否在线
    pub fn is_online(&self, user_id: i64) -> bool {
        self.inner.online.read().get(&user_id).copied().unwrap_or(0) > 0
    }

    /// 断开某个用户的全部连接（登出 / 会话失效时调用）。
    ///
    /// 连接只在握手时认人，不主动断开的话，用户登出后这条连接仍会继续收到
    /// `wall` / `announcement` / `vote` 等广播 —— 共用电脑时下一位同学会看到
    /// 不属于自己的班级动态提醒。
    pub fn kick_user(&self, user_id: i64) {
        let mut conns = self.inner.conns.write();
        let ids: Vec<u64> = conns
            .iter()
            .filter(|(_, c)| c.user_id == Some(user_id))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            conns.remove(&id);
        }
        drop(conns);
        // 发送端被丢弃 → 对应任务里的 rx.recv() 返回 None → 正常退出
        self.inner.online.write().remove(&user_id);
    }

    /// 当前在线人数（去重后的用户数）
    pub fn online_count(&self) -> usize {
        self.inner.online.read().len()
    }
}

/// WebSocket 升级处理
///
/// 路径 `/ws` 不强制登录，但**未登录的连接收不到广播**（只是不断开，方便前端
/// 登录后复用同一条连接）。认人靠 Cookie 里的会话（浏览器握手是同源请求，
/// 会自动带 Cookie）。
pub async fn handler(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    upgrade: axum::extract::ws::WebSocketUpgrade,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    // 从握手请求的 Cookie 里认人
    let user_id = crate::auth::current_user_from_headers(&state, &headers)
        .await
        .map(|u| u.id);
    let hub = state.ws.clone();
    // pong 里带上全局游标：前端不用额外发一次 /api/sync 就能知道数据变没变
    let pong_state = state.clone();

    upgrade.on_upgrade(move |mut socket| async move {
        let (id, mut rx) = hub.register(user_id);
        loop {
            tokio::select! {
                // 业务消息只往外推；客户端 ping 回 pong，其余内容忽略
                incoming = socket.recv() => {
                    match incoming {
                        Some(Ok(msg)) => {
                            if matches!(msg, axum::extract::ws::Message::Close(_)) {
                                break;
                            }
                            if let axum::extract::ws::Message::Text(text) = msg {
                                let is_ping = serde_json::from_str::<serde_json::Value>(&text)
                                    .ok()
                                    .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_owned))
                                    .as_deref()
                                    == Some("ping");
                                if is_ping {
                                    let pong = serde_json::json!({
                                        "type": "pong",
                                        "revision": pong_state.store.read().revision,
                                    })
                                    .to_string();
                                    if socket
                                        .send(axum::extract::ws::Message::Text(pong.into()))
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                        Some(Err(_)) => break,
                        // 收到普通消息也继续跑（不处理）
                        None => break,
                    }
                }
                outgoing = rx.recv() => {
                    match outgoing {
                        Some(text) => {
                            if socket
                                .send(axum::extract::ws::Message::Text(text.into()))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        // 通道关闭
                        None => break,
                    }
                }
            }
        }
        hub.unregister(id);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn broadcast_reaches_all_logged_in() {
        let hub = WsHub::new();
        let (_id1, mut r1) = hub.register(Some(1));
        let (_id2, mut r2) = hub.register(Some(2));
        hub.broadcast(&json!({"type":"wall"}));
        assert!(r1.try_recv().is_ok());
        assert!(r2.try_recv().is_ok());
    }

    #[test]
    fn broadcast_skips_anonymous() {
        let hub = WsHub::new();
        let (_id1, mut anon) = hub.register(None);
        let (_id2, mut logged_in) = hub.register(Some(3));
        hub.broadcast(&json!({"type":"wall"}));
        // 未登录连接一条广播都不该收到
        assert!(anon.try_recv().is_err());
        assert!(logged_in.try_recv().is_ok());
    }

    #[test]
    fn send_to_only_reaches_target() {
        let hub = WsHub::new();
        let (_id1, mut r1) = hub.register(Some(1));
        let (_id2, mut r2) = hub.register(Some(2));
        let n = hub.send_to(1, &json!({"type":"dm"}));
        assert_eq!(n, 1);
        assert!(r1.try_recv().is_ok());
        assert!(r2.try_recv().is_err());
    }

    #[test]
    fn online_tracking() {
        let hub = WsHub::new();
        let (id, _rx) = hub.register(Some(7));
        assert!(hub.is_online(7));
        hub.unregister(id);
        assert!(!hub.is_online(7));
    }
}
