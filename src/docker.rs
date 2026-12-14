use crate::hub::{now, Event, Hub, Status};
use bollard::{
    container::{AttachContainerOptions, AttachContainerResults, Config, CreateContainerOptions, InspectContainerOptions, LogsOptions, RemoveContainerOptions, StartContainerOptions, StatsOptions, StopContainerOptions},
    errors::Error,
    image::CreateImageOptions,
    models::{HostConfig, PortBinding},
    Docker,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, pin::Pin, sync::Arc, time::Instant};
use tokio::{io::{AsyncWrite, AsyncWriteExt}, sync::Mutex};

#[derive(Clone, Serialize, Deserialize)]
pub struct Def {
    pub id: String,
    pub name: String,
    pub image: String,
    #[serde(default = "d_mem")] pub memory_mb: i64,
    #[serde(default)] pub cpus: f64,
    // "host" = memakai jaringan HP/host langsung (berguna jika bridge Docker tidak punya internet).
    #[serde(default)] pub network_mode: Option<String>,
    pub host_port: u16,
    pub container_port: u16,
    #[serde(default = "d_mount")] pub mount: String,
    #[serde(default)] pub env: Vec<String>,
    #[serde(default)] pub cmd: Option<Vec<String>>,
    #[serde(default)] pub versions: Vec<Version>,
    // Diisi dari database saat server dinyalakan (lihat startup::effective).
    #[serde(skip)] pub ports: Vec<(u16, u16)>,
    #[serde(skip)] pub startup: Option<String>,
    #[serde(skip)] pub vars: Vec<(String, String)>,
}
impl Def {
    fn effective_cmd(&self) -> Option<Vec<String>> {
        match &self.startup {
            Some(s) => { let mut c = s.clone(); for (k, v) in &self.vars { c = c.replace(&format!("{{{{{k}}}}}"), v); } Some(vec!["sh".into(), "-c".into(), c]) }
            None => self.cmd.clone(),
        }
    }
    fn effective_env(&self) -> Vec<String> { let mut e = self.env.clone(); e.extend(self.vars.iter().map(|(k, v)| format!("{k}={v}"))); e }
}
/// Daftar definisi server yang bisa bertambah saat API berjalan (tombol "Buat server").
#[derive(Clone)]
pub struct Defs(pub Arc<std::sync::RwLock<HashMap<String, Def>>>);
impl Defs {
    pub fn new(v: Vec<Def>) -> Self { Defs(Arc::new(std::sync::RwLock::new(v.into_iter().map(|d| (d.id.clone(), d)).collect()))) }
    pub fn get(&self, id: &str) -> Option<Def> { self.0.read().unwrap().get(id).cloned() }
}
fn d_mem() -> i64 { 1024 }
fn d_mount() -> String { "/data".into() }

/// Versi software yang boleh dipilih (daftar image di servers.json).
#[derive(Clone, Serialize, Deserialize)]
pub struct Version { pub label: String, pub image: String, #[serde(default)] pub description: String }

pub fn load_defs(path: &str) -> Vec<Def> {
    let raw = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("File {path} tidak ditemukan. Salin servers.example.json menjadi servers.json"));
    let v: Vec<Def> = serde_json::from_str(&raw).expect("servers.json tidak valid");
    for d in &v { assert!(!d.id.is_empty() && d.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "id server hanya boleh a-z, 0-9, dan -: {}", d.id); }
    v
}

type Stdin = Pin<Box<dyn AsyncWrite + Send>>;
pub struct Runtime { docker: Docker, data_dir: PathBuf, stdin: Mutex<HashMap<String, Stdin>> }

fn cname(id: &str) -> String { format!("example-{id}") }
fn level(l: &str) -> &'static str {
    let u = l.to_uppercase();
    if u.contains("ERROR") || u.contains("SEVERE") || u.contains("FATAL") { "ERROR" } else if u.contains("WARN") { "WARN" } else { "INFO" }
}
fn strip_ansi(s: &str) -> String {
    let (mut o, mut it) = (String::new(), s.chars());
    while let Some(c) = it.next() { if c == '\x1b' { for n in it.by_ref() { if n.is_ascii_alphabetic() { break; } } } else { o.push(c); } }
    o
}

impl Runtime {
    pub fn new(data_dir: PathBuf) -> Result<Self, Error> {
        Ok(Self { docker: Docker::connect_with_local_defaults()?, data_dir, stdin: Mutex::new(HashMap::new()) })
    }
    async fn is_running(&self, id: &str) -> bool {
        self.docker.inspect_container(&cname(id), None::<InspectContainerOptions>).await.ok().and_then(|i| i.state).and_then(|s| s.running).unwrap_or(false)
    }
    async fn ensure(&self, d: &Def) -> Result<(), Error> {
        let name = cname(&d.id);
        let (cmd, env) = (d.effective_cmd(), d.effective_env());
        let key = format!("{}|{:?}|{:?}|{:?}|{}|{}|{}|{:?}", d.image, cmd, env, d.ports, d.memory_mb, d.cpus, d.mount, d.network_mode);
        if let Ok(info) = self.docker.inspect_container(&name, None::<InspectContainerOptions>).await {
            let cur = info.config.and_then(|c| c.labels).and_then(|l| l.get("example.cfg").cloned());
            if cur.as_deref() == Some(key.as_str()) { return Ok(()); }
            // Konfigurasi berubah (startup/port): buat ulang container. Data aman di folder yang di-mount.
            self.docker.remove_container(&name, None::<RemoveContainerOptions>).await?;
        }
        let mut pull = Box::pin(self.docker.create_image(Some(CreateImageOptions { from_image: d.image.as_str(), ..Default::default() }), None, None));
        while let Some(r) = pull.next().await { r?; }
        let dir = self.data_dir.join(&d.id);
        let _ = tokio::fs::create_dir_all(&dir).await;
        let mut exposed: HashMap<String, HashMap<(), ()>> = HashMap::new();
        let mut binds: HashMap<String, Vec<PortBinding>> = HashMap::new();
        let host_net = d.network_mode.as_deref() == Some("host");
        for (h, c) in d.ports.iter().filter(|_| !host_net) {
            let k = format!("{c}/tcp");
            exposed.insert(k.clone(), HashMap::new());
            binds.entry(k).or_default().push(PortBinding { host_ip: Some("0.0.0.0".into()), host_port: Some(h.to_string()) });
        }
        let cfg = Config {
            image: Some(d.image.clone()), env: Some(env), cmd,
            open_stdin: Some(true), attach_stdin: Some(true), tty: Some(false),
            labels: Some(HashMap::from([("example.cfg".to_string(), key)])),
            exposed_ports: Some(exposed),
            host_config: Some(HostConfig {
                memory: Some(d.memory_mb * 1024 * 1024),
                nano_cpus: (d.cpus > 0.0).then(|| (d.cpus * 1e9) as i64),
                network_mode: d.network_mode.clone(),
                port_bindings: Some(binds.into_iter().map(|(k, v)| (k, Some(v))).collect()),
                binds: Some(vec![format!("{}:{}", dir.display(), d.mount)]),
                ..Default::default()
            }),
            ..Default::default()
        };
        self.docker.create_container(Some(CreateContainerOptions { name: name.as_str(), platform: None }), cfg).await?;
        Ok(())
    }
    /// Pasang ulang pemantauan untuk container yang sudah berjalan saat API dinyalakan.
    pub async fn adopt(self: Arc<Self>, hub: Arc<Hub>, defs: &[Def]) {
        for d in defs {
            if self.is_running(&d.id).await { hub.set_status(&d.id, Status::Running); self.clone().watch(hub.clone(), d.id.clone(), "100"); }
        }
    }
    async fn start(self: Arc<Self>, hub: &Arc<Hub>, d: &Def) -> Result<(), Error> {
        self.ensure(d).await?;
        self.docker.start_container(&cname(&d.id), None::<StartContainerOptions<String>>).await?;
        self.clone().watch(hub.clone(), d.id.clone(), "0");
        hub.set_status(&d.id, Status::Running);
        Ok(())
    }
    // Sinyal berhenti dikirim dulu; jika program mengabaikannya, Docker mematikan paksa setelah 5 detik.
    // Kegagalan dilaporkan ke konsol (sebelumnya diabaikan sehingga status bisa Offline padahal container masih jalan).
    async fn stop(&self, d: &Def) -> Result<(), Error> {
        match self.docker.stop_container(&cname(&d.id), Some(StopContainerOptions { t: 5 })).await {
            Ok(_) => Ok(()),
            Err(Error::DockerResponseServerError { status_code: 304 | 404, .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }
    pub async fn power(self: Arc<Self>, hub: Arc<Hub>, d: Def, action: String) {
        let r = match action.as_str() {
            "stop" => self.stop(&d).await.map(|_| { hub.set_status(&d.id, Status::Offline); }),
            "restart" => match self.stop(&d).await { Ok(_) => self.clone().start(&hub, &d).await, Err(e) => Err(e) },
            _ => self.clone().start(&hub, &d).await,
        };
        if let Err(e) = r {
            hub.emit(&d.id, Event::Log { ts: now(), lv: "ERROR", lg: "panel".into(), msg: format!("Gagal menjalankan perintah: {e}") });
            let s = if self.is_running(&d.id).await { Status::Running } else { Status::Offline };
            hub.set_status(&d.id, s);
        }
    }
    pub async fn send(&self, id: &str, line: &str) -> bool {
        match self.stdin.lock().await.get_mut(id) {
            Some(w) => w.write_all(format!("{line}\n").as_bytes()).await.is_ok() && w.flush().await.is_ok(),
            None => false,
        }
    }
    fn watch(self: Arc<Self>, hub: Arc<Hub>, id: String, tail: &'static str) {
        // Log: berakhir saat container berhenti, lalu status jadi Offline.
        { let (rt, hub, id) = (self.clone(), hub.clone(), id.clone());
          tokio::spawn(async move {
            let name = cname(&id);
            let mut s = Box::pin(rt.docker.logs(&name, Some(LogsOptions::<String> { follow: true, stdout: true, stderr: true, tail: tail.to_string(), ..Default::default() })));
            while let Some(Ok(o)) = s.next().await {
                for l in strip_ansi(&String::from_utf8_lossy(&o.into_bytes())).lines() {
                    hub.emit(&id, Event::Log { ts: now(), lv: level(l), lg: "container".into(), msg: l.to_string() });
                }
            }
            if !rt.is_running(&id).await { hub.set_status(&id, Status::Offline); }
        }); }
        // Statistik: CPU, memori, dan selisih jaringan per detik.
        { let (rt, hub, id) = (self.clone(), hub.clone(), id.clone());
          tokio::spawn(async move {
            let name = cname(&id);
            let started = Instant::now(); let t0 = rt.docker.inspect_container(&name, None::<InspectContainerOptions>).await.ok().and_then(|i| i.state).and_then(|s| s.started_at).and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok());
            let mut prev: Option<(u64, u64)> = None;
            let mut s = Box::pin(rt.docker.stats(&name, Some(StatsOptions { stream: true, one_shot: false })));
            while let Some(Ok(st)) = s.next().await {
                let cpu_d = st.cpu_stats.cpu_usage.total_usage.saturating_sub(st.precpu_stats.cpu_usage.total_usage) as f64;
                let sys_d = st.cpu_stats.system_cpu_usage.unwrap_or(0).saturating_sub(st.precpu_stats.system_cpu_usage.unwrap_or(0)) as f64;
                let cpu = if sys_d > 0.0 { (cpu_d / sys_d * st.cpu_stats.online_cpus.unwrap_or(1) as f64 * 100.0) as f32 } else { 0.0 };
                let mem = (st.memory_stats.usage.unwrap_or(0) as f64 / 1_048_576.0) as f32;
                let (rx, tx) = st.networks.map(|n| n.values().fold((0u64, 0u64), |a, v| (a.0 + v.rx_bytes, a.1 + v.tx_bytes))).unwrap_or((0, 0));
                let (drx, dtx) = prev.map(|(a, b)| (rx.saturating_sub(a), tx.saturating_sub(b))).unwrap_or((0, 0));
                prev = Some((rx, tx));
                hub.emit(&id, Event::Stats { cpu, mem, rx: drx as f32, tx: dtx as f32, up: t0.map(|t| chrono::Utc::now().signed_duration_since(t).num_seconds().max(0) as u64).unwrap_or_else(|| started.elapsed().as_secs()) });
            }
        }); }
        // Stdin: dipakai untuk mengirim command dari konsol.
        tokio::spawn(async move {
            let name = cname(&id);
            let Ok(r) = self.docker.attach_container(&name, Some(AttachContainerOptions::<String> { stdin: Some(true), stream: Some(true), ..Default::default() })).await else { return };
            let AttachContainerResults { mut output, input } = r;
            self.stdin.lock().await.insert(id.clone(), input);
            while output.next().await.is_some() {}
            self.stdin.lock().await.remove(&id);
        });
    }
}
