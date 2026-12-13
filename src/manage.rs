use crate::{auth, AppState};
use axum::{extract::{OriginalUri, Path, Request, State}, http::{Method, StatusCode}, middleware::Next, response::Response, Json};
use rusqlite::params;
use serde::{Deserialize, Serialize};

type Res<T> = Result<T, StatusCode>;
fn ise<E>(_: E) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }
fn known(st: &AppState, id: &str) -> Res<()> { st.hub.get(id).map(|_| ()).ok_or(StatusCode::NOT_FOUND) }

// ---------- Activity: dicatat otomatis untuk semua aksi yang berhasil (POST/PUT/DELETE) ----------
fn event(path: &str, m: &Method) -> Option<(String, String)> {
    let s: Vec<&str> = path.split('/').filter(|x| !x.is_empty()).collect();
    let i = s.iter().position(|x| *x == "servers")?;
    let (id, res, last) = (*s.get(i + 1)?, *s.get(i + 2)?, *s.last()?);
    let verb = match last { "power" | "restore" | "lock" | "delete" | "mkdir" | "password" | "primary" => last, _ => match *m { Method::POST => "create", Method::PUT => "update", Method::DELETE => "delete", _ => return None } };
    Some((id.to_string(), if res == "power" { "server:power".into() } else { format!("server:{res}.{verb}") }))
}
pub async fn audit(State(st): State<AppState>, OriginalUri(uri): OriginalUri, req: Request, next: Next) -> Response {
    let (method, actor) = (req.method().clone(), auth::session_email(&st, req.headers()).unwrap_or_default());
    let res = next.run(req).await;
    if res.status().is_success() && method != Method::GET { if let Some((id, ev)) = event(uri.path(), &method) { st.db.log(&id, &ev, &actor); } }
    res
}

#[derive(Serialize)]
pub struct Act { event: String, actor: String, at: i64 }
pub async fn activity(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<Vec<Act>>> {
    known(&st, &id)?;
    let c = st.db.0.lock().unwrap();
    let mut q = c.prepare("SELECT event,actor,at FROM activity WHERE server=?1 ORDER BY id DESC LIMIT 100").map_err(ise)?;
    let rows: Vec<Act> = q.query_map(params![id], |r| Ok(Act { event: r.get(0)?, actor: r.get(1)?, at: r.get(2)? })).map_err(ise)?.filter_map(|r| r.ok()).collect();
    Ok(Json(rows))
}

// ---------- Settings ----------
#[derive(Serialize, Deserialize)]
pub struct Cfg { name: String, description: String }
pub async fn settings(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<Cfg>> {
    let s = st.hub.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    let description: String = st.db.0.lock().unwrap().query_row("SELECT description FROM settings WHERE server=?1", params![id], |r| r.get(0)).unwrap_or_default();
    Ok(Json(Cfg { name: s.name, description }))
}
pub async fn set_settings(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<Cfg>) -> Res<StatusCode> {
    known(&st, &id)?;
    let n = b.name.trim();
    if n.is_empty() || n.chars().count() > 60 || b.description.chars().count() > 500 { return Err(StatusCode::BAD_REQUEST); }
    st.db.0.lock().unwrap().execute("INSERT INTO settings(server,name,description) VALUES(?1,?2,?3) ON CONFLICT(server) DO UPDATE SET name=?2, description=?3", params![id, n, b.description]).map_err(ise)?;
    st.hub.rename(&id, n);
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Users (daftar dan izin tersimpan; penegakan izin per user belum ada) ----------
const PERMS: [&str; 8] = ["Console", "Files", "Database", "Backups", "Startup", "Schedule", "Network", "Settings"];
#[derive(Serialize)]
pub struct U { id: i64, email: String, perms: Vec<String> }
#[derive(Deserialize)]
pub struct NewU { email: String, perms: Vec<String> }
#[derive(Deserialize)]
pub struct Perms { perms: Vec<String> }
fn ok_perms(p: &[String]) -> bool { p.iter().all(|x| PERMS.contains(&x.as_str())) }

pub async fn users(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<Vec<U>>> {
    known(&st, &id)?;
    let c = st.db.0.lock().unwrap();
    let mut q = c.prepare("SELECT id,email,perms FROM subusers WHERE server=?1 ORDER BY id").map_err(ise)?;
    let rows: Vec<U> = q.query_map(params![id], |r| { let p: String = r.get(2)?; Ok(U { id: r.get(0)?, email: r.get(1)?, perms: p.split(',').filter(|x| !x.is_empty()).map(String::from).collect() }) }).map_err(ise)?.filter_map(|r| r.ok()).collect();
    Ok(Json(rows))
}
pub async fn add_user(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<NewU>) -> Res<StatusCode> {
    known(&st, &id)?;
    let email = b.email.trim().to_lowercase();
    if !email.contains('@') || email.len() > 120 || !ok_perms(&b.perms) { return Err(StatusCode::BAD_REQUEST); }
    st.db.0.lock().unwrap().execute("INSERT INTO subusers(server,email,perms) VALUES(?1,?2,?3)", params![id, email, b.perms.join(",")])
        .map_err(|e| if matches!(e, rusqlite::Error::SqliteFailure(ref f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation) { StatusCode::CONFLICT } else { StatusCode::INTERNAL_SERVER_ERROR })?;
    Ok(StatusCode::CREATED)
}
pub async fn set_perms(State(st): State<AppState>, Path((id, uid)): Path<(String, i64)>, Json(b): Json<Perms>) -> Res<StatusCode> {
    if !ok_perms(&b.perms) { return Err(StatusCode::BAD_REQUEST); }
    let n = st.db.0.lock().unwrap().execute("UPDATE subusers SET perms=?1 WHERE id=?2 AND server=?3", params![b.perms.join(","), uid, id]).map_err(ise)?;
    if n == 0 { Err(StatusCode::NOT_FOUND) } else { Ok(StatusCode::NO_CONTENT) }
}
pub async fn del_user(State(st): State<AppState>, Path((id, uid)): Path<(String, i64)>) -> Res<StatusCode> {
    st.db.0.lock().unwrap().execute("DELETE FROM subusers WHERE id=?1 AND server=?2", params![uid, id]).map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Schedules (cron 5 bagian, waktu UTC) ----------
#[derive(Serialize, Deserialize, Clone)]
pub struct Task { pub action: String, pub payload: String }
#[derive(Serialize, Deserialize)]
pub struct Sched { #[serde(default)] id: i64, name: String, cron: String, enabled: bool, tasks: Vec<Task> }

pub fn parse_cron(c: &str) -> Option<croner::Cron> { croner::Cron::new(c.trim()).parse().ok() }
fn valid(s: &Sched) -> bool {
    let n = s.name.trim();
    !n.is_empty() && n.chars().count() <= 60 && s.cron.split_whitespace().count() == 5 && parse_cron(&s.cron).is_some() && s.tasks.len() <= 10
        && s.tasks.iter().all(|t| match t.action.as_str() {
            "Power" => ["start", "stop", "restart"].contains(&t.payload.as_str()),
            "Command" => !t.payload.trim().is_empty() && t.payload.len() <= 512 && !t.payload.contains(|c: char| c == '\n' || c == '\r'),
            "Backup" => true,
            _ => false,
        })
}
pub async fn schedules(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<Vec<Sched>>> {
    known(&st, &id)?;
    let c = st.db.0.lock().unwrap();
    let mut q = c.prepare("SELECT id,name,cron,enabled,tasks FROM schedules WHERE server=?1 ORDER BY id").map_err(ise)?;
    let rows: Vec<Sched> = q.query_map(params![id], |r| { let t: String = r.get(4)?; Ok(Sched { id: r.get(0)?, name: r.get(1)?, cron: r.get(2)?, enabled: r.get::<_, i64>(3)? != 0, tasks: serde_json::from_str(&t).unwrap_or_default() }) }).map_err(ise)?.filter_map(|r| r.ok()).collect();
    Ok(Json(rows))
}
pub async fn add_sched(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<Sched>) -> Res<(StatusCode, Json<serde_json::Value>)> {
    known(&st, &id)?;
    if !valid(&b) { return Err(StatusCode::BAD_REQUEST); }
    let c = st.db.0.lock().unwrap();
    c.execute("INSERT INTO schedules(server,name,cron,enabled,tasks) VALUES(?1,?2,?3,?4,?5)", params![id, b.name.trim(), b.cron.trim(), b.enabled as i64, serde_json::to_string(&b.tasks).map_err(ise)?]).map_err(ise)?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "id": c.last_insert_rowid() }))))
}
pub async fn set_sched(State(st): State<AppState>, Path((id, sid)): Path<(String, i64)>, Json(b): Json<Sched>) -> Res<StatusCode> {
    if !valid(&b) { return Err(StatusCode::BAD_REQUEST); }
    let n = st.db.0.lock().unwrap().execute("UPDATE schedules SET name=?1,cron=?2,enabled=?3,tasks=?4 WHERE id=?5 AND server=?6", params![b.name.trim(), b.cron.trim(), b.enabled as i64, serde_json::to_string(&b.tasks).map_err(ise)?, sid, id]).map_err(ise)?;
    if n == 0 { Err(StatusCode::NOT_FOUND) } else { Ok(StatusCode::NO_CONTENT) }
}
pub async fn del_sched(State(st): State<AppState>, Path((id, sid)): Path<(String, i64)>) -> Res<StatusCode> {
    st.db.0.lock().unwrap().execute("DELETE FROM schedules WHERE id=?1 AND server=?2", params![sid, id]).map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}
