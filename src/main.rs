mod auth;
mod databases;
mod db;
mod manage;
mod scheduler;
mod startup;
mod backups;
mod create;
mod docker;
mod files;
mod hub;
mod routes;
use axum::{extract::DefaultBodyLimit, http::{header, HeaderValue, Method}, middleware, routing::{delete, get, post, put}, Router};
use std::{collections::HashMap, env, path::PathBuf, sync::{Arc, Mutex}};
use tower_http::cors::CorsLayer;

#[derive(Clone)]
pub struct AppState {
    pub hub: Arc<hub::Hub>,
    pub sessions: Arc<Mutex<HashMap<String, String>>>,
    pub admin_email: Arc<String>,
    pub admin_hash: Arc<String>,
    pub origin: Arc<String>,
    pub secure: bool,
    pub rt: Option<Arc<docker::Runtime>>,
    pub defs: docker::Defs,
    pub servers_file: Arc<String>,
    pub data_dir: Arc<PathBuf>,
    pub backup_dir: Arc<PathBuf>,
    pub db: Arc<db::Db>,
    pub public_host: Arc<String>,
    pub pg_admin: Option<Arc<String>>,
    pub db_host: Arc<String>,
    pub db_port: u16,
}

#[tokio::main]
async fn main() {
    let get_env = |k: &str, d: &str| env::var(k).unwrap_or_else(|_| d.to_string());
    let pw = env::var("ADMIN_PASSWORD").unwrap_or_else(|_| { eprintln!("PERINGATAN: ADMIN_PASSWORD belum diatur, memakai password contoh."); "changeme123".into() });
    let origin = get_env("FRONTEND_ORIGIN", "http://localhost:5173");
    let public_host = get_env("PUBLIC_HOST", "localhost");
    let db_host = get_env("DB_PUBLIC_HOST", &public_host);
    let data_dir = PathBuf::from(get_env("DATA_DIR", "./data"));
    std::fs::create_dir_all(&data_dir).expect("Tidak bisa membuat DATA_DIR");
    let data_dir = data_dir.canonicalize().expect("DATA_DIR tidak valid"); // Docker butuh path absolut
    let backup_dir = PathBuf::from(get_env("BACKUP_DIR", "./backups"));
    std::fs::create_dir_all(&backup_dir).expect("Tidak bisa membuat BACKUP_DIR");
    let backup_dir = backup_dir.canonicalize().expect("BACKUP_DIR tidak valid");

    let servers_file = get_env("SERVERS_FILE", "servers.json");
    // RUNTIME=docker -> server nyata dari servers.json; selain itu -> simulasi.
    let docker_mode = env::var("RUNTIME").map(|v| v == "docker").unwrap_or(false);
    let (list, defs, rt): (Vec<hub::Server>, Vec<docker::Def>, Option<Arc<docker::Runtime>>) = if docker_mode {
        let defs = docker::load_defs(&servers_file);
        let host = public_host.clone();
        let list = defs.iter().map(|d| hub::Server { id: d.id.clone(), name: d.name.clone(), addr: format!("{host}:{}", d.host_port), status: hub::Status::Offline, cpu: 0.0, ram: 0, disk: 0 }).collect();
        let rt = Arc::new(docker::Runtime::new(data_dir.clone()).expect("Tidak bisa terhubung ke Docker"));
        (list, defs, Some(rt))
    } else {
        (hub::Hub::demo(), Vec::new(), None)
    };
    let hub = Arc::new(hub::Hub::new(list));
    let db = Arc::new(db::Db::open(&get_env("DB_PATH", "./panel.db")));
    for (id, name) in db.names() { hub.rename(&id, &name); }
    match &rt { Some(rt) => rt.clone().adopt(hub.clone(), &defs).await, None => hub::spawn_sim(hub.clone()) }

    let st = AppState {
        hub, sessions: Default::default(), admin_email: Arc::new(get_env("ADMIN_EMAIL", "user@example.com")), admin_hash: Arc::new(auth::hash(&pw)),
        origin: Arc::new(origin.clone()), secure: env::var("SECURE_COOKIE").is_ok(), rt, data_dir: Arc::new(data_dir), backup_dir: Arc::new(backup_dir), db, public_host: Arc::new(public_host),
        pg_admin: env::var("DB_ADMIN_URL").ok().map(Arc::new), db_host: Arc::new(db_host), db_port: get_env("DB_PORT", "5432").parse().unwrap_or(5432), defs: docker::Defs::new(defs), servers_file: Arc::new(servers_file),
    };

    startup::seed_ports(&st);
    scheduler::spawn(st.clone());
    let api = Router::new()
        .route("/me", get(auth::me))
        .route("/servers", get(routes::list).post(create::create))
        .route("/servers/:id", get(routes::one))
        .route("/servers/:id/power", post(routes::power))
        .route("/servers/:id/ws", get(routes::ws))
        .route("/servers/:id/backups", get(backups::list).post(backups::create))
        .route("/servers/:id/backups/:bid", delete(backups::remove))
        .route("/servers/:id/backups/:bid/lock", post(backups::lock))
        .route("/servers/:id/backups/:bid/restore", post(backups::restore))
        .route("/servers/:id/backups/:bid/download", get(backups::download))
        .route("/servers/:id/activity", get(manage::activity))
        .route("/servers/:id/settings", get(manage::settings).put(manage::set_settings))
        .route("/servers/:id/users", get(manage::users).post(manage::add_user))
        .route("/servers/:id/users/:uid", put(manage::set_perms).delete(manage::del_user))
        .route("/servers/:id/schedules", get(manage::schedules).post(manage::add_sched))
        .route("/servers/:id/schedules/:sid", put(manage::set_sched).delete(manage::del_sched))
        .route("/servers/:id/startup", get(startup::startup).put(startup::set_startup))
        .route("/servers/:id/network", get(startup::network).post(startup::add_port))
        .route("/servers/:id/network/:pid", delete(startup::del_port))
        .route("/servers/:id/network/:pid/primary", post(startup::set_primary))
        .route("/servers/:id/databases", get(databases::list).post(databases::create))
        .route("/servers/:id/databases/:did", delete(databases::remove))
        .route("/servers/:id/databases/:did/password", post(databases::rotate))
        .route("/servers/:id/software", get(startup::software).put(startup::set_software))
        .route("/servers/:id/files", get(files::list))
        .route("/servers/:id/files/content", get(files::read).put(files::write).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/servers/:id/files/mkdir", post(files::mkdir))
        .route("/servers/:id/files/delete", post(files::delete))
        .route("/servers/:id/files/op", post(files::op))
        .route("/servers/:id/files/pull", post(files::pull))
        .route("/servers/:id/files/download", get(files::download))
        .route_layer(middleware::from_fn_with_state(st.clone(), manage::audit))
        .route_layer(middleware::from_fn_with_state(st.clone(), auth::require_auth));
    let cors = CorsLayer::new()
        .allow_origin(origin.parse::<HeaderValue>().expect("FRONTEND_ORIGIN tidak valid"))
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE]);
    let app = Router::new()
        .route("/api/health", get(|| async { "ok" }))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/logout", post(auth::logout))
        .nest("/api", api)
        .layer(cors)
        .with_state(st);

    let addr = get_env("BIND", "127.0.0.1:8080");
    println!("Example API berjalan di http://{addr} (mode: {})", if docker_mode { "docker" } else { "simulasi" });
    axum::serve(tokio::net::TcpListener::bind(&addr).await.unwrap(), app).await.unwrap();
}
