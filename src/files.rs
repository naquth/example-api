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

#[derive(Deserialize)]
pub struct Op { action: String, path: String, #[serde(default)] to: String, #[serde(default)] mode: u32 }

const MAX_EXTRACT: u64 = 1024 * 1024 * 1024;

fn copy_all(from: &FsPath, to: &FsPath) -> std::io::Result<()> {
    let m = std::fs::symlink_metadata(from)?;
    if m.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(from)? { let e = e?; copy_all(&e.path(), &to.join(e.file_name()))?; }
    } else if m.is_file() {
        std::fs::copy(from, to)?;
    }
    Ok(()) // symlink dilewati
}

fn compress(src: &FsPath, out: &FsPath) -> std::io::Result<()> {
    let name = src.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    let file = std::fs::File::create(out)?;
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::default()));
    tar.follow_symlinks(false);
    if src.is_dir() { tar.append_dir_all(name, src)?; } else { tar.append_path_with_name(src, name)?; }
    tar.into_inner()?.finish()?;
    Ok(())
}

fn unzip(src: &FsPath, dest: &FsPath) -> std::io::Result<()> {
    let mut ar = zip::ZipArchive::new(std::fs::File::open(src)?)?;
    let mut left = MAX_EXTRACT;
    for i in 0..ar.len() {
        let f = ar.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { continue }; // tolak path keluar folder
        if f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) { continue; } // tolak symlink
        let out = dest.join(rel);
        if f.is_dir() { std::fs::create_dir_all(&out)?; continue; }
        if let Some(p) = out.parent() { std::fs::create_dir_all(p)?; }
        let mut limited = std::io::Read::take(f, left + 1);
        let n = std::io::copy(&mut limited, &mut std::fs::File::create(&out)?)?;
        if n > left { return Err(std::io::Error::new(std::io::ErrorKind::Other, "arsip terlalu besar")); }
        left -= n;
    }
    Ok(())
}

/// Hanya alamat publik, supaya fitur ambil-URL tidak bisa menjangkau jaringan internal.
fn public(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => { let o = v.octets(); !(v.is_private() || v.is_loopback() || v.is_link_local() || v.is_multicast() || v.is_broadcast() || o[0] == 0 || o[0] >= 240 || (o[0] == 100 && (64..128).contains(&o[1]))) }
        std::net::IpAddr::V6(v) => (v.segments()[0] & 0xe000) == 0x2000,
    }
}

#[derive(Deserialize)]
pub struct Pull { url: String, path: String }

pub async fn pull(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<Pull>) -> Res<StatusCode> {
    let to = safe(&root(&st, &id).await?, &b.path).await?;
    if std::fs::symlink_metadata(&to).is_ok() { return Err(StatusCode::CONFLICT); }
    let (scheme, rest) = b.url.split_once("://").ok_or(StatusCode::BAD_REQUEST)?;
    let default_port = match scheme { "https" => 443u16, "http" => 80, _ => return Err(StatusCode::BAD_REQUEST) };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    if auth.contains(['@', '[', '\\']) { return Err(StatusCode::BAD_REQUEST); }
    let (host, port) = match auth.split_once(':') { Some((h, p)) => (h, p.parse().map_err(|_| StatusCode::BAD_REQUEST)?), None => (auth, default_port) };
    let ips: Vec<_> = tokio::net::lookup_host((host, port)).await.map_err(|_| StatusCode::BAD_REQUEST)?.map(|a| a.ip()).collect();
    if ips.is_empty() || !ips.iter().all(|i| public(*i)) { return Err(StatusCode::FORBIDDEN); }
    // IP dikunci dan redirect tidak diikuti.
    let out = tokio::process::Command::new("curl")
        .args(["-q", "-fsS", "--globoff", "--noproxy", "*", "--max-time", "300", "--max-filesize", "536870912", "--proto", "=http,https"])
        .arg("--resolve").arg(format!("{host}:{port}:{}", ips[0]))
        .arg("-o").arg(&to).arg("-w").arg("%{http_code}").arg("--url").arg(&b.url)
        .output().await.map_err(ise)?;
    if !out.status.success() || !out.stdout.starts_with(b"2") {
        let _ = tokio::fs::remove_file(&to).await;
        return Err(StatusCode::BAD_GATEWAY);
    }
    Ok(StatusCode::NO_CONTENT)
}

fn extract(src: &FsPath, dest: &FsPath) -> std::io::Result<()> {
    std::fs::create_dir(dest)?;
    if src.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) { return unzip(src, dest); }
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(src)?));
    let mut total = 0u64;
    for entry in ar.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) { continue; } // tolak symlink/hardlink
        total = total.saturating_add(entry.size());
        if total > MAX_EXTRACT { return Err(std::io::Error::new(std::io::ErrorKind::Other, "arsip terlalu besar")); }
        entry.unpack_in(dest)?; // menolak path yang keluar dari dest
    }
    Ok(())
}

/// Rename/pindah, salin, chmod, kompres, dan ekstrak.
pub async fn op(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<Op>) -> Res<StatusCode> {
    let r = root(&st, &id).await?;
    let base = tokio::fs::canonicalize(&r).await.map_err(ise)?;
    let from = safe(&r, &b.path).await?;
    if from == base { return Err(StatusCode::BAD_REQUEST); }
    if !from.exists() { return Err(StatusCode::NOT_FOUND); }
    let to = if b.action == "chmod" { None } else {
        if b.to.is_empty() { return Err(StatusCode::BAD_REQUEST); }
        let t = safe(&r, &b.to).await?;
        if std::fs::symlink_metadata(&t).is_ok() { return Err(StatusCode::CONFLICT); }
        if t.starts_with(&from) { return Err(StatusCode::BAD_REQUEST); }
        Some(t)
    };
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        match (b.action.as_str(), to) {
            ("chmod", _) => std::fs::set_permissions(&from, std::fs::Permissions::from_mode(b.mode & 0o777)),
            ("move", Some(t)) => std::fs::rename(&from, &t),
            ("copy", Some(t)) => copy_all(&from, &t),
            ("compress", Some(t)) => compress(&from, &t),
            ("extract", Some(t)) => extract(&from, &t),
            _ => Err(std::io::ErrorKind::InvalidInput.into()),
        }
    }).await.map_err(ise)?.map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn download(State(st): State<AppState>, Path(id): Path<String>, Query(q): Query<Q>) -> Res {
    let f = safe(&root(&st, &id).await?, &q.path).await?;
    if !tokio::fs::metadata(&f).await.map_err(|_| StatusCode::NOT_FOUND)?.is_file() { return Err(StatusCode::BAD_REQUEST); }
    let name: String = f.file_name().map(|n| n.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()).unwrap_or_default();
    let file = tokio::fs::File::open(&f).await.map_err(ise)?;
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok(([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], body).into_response())
}
