use serde::Serialize;
use std::{collections::{HashMap, VecDeque}, sync::{Arc, Mutex}, time::Duration};
use tokio::sync::broadcast;

#[derive(Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Status { Running, Offline, Starting }

#[derive(Clone, Serialize)]
pub struct Server { pub id: String, pub name: String, pub addr: String, pub status: Status, pub cpu: f32, pub ram: u32, pub disk: u32 }

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Log { ts: String, lv: &'static str, lg: String, msg: String },
    Stats { cpu: f32, mem: f32, rx: f32, tx: f32, up: u64 },
    Status { status: Status },
}

pub struct Entry { pub info: Server, pub tx: broadcast::Sender<Event>, pub logs: VecDeque<Event> }
pub struct Hub { map: Mutex<HashMap<String, Entry>> }

pub fn now() -> String { chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true) }

impl Hub {
    pub fn demo() -> Vec<Server> {
        let mk = |id: &str, name: &str, port: u16, status, ram, disk| Server { id: id.into(), name: name.into(), addr: format!("node-1.example.com:{port}"), status, cpu: 0.0, ram, disk };
        vec![mk("example-bot", "Example Bot", 25565, Status::Offline, 0, 838), mk("lavalink", "Lavalink", 2333, Status::Running, 419, 108)]
    }
    pub fn new(list: Vec<Server>) -> Self {
        Hub { map: Mutex::new(list.into_iter().map(|s| (s.id.clone(), Entry { info: s, tx: broadcast::channel(256).0, logs: VecDeque::new() })).collect()) }
    }
    pub fn add(&self, s: Server) { self.map.lock().unwrap().insert(s.id.clone(), Entry { info: s, tx: broadcast::channel(256).0, logs: VecDeque::new() }); }
    pub fn rename(&self, id: &str, name: &str) { if let Some(e) = self.map.lock().unwrap().get_mut(id) { e.info.name = name.to_string(); } }
    pub fn set_addr(&self, id: &str, addr: &str) { if let Some(e) = self.map.lock().unwrap().get_mut(id) { e.info.addr = addr.to_string(); } }
    pub fn list(&self) -> Vec<Server> {
        let mut v: Vec<Server> = self.map.lock().unwrap().values().map(|e| e.info.clone()).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
    pub fn get(&self, id: &str) -> Option<Server> { self.map.lock().unwrap().get(id).map(|e| e.info.clone()) }
    pub fn status(&self, id: &str) -> Option<Status> { self.map.lock().unwrap().get(id).map(|e| e.info.status) }
    pub fn emit(&self, id: &str, ev: Event) {
        let mut m = self.map.lock().unwrap();
        let Some(e) = m.get_mut(id) else { return };
        match &ev {
            Event::Log { .. } => { e.logs.push_back(ev.clone()); if e.logs.len() > 200 { e.logs.pop_front(); } }
            Event::Stats { cpu, mem, .. } => { e.info.cpu = *cpu; e.info.ram = *mem as u32; }
            _ => {}
        }
        let _ = e.tx.send(ev);
    }
    pub fn set_status(&self, id: &str, s: Status) -> bool {
        let ok = { let mut m = self.map.lock().unwrap(); m.get_mut(id).map(|e| e.info.status = s).is_some() };
        if ok { self.emit(id, Event::Status { status: s }); }
        ok
    }
    pub fn subscribe(&self, id: &str) -> Option<(broadcast::Receiver<Event>, Vec<Event>)> {
        let m = self.map.lock().unwrap();
        m.get(id).map(|e| (e.tx.subscribe(), e.logs.iter().cloned().collect()))
    }
}

const LOGS: [(&str, &str, &str); 4] = [
    ("INFO", "app.Launcher", "No active profile set, falling back to default"),
    ("WARN", "app.net.Pool", "Buffer pool was not set, the default pool will be used"),
    ("INFO", "app.gc.Monitor", "GC monitoring enabled, reporting every 2 minutes"),
    ("ERROR", "app.player.Player", "Track failed to load: connection reset"),
];

/// Simulasi statistik dan log. Ganti dengan data asli dari Docker.
pub fn spawn_sim(hub: Arc<Hub>) {
    for s in hub.list() {
        let (hub, id) = (hub.clone(), s.id);
        tokio::spawn(async move {
            let (mut up, mut tick) = (0u64, tokio::time::interval(Duration::from_secs(1)));
            loop {
                tick.tick().await;
                if hub.status(&id) != Some(Status::Running) { up = 0; continue; }
                up += 1;
                let burst = rand::random::<f32>() < 0.2;
                hub.emit(&id, Event::Stats { cpu: 1.0 + rand::random::<f32>() * 3.0, mem: 235.0 + rand::random::<f32>() * 12.0, rx: if burst { rand::random::<f32>() * 900.0 } else { 0.0 }, tx: if burst { rand::random::<f32>() * 400.0 } else { 0.0 }, up });
                if up % 2 == 0 {
                    let (lv, lg, msg) = LOGS[(rand::random::<f32>() * LOGS.len() as f32) as usize % LOGS.len()];
                    hub.emit(&id, Event::Log { ts: now(), lv, lg: lg.into(), msg: msg.into() });
                }
            }
        });
    }
}
