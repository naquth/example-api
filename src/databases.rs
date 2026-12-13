use crate::AppState;
use axum::{extract::{Path, State}, http::StatusCode, Json};
use rand::{distributions::Alphanumeric, Rng};
use rusqlite::params;
use serde_json::{json, Value};
use tokio_postgres::{Client, NoTls};

const MAX_DBS: i64 = 2;
type Res<T> = Result<T, StatusCode>;
fn ise<E>(_: E) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }
fn known(st: &AppState, id: &str) -> Res<()> { st.hub.get(id).map(|_| ()).ok_or(StatusCode::NOT_FOUND) }
fn password() -> String { rand::thread_rng().sample_iter(&Alphanumeric).take(24).map(char::from).collect() }

/// Koneksi admin PostgreSQL (DB_ADMIN_URL). 503 jika belum diatur.
async fn admin(st: &AppState) -> Res<Client> {
    let url = st.pg_admin.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let (client, conn) = tokio_postgres::connect(url.as_str(), NoTls).await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    tokio::spawn(async move { let _ = conn.await; });
    Ok(client)
}
fn row(st: &AppState, id: &str, did: i64) -> Res<(String, String)> {
    st.db.0.lock().unwrap().query_row("SELECT name,username FROM databases WHERE id=?1 AND server=?2", params![did, id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|_| StatusCode::NOT_FOUND)
}

pub async fn list(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<Value>> {
    known(&st, &id)?;
    let c = st.db.0.lock().unwrap();
    let mut q = c.prepare("SELECT id,name,username FROM databases WHERE server=?1 ORDER BY id").map_err(ise)?;
    let rows: Vec<Value> = q.query_map(params![id], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "username": r.get::<_, String>(2)? }))).map_err(ise)?.filter_map(|r| r.ok()).collect();
    Ok(Json(json!({ "configured": st.pg_admin.is_some(), "host": *st.db_host, "port": st.db_port, "max": MAX_DBS, "databases": rows })))
}

/// Password hanya ditampilkan sekali saat dibuat atau di-reset; tidak disimpan di panel.
pub async fn create(State(st): State<AppState>, Path(id): Path<String>) -> Res<(StatusCode, Json<Value>)> {
    known(&st, &id)?;
    let n: i64 = st.db.0.lock().unwrap().query_row("SELECT COUNT(*) FROM databases WHERE server=?1", params![id], |r| r.get(0)).map_err(ise)?;
    if n >= MAX_DBS { return Err(StatusCode::CONFLICT); }
    let pg = admin(&st).await?;
    let (name, user, pw) = (format!("db_{:08x}", rand::random::<u32>()), format!("u_{:08x}", rand::random::<u32>()), password());
    pg.batch_execute(&format!("CREATE ROLE \"{user}\" LOGIN PASSWORD '{pw}'")).await.map_err(ise)?;
    if pg.batch_execute(&format!("CREATE DATABASE \"{name}\" OWNER \"{user}\"")).await.is_err() {
        let _ = pg.batch_execute(&format!("DROP ROLE \"{user}\"")).await;
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    let _ = pg.batch_execute(&format!("REVOKE CONNECT ON DATABASE \"{name}\" FROM PUBLIC")).await;
    let did = {
        let c = st.db.0.lock().unwrap();
        c.execute("INSERT INTO databases(server,name,username) VALUES(?1,?2,?3)", params![id, name, user]).map_err(ise)?;
        c.last_insert_rowid()
    };
    Ok((StatusCode::CREATED, Json(json!({ "id": did, "name": name, "username": user, "password": pw }))))
}

pub async fn rotate(State(st): State<AppState>, Path((id, did)): Path<(String, i64)>) -> Res<Json<Value>> {
    let (_, user) = row(&st, &id, did)?;
    let (pg, pw) = (admin(&st).await?, password());
    pg.batch_execute(&format!("ALTER ROLE \"{user}\" PASSWORD '{pw}'")).await.map_err(ise)?;
    Ok(Json(json!({ "password": pw })))
}

pub async fn remove(State(st): State<AppState>, Path((id, did)): Path<(String, i64)>) -> Res<StatusCode> {
    let (name, user) = row(&st, &id, did)?;
    let pg = admin(&st).await?;
    pg.batch_execute(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)")).await.map_err(ise)?;
    pg.batch_execute(&format!("DROP ROLE IF EXISTS \"{user}\"")).await.map_err(ise)?;
    st.db.0.lock().unwrap().execute("DELETE FROM databases WHERE id=?1", params![did]).map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}
