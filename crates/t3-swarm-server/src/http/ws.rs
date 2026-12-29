use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::{
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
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
    headers: HeaderMap,
) -> Response {
    // Native loopback clients may omit Origin, matching the REST read policy.
    // Browsers must use the exact HTTP origin serving this daemon.
    if !websocket_origin_allowed(&headers, state.port()) {
        return (StatusCode::FORBIDDEN, "WebSocket origin rejected").into_response();
    }
    state.touch_activity();
    let since_seq = q.since_seq.max(0);
    ws.on_upgrade(move |socket| handle_socket(socket, state, swarm_id, since_seq))
}

fn websocket_origin_allowed(headers: &HeaderMap, port: u16) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let Ok(url) = reqwest::Url::parse(origin) else {
        return false;
    };
    origin == format!("http://{host}")
        && url.port_or_known_default() == Some(port)
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
}

async fn send_catchup(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    state: &AppState,
    swarm_id: &str,
    last_seq: &mut i64,
) -> Result<(), ()> {
    // Capture a finite high-water mark so continuous writes cannot starve live delivery.
    let mut through_seq = None;
    loop {
        let (latest, page) =
            repo::get_events_since(&state.db, swarm_id, *last_seq, Some(5000)).map_err(|_| ())?;
        let target = *through_seq.get_or_insert(latest);
        if *last_seq >= target {
            return Ok(());
        }
        let before = *last_seq;
        for event in page.into_iter().filter(|event| event.event_seq <= target) {
            if event.event_seq <= *last_seq {
                continue;
            }
            let seq = event.event_seq;
            let frame = json!({ "type": "event", "event": event }).to_string();
            tokio::select! {
                _ = state.shutdown_token.cancelled() => return Err(()),
                result = sender.send(Message::Text(frame.into())) => result.map_err(|_| ())?,
            }
            *last_seq = seq;
        }
        if *last_seq == before {
            return Err(());
        }
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, swarm_id: String, since_seq: i64) {
    state.active_ws_clients.fetch_add(1, Ordering::SeqCst);
    let (mut sender, mut receiver) = socket.split();

    // Subscribe BEFORE catch-up query so no events are missed between catch-up and live stream.
    let mut rx = state.event_hub.subscribe(&swarm_id);
    let mut last_seq = since_seq;

    if send_catchup(&mut sender, &state, &swarm_id, &mut last_seq)
        .await
        .is_err()
    {
        state.active_ws_clients.fetch_sub(1, Ordering::SeqCst);
        return;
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
                        if ev.event_seq > last_seq.saturating_add(1)
                            && send_catchup(&mut sender, &state, &swarm_id, &mut last_seq).await.is_err()
                        {
                            break;
                        }
                        if ev.event_seq > last_seq {
                            last_seq = ev.event_seq;
                            let frame = json!({ "type": "event", "event": ev }).to_string();
                            if sender.send(Message::Text(frame.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if send_catchup(&mut sender, &state, &swarm_id, &mut last_seq).await.is_err() {
                            break;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_origins_must_match_daemon_authority() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "127.0.0.1:4731".parse().unwrap());
        assert!(websocket_origin_allowed(&headers, 4731));
        headers.insert(header::ORIGIN, "http://127.0.0.1:4731".parse().unwrap());
        assert!(websocket_origin_allowed(&headers, 4731));
        for origin in [
            "https://untrusted.example",
            "http://127.0.0.1:4732",
            "http://localhost:4731",
            "https://127.0.0.1:4731",
            "null",
            "http://127.0.0.1:4731/",
        ] {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            assert!(!websocket_origin_allowed(&headers, 4731), "{origin}");
        }
        headers.insert(header::HOST, "localhost:4731".parse().unwrap());
        headers.insert(header::ORIGIN, "http://localhost:4731".parse().unwrap());
        assert!(websocket_origin_allowed(&headers, 4731));
    }
}
