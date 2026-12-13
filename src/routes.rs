use crate::{hub::{now, Event, Status}, AppState};
use axum::{extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Path, State}, http::{header, HeaderMap, StatusCode}, response::{IntoResponse, Response}, Json};
use serde::Deserialize;
use std::time::Duration;
use tokio::sync::broadcast::{self, error::RecvError};

pub async fn list(State(st): State<AppState>) -> Response { Json(st.hub.list()).into_response() }

pub async fn one(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    match st.hub.get(&id) { Some(s) => Json(s).into_response(), None => StatusCode::NOT_FOUND.into_response() }
}

#[derive(Deserialize)]
pub struct Power { action: String }

pub async fn power(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<Power>) -> Response {
    let target = match b.action.as_str() { "start" | "restart" => Status::Running, "stop" => Status::Offline, _ => return StatusCode::BAD_REQUEST.into_response() };
    if let Some(rt) = &st.rt {
        let Some(def) = crate::startup::effective(&st, &id) else { return StatusCode::NOT_FOUND.into_response() };
        st.hub.set_status(&id, Status::Starting);
        let (rt, hub, action) = (rt.clone(), st.hub.clone(), b.action.clone());
        tokio::spawn(async move { rt.power(hub, def, action).await });
        return StatusCode::ACCEPTED.into_response();
    }
    if !st.hub.set_status(&id, Status::Starting) { return StatusCode::NOT_FOUND.into_response(); }
    let hub = st.hub.clone();
    tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(800)).await; hub.set_status(&id, target); });
    StatusCode::ACCEPTED.into_response()
}

pub async fn ws(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, up: WebSocketUpgrade) -> Response {
    // Cegah cross-site WebSocket hijacking: hanya terima dari origin frontend.
    if h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(st.origin.as_str()) { return StatusCode::FORBIDDEN.into_response(); }
    let Some((rx, backlog)) = st.hub.subscribe(&id) else { return StatusCode::NOT_FOUND.into_response() };
    up.on_upgrade(move |s| pump(st, id, s, rx, backlog))
}

async fn send(s: &mut WebSocket, e: &Event) -> Result<(), axum::Error> { s.send(Message::Text(serde_json::to_string(e).unwrap())).await }

async fn pump(st: AppState, id: String, mut s: WebSocket, mut rx: broadcast::Receiver<Event>, backlog: Vec<Event>) {
    for e in backlog { if send(&mut s, &e).await.is_err() { return; } }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(e) => { if send(&mut s, &e).await.is_err() { break; } }
                Err(RecvError::Lagged(_)) => {}
                Err(_) => break,
            },
            m = s.recv() => match m {
                Some(Ok(Message::Text(t))) => on_cmd(&st, &id, &t).await,
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
}

async fn on_cmd(st: &AppState, id: &str, raw: &str) {
    #[derive(Deserialize)]
    struct C { data: String }
    let Ok(c) = serde_json::from_str::<C>(raw) else { return };
    run_cmd(st, id, c.data.trim()).await;
}

pub async fn run_cmd(st: &AppState, id: &str, c: &str) {
    if c.is_empty() || c.len() > 512 || c.chars().any(|x| x == '\n' || x == '\r') || st.hub.status(id) != Some(Status::Running) { return; }
    if let Some(rt) = &st.rt { if !rt.send(id, c).await { return; } }
    st.hub.emit(id, Event::Log { ts: now(), lv: "INFO", lg: "console".into(), msg: format!("> {c}") });
}
