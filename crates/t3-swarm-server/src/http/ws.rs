use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use t3_swarm_core::repo;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    #[serde(default)]
    pub since_seq: i64,
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(swarm_id): Path<String>,
    Query(q): Query<WsQuery>,
) -> Response {
    state.touch_activity();
    let since_seq = q.since_seq.max(0);
    ws.on_upgrade(move |socket| handle_socket(socket, state, swarm_id, since_seq))
}

async fn handle_socket(socket: WebSocket, state: AppState, swarm_id: String, since_seq: i64) {
    state.active_ws_clients.fetch_add(1, Ordering::SeqCst);
    let (mut sender, mut receiver) = socket.split();

    // Subscribe BEFORE catch-up query so no events are missed between catch-up and live stream.
    let mut rx = state.event_hub.subscribe(&swarm_id);
    let mut last_seq = since_seq;

    if let Ok((_, missed)) = repo::get_events_since(&state.db, &swarm_id, since_seq, Some(5000)) {
        for ev in missed {
            if ev.event_seq > last_seq {
                last_seq = ev.event_seq;
                let frame = json!({ "type": "event", "event": ev }).to_string();
                if sender.send(Message::Text(frame.into())).await.is_err() {
                    state.active_ws_clients.fetch_sub(1, Ordering::SeqCst);
                    return;
                }
            }
        }
    }

    let mut ping_interval = tokio::time::interval(Duration::from_secs(20));
    loop {
        tokio::select! {
            _ = state.shutdown_token.cancelled() => {
                let _ = sender.send(Message::Close(None)).await;
                break;
            }
            _ = ping_interval.tick() => {
                let ping = json!({ "type": "ping", "ts": t3_swarm_core::now_rfc3339() }).to_string();
                if sender.send(Message::Text(ping.into())).await.is_err() {
                    break;
                }
            }
            ev_res = rx.recv() => {
                match ev_res {
                    Ok(ev) => {
                        if ev.event_seq > last_seq {
                            last_seq = ev.event_seq;
                            let frame = json!({ "type": "event", "event": ev }).to_string();
                            if sender.send(Message::Text(frame.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Catch up missed gap from SQLite
                        if let Ok((_, gap)) = repo::get_events_since(&state.db, &swarm_id, last_seq, Some(5000)) {
                            for ev in gap {
                                if ev.event_seq > last_seq {
                                    last_seq = ev.event_seq;
                                    let frame = json!({ "type": "event", "event": ev }).to_string();
                                    if sender.send(Message::Text(frame.into())).await.is_err() {
                                        state.active_ws_clients.fetch_sub(1, Ordering::SeqCst);
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(data))) => {
                        if sender.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(_)) => {
                        state.touch_activity();
                    }
                    Some(Err(_)) => break,
                }
            }
        }
    }

    state.active_ws_clients.fetch_sub(1, Ordering::SeqCst);
}
