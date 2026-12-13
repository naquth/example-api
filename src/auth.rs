use crate::AppState;
use argon2::{password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString}, Argon2};
use axum::{extract::{Request, State}, http::{header, HeaderMap, StatusCode}, middleware::Next, response::{IntoResponse, Response}, Json};
use rand::{distributions::Alphanumeric, Rng};
use serde::Deserialize;
use serde_json::json;

pub fn hash(pw: &str) -> String {
    Argon2::default().hash_password(pw.as_bytes(), &SaltString::generate(&mut OsRng)).unwrap().to_string()
}
fn verify(hash: &str, pw: &str) -> bool {
    PasswordHash::new(hash).map(|p| Argon2::default().verify_password(pw.as_bytes(), &p).is_ok()).unwrap_or(false)
}
fn token() -> String { rand::thread_rng().sample_iter(&Alphanumeric).take(48).map(char::from).collect() }
fn sid(h: &HeaderMap) -> Option<String> {
    h.get(header::COOKIE)?.to_str().ok()?.split(';').find_map(|c| c.trim().strip_prefix("sid=").map(String::from))
}
pub fn session_email(st: &AppState, h: &HeaderMap) -> Option<String> { st.sessions.lock().unwrap().get(&sid(h)?).cloned() }
fn cookie(st: &AppState, v: &str, age: u32) -> String {
    format!("sid={v}; HttpOnly; Path=/; SameSite=Lax; Max-Age={age}{}", if st.secure { "; Secure" } else { "" })
}

pub async fn require_auth(State(st): State<AppState>, req: Request, next: Next) -> Response {
    if session_email(&st, req.headers()).is_some() { next.run(req).await } else { StatusCode::UNAUTHORIZED.into_response() }
}

#[derive(Deserialize)]
pub struct Login { email: String, password: String }

pub async fn login(State(st): State<AppState>, Json(b): Json<Login>) -> Response {
    let hash = st.admin_hash.clone();
    let pw = b.password.clone();
    let pw_ok = tokio::task::spawn_blocking(move || verify(&hash, &pw)).await.unwrap_or(false);
    if !(pw_ok && b.email == *st.admin_email) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Email atau password salah." }))).into_response();
    }
    let t = token();
    st.sessions.lock().unwrap().insert(t.clone(), b.email.clone());
    ([(header::SET_COOKIE, cookie(&st, &t, 604_800))], Json(json!({ "email": b.email }))).into_response()
}

pub async fn logout(State(st): State<AppState>, h: HeaderMap) -> Response {
    if let Some(s) = sid(&h) { st.sessions.lock().unwrap().remove(&s); }
    ([(header::SET_COOKIE, cookie(&st, "", 0))], StatusCode::NO_CONTENT).into_response()
}

pub async fn me(State(st): State<AppState>, h: HeaderMap) -> Response {
    Json(json!({ "email": session_email(&st, &h) })).into_response()
}
