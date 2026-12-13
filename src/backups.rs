use crate::{hub::Status, AppState};
use axum::{body::Body, extract::{Path, State}, http::{header, StatusCode}, response::{IntoResponse, Response}, Json};
use serde::{Deserialize, Serialize};
use std::{fs::File, path::{Path as FsPath, PathBuf}, time::{SystemTime, UNIX_EPOCH}};
use tokio_util::io::ReaderStream;

const MAX_BACKUPS: usize = 5;
type Res<T = Response> = Result<T, StatusCode>;
fn ise<E>(_: E) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }

#[derive(Serialize, Deserialize, Clone)]
struct Meta { name: String, created: u64, size: u64, locked: bool }
#[derive(Serialize)]
pub struct Item { id: String, #[serde(flatten)] meta: Meta }

fn dir(st: &AppState, id: &str) -> Res<PathBuf> { st.hub.get(id).ok_or(StatusCode::NOT_FOUND)?; Ok(st.backup_dir.join(id)) }
/// ID backup dibuat server (32 hex); tolak selain itu agar tidak bisa keluar folder.
fn valid(b: &str) -> Res<()> { if b.len() == 32 && b.chars().all(|c| c.is_ascii_hexdigit()) { Ok(()) } else { Err(StatusCode::BAD_REQUEST) } }
async fn read_meta(d: &FsPath, b: &str) -> Res<Meta> {
    let s = tokio::fs::read_to_string(d.join(format!("{b}.json"))).await.map_err(|_| StatusCode::NOT_FOUND)?;
    serde_json::from_str(&s).map_err(ise)
}
async fn write_meta(d: &FsPath, b: &str, m: &Meta) -> Res<()> {
    tokio::fs::write(d.join(format!("{b}.json")), serde_json::to_vec(m).map_err(ise)?).await.map_err(ise)
}
async fn items(d: &FsPath) -> Vec<Item> {
    let mut v = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(d).await else { return v };
    while let Ok(Some(e)) = rd.next_entry().await {
        let n = e.file_name().to_string_lossy().into_owned();
        let Some(b) = n.strip_suffix(".json") else { continue };
        if let Ok(meta) = read_meta(d, b).await { v.push(Item { id: b.into(), meta }); }
    }
    v.sort_by(|a, b| b.meta.created.cmp(&a.meta.created));
    v
}

pub async fn list(State(st): State<AppState>, Path(id): Path<String>) -> Res<Json<Vec<Item>>> {
    Ok(Json(items(&dir(&st, &id)?).await))
}

#[derive(Deserialize)]
pub struct New { #[serde(default)] name: String }

pub async fn create(State(st): State<AppState>, Path(id): Path<String>, Json(b): Json<New>) -> Res<(StatusCode, Json<Item>)> {
    Ok((StatusCode::CREATED, Json(make(&st, &id, &b.name).await?)))
}

pub async fn make(st: &AppState, id: &str, name: &str) -> Res<Item> {
    let d = dir(&st, &id)?;
    tokio::fs::create_dir_all(&d).await.map_err(ise)?;
    if items(&d).await.len() >= MAX_BACKUPS { return Err(StatusCode::CONFLICT); }
    let src = st.data_dir.join(&id);
    tokio::fs::create_dir_all(&src).await.map_err(ise)?;
    let bid = format!("{:032x}", rand::random::<u128>());
    let file = d.join(format!("{bid}.tar.gz"));
    let out = file.clone();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let enc = flate2::write::GzEncoder::new(File::create(&out)?, flate2::Compression::default());
        let mut t = tar::Builder::new(enc);
        t.follow_symlinks(false); // jangan menyalin isi target symlink buatan container
        t.append_dir_all(".", &src)?;
        t.into_inner()?.finish()?;
        Ok(())
    }).await.map_err(ise)?.map_err(|e| { let _ = std::fs::remove_file(&file); ise(e) })?;
    let size = tokio::fs::metadata(&file).await.map_err(ise)?.len();
    let n = name.trim();
    let name = if n.is_empty() { "Backup manual".to_string() } else { n.chars().take(60).collect() };
    let created = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let meta = Meta { name, created, size, locked: false };
    write_meta(&d, &bid, &meta).await?;
    Ok(Item { id: bid, meta })
}

#[derive(Deserialize)]
pub struct Lock { locked: bool }

pub async fn lock(State(st): State<AppState>, Path((id, bid)): Path<(String, String)>, Json(b): Json<Lock>) -> Res<StatusCode> {
    valid(&bid)?;
    let d = dir(&st, &id)?;
    let mut m = read_meta(&d, &bid).await?;
    m.locked = b.locked;
    write_meta(&d, &bid, &m).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove(State(st): State<AppState>, Path((id, bid)): Path<(String, String)>) -> Res<StatusCode> {
    valid(&bid)?;
    let d = dir(&st, &id)?;
    if read_meta(&d, &bid).await?.locked { return Err(StatusCode::LOCKED); }
    let _ = tokio::fs::remove_file(d.join(format!("{bid}.tar.gz"))).await;
    tokio::fs::remove_file(d.join(format!("{bid}.json"))).await.map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn download(State(st): State<AppState>, Path((id, bid)): Path<(String, String)>) -> Res {
    valid(&bid)?;
    let d = dir(&st, &id)?;
    let f = tokio::fs::File::open(d.join(format!("{bid}.tar.gz"))).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let disp = format!("attachment; filename=\"{id}-{}.tar.gz\"", &bid[..8]);
    Ok(([(header::CONTENT_TYPE, "application/gzip".to_string()), (header::CONTENT_DISPOSITION, disp)], Body::from_stream(ReaderStream::new(f))).into_response())
}

/// Mengganti isi folder server dengan isi backup. Server harus mati.
pub async fn restore(State(st): State<AppState>, Path((id, bid)): Path<(String, String)>) -> Res<StatusCode> {
    valid(&bid)?;
    let d = dir(&st, &id)?;
    read_meta(&d, &bid).await?;
    if st.hub.status(&id) != Some(Status::Offline) { return Err(StatusCode::CONFLICT); }
    let (tgz, dst) = (d.join(format!("{bid}.tar.gz")), st.data_dir.join(&id));
    let tmp = st.data_dir.join(format!("{id}.restore-tmp"));
    let tmp2 = tmp.clone();
    // Ekstrak ke folder sementara dulu; data lama baru diganti jika berhasil.
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let _ = std::fs::remove_dir_all(&tmp2);
        std::fs::create_dir_all(&tmp2)?;
        tar::Archive::new(flate2::read::GzDecoder::new(File::open(&tgz)?)).unpack(&tmp2)
    }).await.map_err(ise)?.map_err(ise)?;
    let _ = tokio::fs::remove_dir_all(&dst).await;
    tokio::fs::rename(&tmp, &dst).await.map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}
