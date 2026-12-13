use crate::{backups, hub::Status, manage::{parse_cron, Task}, routes, AppState};
use chrono::{DateTime, Utc};
use std::time::Duration;

/// Memeriksa jadwal tiap menit (waktu UTC) dan menjalankan tugasnya.
pub fn spawn(st: AppState) {
    tokio::spawn(async move {
        loop {
            let now = Utc::now().timestamp();
            tokio::time::sleep(Duration::from_secs((60 - now % 60) as u64)).await;
            let minute = (Utc::now().timestamp() + 30) / 60 * 60; // bulatkan ke menit terdekat
            if let Some(m) = DateTime::<Utc>::from_timestamp(minute, 0) { tick(&st, m).await; }
        }
    });
}

async fn tick(st: &AppState, m: DateTime<Utc>) {
    let rows: Vec<(String, String, String, String)> = {
        let c = st.db.0.lock().unwrap();
        let mut q = c.prepare("SELECT server,name,cron,tasks FROM schedules WHERE enabled=1").unwrap();
        let v: Vec<_> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().filter_map(|r| r.ok()).collect();
        v
    };
    for (server, name, cron, tasks) in rows {
        let Some(c) = parse_cron(&cron) else { continue };
        if !c.is_time_matching(&m).unwrap_or(false) { continue; }
        let Ok(tasks) = serde_json::from_str::<Vec<Task>>(&tasks) else { continue };
        st.db.log(&server, "schedule:run", &format!("jadwal: {name}"));
        for t in tasks { run(st, &server, &t).await; }
    }
}

async fn run(st: &AppState, id: &str, t: &Task) {
    match t.action.as_str() {
        "Power" => power(st, id, &t.payload),
        "Command" => routes::run_cmd(st, id, &t.payload).await,
        "Backup" => { if backups::make(st, id, "Backup terjadwal").await.is_err() { st.db.log(id, "schedule:backup.failed", "sistem"); } }
        _ => {}
    }
}

fn power(st: &AppState, id: &str, action: &str) {
    let target = match action { "start" | "restart" => Status::Running, "stop" => Status::Offline, _ => return };
    if let Some(rt) = &st.rt {
        let Some(def) = crate::startup::effective(st, id) else { return };
        st.hub.set_status(id, Status::Starting);
        let (rt, hub, a) = (rt.clone(), st.hub.clone(), action.to_string());
        tokio::spawn(async move { rt.power(hub, def, a).await });
    } else if st.hub.set_status(id, Status::Starting) {
        let (hub, id) = (st.hub.clone(), id.to_string());
        tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(800)).await; hub.set_status(&id, target); });
    }
}
