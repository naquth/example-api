use crate::AppState;
use axum::{body::Bytes, extract::{Path, Query, State}, http::{header, StatusCode}, response::{IntoResponse, Response}, Json};
use serde::{Deserialize, Serialize};
use std::{path::{Component, Path as FsPath, PathBuf}, time::UNIX_EPOCH};

const MAX_TEXT: u64 = 2 * 1024 * 1024;
type Res<T = Response> = Result<T, StatusCode>;
fn ise<E>(_: E) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }

#[derive(Deserialize)]
pub struct Q { #[serde(default)] path: String }

async fn root(st: &AppState, id: &str) -> Res<PathBuf> {
    st.hub.get(id).ok_or(StatusCode::NOT_FOUND)?;
    let r = st.data_dir.join(id);
    tokio::fs::create_dir_all(&r).await.map_err(ise)?;
    Ok(r)
}

/// Ubah path relatif dari klien menjadi path aman di dalam folder server.
/// Menolak "..", path absolut, dan symlink yang keluar dari folder.
async fn safe(root: &FsPath, rel: &str) -> Res<PathBuf> {
    let mut p = root.to_path_buf();
    for c in FsPath::new(rel).components() {
        match c { Component::Normal(s) => p.push(s), Component::CurDir => {}, _ => return Err(StatusCode::BAD_REQUEST) }
    }
    let base = tokio::fs::canonicalize(root).await.map_err(ise)?;
    let target = match tokio::fs::canonicalize(&p).await {
        Ok(t) => t,
        Err(_) => {
            let parent = p.parent().ok_or(StatusCode::BAD_REQUEST)?;
            let name = p.file_name().ok_or(StatusCode::BAD_REQUEST)?;
            tokio::fs::canonicalize(parent).await.map_err(|_| StatusCode::NOT_FOUND)?.join(name)
        }
    };
    if !target.starts_with(&base) { return Err(StatusCode::FORBIDDEN); }
    Ok(target)
}

#[derive(Serialize)]
pub struct Item { name: String, dir: bool, size: u64, modified: u64 }

pub async fn list(State(st): State<AppState>, Path(id): Path<String>, Query(q): Query<Q>) -> Res<Json<Vec<Item>>> {
    let dir = safe(&root(&st, &id).await?, &q.path).await?;
    let mut rd = tokio::fs::read_dir(&dir).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut v = Vec::new();
    while let Ok(Some(e)) = rd.next_entry().await {
        let Ok(m) = e.metadata().await else { continue };
        let modified = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        v.push(Item { name: e.file_name().to_string_lossy().into_owned(), dir: m.is_dir(), size: m.len(), modified });
    }
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.cmp(&b.name)));
    Ok(Json(v))
}

pub async fn read(State(st): State<AppState>, Path(id): Path<String>, Query(q): Query<Q>) -> Res {
    let f = safe(&root(&st, &id).await?, &q.path).await?;
    let m = tokio::fs::metadata(&f).await.map_err(|_| StatusCode::NOT_FOUND)?;
    if !m.is_file() { return Err(StatusCode::BAD_REQUEST); }
    if m.len() > MAX_TEXT { return Err(StatusCode::PAYLOAD_TOO_LARGE); }
    let text = String::from_utf8(tokio::fs::read(&f).await.map_err(ise)?).map_err(|_| StatusCode::UNSUPPORTED_MEDIA_TYPE)?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

/// Menulis (atau membuat) file. Dipakai juga untuk upload: kirim isi file mentah sebagai body.
pub async fn write(State(st): State<AppState>, Path(id): Path<String>, Query(q): Query<Q>, body: Bytes) -> Res<StatusCode> {
    if q.path.is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let f = safe(&root(&st, &id).await?, &q.path).await?;
    if tokio::fs::metadata(&f).await.map(|m| m.is_dir()).unwrap_or(false) { return Err(StatusCode::BAD_REQUEST); }
    tokio::fs::write(&f, &body).await.map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct P { path: String }

pub async fn mkdir(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<P>) -> Res<StatusCode> {
    if b.path.is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let f = safe(&root(&st, &id).await?, &b.path).await?;
    match tokio::fs::create_dir(&f).await {
        Ok(_) => Ok(StatusCode::NO_CONTENT),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(StatusCode::CONFLICT),
        Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[derive(Deserialize)]
pub struct Del { paths: Vec<String> }

pub async fn delete(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<Del>) -> Res<StatusCode> {
    if b.paths.is_empty() || b.paths.len() > 200 { return Err(StatusCode::BAD_REQUEST); }
    let r = root(&st, &id).await?;
    for p in &b.paths {
        if p.is_empty() { return Err(StatusCode::BAD_REQUEST); }
        let f = safe(&r, p).await?;
        let m = tokio::fs::metadata(&f).await.map_err(|_| StatusCode::NOT_FOUND)?;
        if m.is_dir() { tokio::fs::remove_dir_all(&f).await.map_err(ise)?; } else { tokio::fs::remove_file(&f).await.map_err(ise)?; }
    }
    Ok(StatusCode::NO_CONTENT)
}
