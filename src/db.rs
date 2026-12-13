use rusqlite::{params, Connection};
use std::{sync::Mutex, time::{SystemTime, UNIX_EPOCH}};

pub struct Db(pub Mutex<Connection>);

const SCHEMA: &str = "
PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS activity(id INTEGER PRIMARY KEY, server TEXT NOT NULL, event TEXT NOT NULL, actor TEXT NOT NULL, at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS activity_server ON activity(server, id DESC);
CREATE TABLE IF NOT EXISTS settings(server TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS subusers(id INTEGER PRIMARY KEY, server TEXT NOT NULL, email TEXT NOT NULL, perms TEXT NOT NULL, UNIQUE(server, email));
CREATE TABLE IF NOT EXISTS schedules(id INTEGER PRIMARY KEY, server TEXT NOT NULL, name TEXT NOT NULL, cron TEXT NOT NULL, enabled INTEGER NOT NULL, tasks TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS startup(server TEXT PRIMARY KEY, command TEXT NOT NULL, vars TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS ports(id INTEGER PRIMARY KEY, server TEXT NOT NULL, host_port INTEGER NOT NULL UNIQUE, container_port INTEGER NOT NULL, is_primary INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS software(server TEXT PRIMARY KEY, image TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS databases(id INTEGER PRIMARY KEY, server TEXT NOT NULL, name TEXT NOT NULL UNIQUE, username TEXT NOT NULL UNIQUE);
";

impl Db {
    pub fn open(path: &str) -> Self {
        let c = Connection::open(path).expect("Tidak bisa membuka database");
        c.execute_batch(SCHEMA).expect("Skema database gagal dibuat");
        Db(Mutex::new(c))
    }
    pub fn log(&self, server: &str, event: &str, actor: &str) {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let _ = self.0.lock().unwrap().execute("INSERT INTO activity(server,event,actor,at) VALUES(?1,?2,?3,?4)", params![server, event, actor, at]);
    }
    pub fn names(&self) -> Vec<(String, String)> {
        let c = self.0.lock().unwrap();
        let mut q = c.prepare("SELECT server,name FROM settings").unwrap();
        let v: Vec<(String, String)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().filter_map(|r| r.ok()).collect();
        v
    }
}
