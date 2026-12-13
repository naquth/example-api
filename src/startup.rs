use crate::{docker::{Def, Version}, AppState};
use axum::{extract::{Path, State}, http::StatusCode, Json};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;

type Res<T> = Result<T, StatusCode>;
fn ise<E>(_: E) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }
fn known(st: &AppState, id: &str) -> Res<()> { st.hub.get(id).map(|_| ()).ok_or(StatusCode::NOT_FOUND) }

/// Konfigurasi server yang berlaku: servers.json + perubahan yang disimpan di database.
pub fn effective(st: &AppState, id: &str) -> Option<Def> {
    let mut d = st.defs.get(id)?.clone();
    let c = st.db.0.lock().unwrap();
    if let Ok((cmd, vars)) = c.query_row("SELECT command,vars FROM startup WHERE server=?1", params![id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
        d.startup = Some(cmd).filter(|s| !s.trim().is_empty());
        d.vars = serde_json::from_str::<Vec<Var>>(&vars).unwrap_or_default().into_iter().map(|v| (v.name, v.value)).collect();
    }
    if let Ok(img) = c.query_row("SELECT image FROM software WHERE server=?1", params![id], |r| r.get::<_, String>(0)) {
        if d.versions.iter().any(|v| v.image == img) { d.image = img; } // hanya image yang ada di daftar versi
    }
    let mut q = c.prepare("SELECT host_port,container_port FROM ports WHERE server=?1 ORDER BY is_primary DESC, id").ok()?;
    d.ports = q.query_map(params![id], |r| Ok((r.get::<_, u16>(0)?, r.get::<_, u16>(1)?))).ok()?.filter_map(|r| r.ok()).collect();
    if d.ports.is_empty() { d.ports = vec![(d.host_port, d.container_port)]; }
    Some(d)
}

/// Isi tabel port dari servers.json (atau alamat demo) saat pertama jalan, dan selaraskan alamat utama.
pub fn seed_ports(st: &AppState) {
    let c = st.db.0.lock().unwrap();
    for s in st.hub.list() {
        let have: i64 = c.query_row("SELECT COUNT(*) FROM ports WHERE server=?1", params![s.id], |r| r.get(0)).unwrap_or(1);
        let (h, cp) = match st.defs.get(&s.id) {
            Some(d) => (d.host_port, d.container_port),
            None => { let p = s.addr.rsplit(':').next().and_then(|x| x.parse::<u16>().ok()).unwrap_or(25565); (p, p) }
        };
        if have == 0 { let _ = c.execute("INSERT OR IGNORE INTO ports(server,host_port,container_port,is_primary) VALUES(?1,?2,?3,1)", params![s.id, h, cp]); }
        let hp: u16 = c.query_row("SELECT host_port FROM ports WHERE server=?1 AND is_primary=1", params![s.id], |r| r.get(0)).unwrap_or(h);
        st.hub.set_addr(&s.id, &format!("{}:{hp}", st.public_host));
    }
}

// ---------- Startup ----------
#[derive(Serialize, Deserialize, Clone)]
pub struct Var { name: String, value: String }
#[derive(Deserialize)]
pub struct StartupIn { command: String, variables: Vec<Var> }

pub async fn startup(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<serde_json::Value>> {
    known(&st, &id)?;
    let (command, vars): (String, String) = st.db.0.lock().unwrap().query_row("SELECT command,vars FROM startup WHERE server=?1", params![id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or_default();
    let variables: Vec<Var> = serde_json::from_str(&vars).unwrap_or_default();
    let default_command = st.defs.get(&id).and_then(|d| d.cmd).map(|c| c.join(" "));
    Ok(Json(json!({ "command": command, "variables": variables, "default_command": default_command })))
}

pub async fn set_startup(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<StartupIn>) -> Res<StatusCode> {
    known(&st, &id)?;
    if b.command.len() > 1000 || b.command.contains('\r') || b.variables.len() > 30 { return Err(StatusCode::BAD_REQUEST); }
    for v in &b.variables {
        let name_ok = !v.name.is_empty() && v.name.len() <= 40 && v.name.starts_with(|c: char| c.is_ascii_uppercase()) && v.name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !name_ok || v.value.len() > 300 || v.value.contains(|c: char| c == '\n' || c == '\r') { return Err(StatusCode::BAD_REQUEST); }
    }
    st.db.0.lock().unwrap().execute("INSERT INTO startup(server,command,vars) VALUES(?1,?2,?3) ON CONFLICT(server) DO UPDATE SET command=?2, vars=?3", params![id, b.command.trim(), serde_json::to_string(&b.variables).map_err(ise)?]).map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Network ----------
#[derive(Serialize)]
pub struct Port { id: i64, host_port: u16, container_port: u16, primary: bool }
#[derive(Deserialize)]
pub struct NewPort { host_port: u16, #[serde(default)] container_port: Option<u16> }

pub async fn network(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<serde_json::Value>> {
    known(&st, &id)?;
    let c = st.db.0.lock().unwrap();
    let mut q = c.prepare("SELECT id,host_port,container_port,is_primary FROM ports WHERE server=?1 ORDER BY is_primary DESC, id").map_err(ise)?;
    let ports: Vec<Port> = q.query_map(params![id], |r| Ok(Port { id: r.get(0)?, host_port: r.get(1)?, container_port: r.get(2)?, primary: r.get::<_, i64>(3)? != 0 })).map_err(ise)?.filter_map(|r| r.ok()).collect();
    Ok(Json(json!({ "host": *st.public_host, "ports": ports })))
}

pub async fn add_port(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<NewPort>) -> Res<StatusCode> {
    known(&st, &id)?;
    let cp = b.container_port.unwrap_or(b.host_port);
    if b.host_port < 1024 || cp == 0 { return Err(StatusCode::BAD_REQUEST); }
    let c = st.db.0.lock().unwrap();
    let n: i64 = c.query_row("SELECT COUNT(*) FROM ports WHERE server=?1", params![id], |r| r.get(0)).map_err(ise)?;
    if n >= 10 { return Err(StatusCode::BAD_REQUEST); }
    c.execute("INSERT INTO ports(server,host_port,container_port,is_primary) VALUES(?1,?2,?3,0)", params![id, b.host_port, cp])
        .map_err(|e| if matches!(e, rusqlite::Error::SqliteFailure(ref f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation) { StatusCode::CONFLICT } else { StatusCode::INTERNAL_SERVER_ERROR })?;
    Ok(StatusCode::CREATED)
}

pub async fn set_primary(State(st): State<AppState>, Path((id, pid)): Path<(String, i64)>) -> Res<StatusCode> {
    let hp: u16 = {
        let c = st.db.0.lock().unwrap();
        let hp: u16 = c.query_row("SELECT host_port FROM ports WHERE id=?1 AND server=?2", params![pid, id], |r| r.get(0)).map_err(|_| StatusCode::NOT_FOUND)?;
        c.execute("UPDATE ports SET is_primary=(id=?1) WHERE server=?2", params![pid, id]).map_err(ise)?;
        hp
    };
    st.hub.set_addr(&id, &format!("{}:{hp}", st.public_host));
    Ok(StatusCode::NO_CONTENT)
}

pub async fn del_port(State(st): State<AppState>, Path((id, pid)): Path<(String, i64)>) -> Res<StatusCode> {
    let c = st.db.0.lock().unwrap();
    let primary: i64 = c.query_row("SELECT is_primary FROM ports WHERE id=?1 AND server=?2", params![pid, id], |r| r.get(0)).map_err(|_| StatusCode::NOT_FOUND)?;
    if primary != 0 { return Err(StatusCode::BAD_REQUEST); }
    c.execute("DELETE FROM ports WHERE id=?1 AND server=?2", params![pid, id]).map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Software ----------
fn demo_versions() -> Vec<Version> {
    [("Lavalink 4.0.8", "4.0.8", "Versi sebelumnya"), ("Lavalink 4.2.2", "4.2.2", "Versi terbaru yang stabil"), ("Lavalink 3.7.13", "3.7.13", "Untuk klien lama")]
        .iter().map(|(l, t, d)| Version { label: l.to_string(), image: format!("ghcr.io/lavalink-devs/lavalink:{t}"), description: d.to_string() }).collect()
}
fn versions_of(st: &AppState, id: &str) -> Vec<Version> {
    match st.defs.get(id) {
        Some(d) if !d.versions.is_empty() => d.versions.clone(),
        Some(d) => vec![Version { label: d.image.clone(), image: d.image.clone(), description: String::new() }],
        None => demo_versions(),
    }
}
fn current(st: &AppState, id: &str, versions: &[Version]) -> String {
    let saved: Option<String> = st.db.0.lock().unwrap().query_row("SELECT image FROM software WHERE server=?1", params![id], |r| r.get(0)).ok();
    if let Some(s) = saved { if versions.iter().any(|v| v.image == s) { return s; } }
    st.defs.get(id).map(|d| d.image.clone()).or_else(|| versions.get(1).or(versions.first()).map(|v| v.image.clone())).unwrap_or_default()
}

pub async fn software(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<serde_json::Value>> {
    known(&st, &id)?;
    let versions = versions_of(&st, &id);
    let cur = current(&st, &id, &versions);
    Ok(Json(json!({ "current": cur, "versions": versions })))
}

#[derive(Deserialize)]
pub struct Pick { image: String }

pub async fn set_software(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<Pick>) -> Res<StatusCode> {
    known(&st, &id)?;
    if !versions_of(&st, &id).iter().any(|v| v.image == b.image) { return Err(StatusCode::BAD_REQUEST); }
    st.db.0.lock().unwrap().execute("INSERT INTO software(server,image) VALUES(?1,?2) ON CONFLICT(server) DO UPDATE SET image=?2", params![id, b.image]).map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}
