use crate::{
    docker::{Def, Version},
    hub::{Server, Status},
    AppState,
};
use axum::{extract::State, http::StatusCode, Json};
use rusqlite::params;
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashSet, env, fs, io, net::TcpListener, path::Path};

type Err = (StatusCode, Json<serde_json::Value>);
fn err(c: StatusCode, m: &str) -> Err { (c, Json(json!({ "error": m }))) }

#[derive(Deserialize)]
pub struct NewServer { name: String, framework: String }

/// Preset per framework: image Docker, daftar versi, variabel lingkungan, perintah start, dan berkas contoh.
struct Preset {
    image: &'static str,
    versions: &'static [(&'static str, &'static str)],
    env: &'static [&'static str],
    cmd: &'static str,
    files: &'static [(&'static str, &'static str)],
}

fn preset(framework: &str) -> Option<Preset> {
    Some(match framework {
        "node" => Preset {
            image: "node:22-alpine",
            versions: &[("Node.js 24", "node:24-alpine"), ("Node.js 22 (LTS)", "node:22-alpine"), ("Node.js 20", "node:20-alpine")],
            env: &["npm_config_cache=/data/.npm"],
            cmd: "cd /data && npm install --no-audit --no-fund && npm start",
            files: &[
                ("package.json", "{\n  \"name\": \"app\",\n  \"version\": \"1.0.0\",\n  \"scripts\": { \"start\": \"node index.js\" }\n}\n"),
                ("index.js", "const http = require('http');\nconst port = process.env.PORT || 3000;\n\nhttp.createServer((req, res) => {\n  console.log(req.method + ' ' + req.url);\n  res.end('Halo dari Node.js!\\n');\n}).listen(port, () => console.log('Server Node.js jalan di port ' + port));\n"),
            ],
        },
        "python" => Preset {
            image: "python:3.13-slim",
            versions: &[("Python 3.13", "python:3.13-slim"), ("Python 3.12", "python:3.12-slim"), ("Python 3.11", "python:3.11-slim")],
            env: &["PYTHONUNBUFFERED=1", "PYTHONPATH=/data/.pylibs", "PIP_DISABLE_PIP_VERSION_CHECK=1", "PIP_ROOT_USER_ACTION=ignore"],
            cmd: "cd /data && { [ ! -f requirements.txt ] || pip install -q -r requirements.txt --target /data/.pylibs; } && python main.py",
            files: &[(
                "main.py",
                "import os\nfrom http.server import BaseHTTPRequestHandler, HTTPServer\n\n\nclass Handler(BaseHTTPRequestHandler):\n    def do_GET(self):\n        print(self.command, self.path, flush=True)\n        self.send_response(200)\n        self.end_headers()\n        self.wfile.write(b\"Halo dari Python!\\n\")\n\n\nport = int(os.environ.get(\"PORT\", \"3000\"))\nprint(f\"Server Python jalan di port {port}\", flush=True)\nHTTPServer((\"0.0.0.0\", port), Handler).serve_forever()\n",
            )],
        },
        "rust" => Preset {
            image: "rust:1-slim-bookworm",
            versions: &[("Rust terbaru", "rust:1-slim-bookworm"), ("Rust 1.85", "rust:1.85-slim-bookworm")],
            env: &["CARGO_HOME=/data/.cargo", "CARGO_TARGET_DIR=/data/target", "CARGO_TERM_COLOR=never"],
            cmd: "cd /data && cargo run --release",
            files: &[
                ("Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n"),
                ("src/main.rs", "use std::io::{Read, Write};\nuse std::net::TcpListener;\n\nfn main() {\n    let port = std::env::var(\"PORT\").unwrap_or_else(|_| \"3000\".into());\n    let listener = TcpListener::bind(format!(\"0.0.0.0:{port}\")).expect(\"port tidak bisa dipakai\");\n    println!(\"Server Rust jalan di port {port}\");\n    for mut stream in listener.incoming().flatten() {\n        let mut buf = [0u8; 1024];\n        let _ = stream.read(&mut buf);\n        let body = \"Halo dari Rust!\\n\";\n        let _ = write!(stream, \"HTTP/1.1 200 OK\\r\\nContent-Length: {}\\r\\nConnection: close\\r\\n\\r\\n{}\", body.len(), body);\n    }\n}\n"),
            ],
        },
        "go" => Preset {
            image: "golang:1-alpine",
            versions: &[("Go terbaru", "golang:1-alpine"), ("Go 1.23", "golang:1.23-alpine")],
            env: &["GOPATH=/data/.gopath", "GOCACHE=/data/.gocache", "GOFLAGS=-buildvcs=false", "CGO_ENABLED=0"],
            cmd: "cd /data && go run .",
            files: &[
                ("go.mod", "module app\n\ngo 1.21\n"),
                ("main.go", "package main\n\nimport (\n\t\"fmt\"\n\t\"net/http\"\n\t\"os\"\n)\n\nfunc main() {\n\tport := os.Getenv(\"PORT\")\n\tif port == \"\" {\n\t\tport = \"3000\"\n\t}\n\thttp.HandleFunc(\"/\", func(w http.ResponseWriter, r *http.Request) {\n\t\tfmt.Println(r.Method, r.URL.Path)\n\t\tfmt.Fprintln(w, \"Halo dari Go!\")\n\t})\n\tfmt.Println(\"Server Go jalan di port \" + port)\n\thttp.ListenAndServe(\":\"+port, nil)\n}\n"),
            ],
        },
        _ => return None,
    })
}

fn db_ports(st: &AppState) -> Vec<u16> {
    let c = st.db.0.lock().unwrap();
    let Ok(mut q) = c.prepare("SELECT host_port FROM ports") else { return Vec::new() };
    let v: Vec<u16> = q.query_map([], |r| r.get::<_, u16>(0)).map(|it| it.filter_map(|r| r.ok()).collect()).unwrap_or_default();
    v
}

fn slug(s: &str) -> String {
    let (mut o, mut dash) = (String::new(), true);
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() { o.push(c); dash = false; } else if !dash { o.push('-'); dash = true; }
    }
    let o: String = o.trim_matches('-').chars().take(30).collect();
    let o = o.trim_matches('-').to_string();
    if o.is_empty() { "server".into() } else { o }
}

/// Tambahkan definisi baru ke servers.json (tulis ke berkas sementara lalu ganti, supaya tidak rusak di tengah jalan).
fn persist(path: &str, def: &Def) -> io::Result<()> {
    let bad = |e: serde_json::Error| io::Error::new(io::ErrorKind::InvalidData, e);
    let mut list: Vec<serde_json::Value> = match fs::read_to_string(path) {
        Ok(raw) if !raw.trim().is_empty() => serde_json::from_str(&raw).map_err(bad)?,
        Ok(_) => Vec::new(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    list.push(serde_json::to_value(def).map_err(bad)?);
    let tmp = format!("{path}.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&list).map_err(bad)?)?;
    fs::rename(tmp, path)
}

/// Tulis berkas contoh tanpa menimpa berkas yang sudah ada.
fn write_starter(dir: &Path, files: &[(&str, &str)]) -> io::Result<()> {
    for (name, body) in files {
        let p = dir.join(name);
        if let Some(parent) = p.parent() { fs::create_dir_all(parent)?; }
        match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(mut f) => io::Write::write_all(&mut f, body.as_bytes())?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub async fn create(State(st): State<AppState>, h: axum::http::HeaderMap, Json(b): Json<NewServer>) -> Result<(StatusCode, Json<Server>), Err> {
    if st.rt.is_none() { return Err(err(StatusCode::NOT_IMPLEMENTED, "Membuat server hanya bisa di mode Docker (RUNTIME=docker).")); }
    let name = b.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(|c| c.is_control()) {
        return Err(err(StatusCode::BAD_REQUEST, "Nama server harus 1 sampai 40 karakter."));
    }
    let Some(p) = preset(&b.framework) else { return Err(err(StatusCode::BAD_REQUEST, "Framework tidak dikenal.")) };
    let net = env::var("NEW_SERVER_NETWORK").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "host".into());

    let def = {
        // Kunci tulis menjaga id dan port tetap unik walau ada dua permintaan bersamaan.
        let mut defs = st.defs.0.write().unwrap();
        if defs.len() >= 30 { return Err(err(StatusCode::CONFLICT, "Batas 30 server tercapai.")); }

        let base = slug(&name);
        let mut id = base.clone();
        let mut n = 2;
        while defs.contains_key(&id) || st.hub.get(&id).is_some() { id = format!("{base}-{n}"); n += 1; if n > 99 { return Err(err(StatusCode::CONFLICT, "Nama terlalu sering dipakai.")); } }

        let mut used: HashSet<u16> = defs.values().flat_map(|d| std::iter::once(d.host_port).chain(d.ports.iter().map(|x| x.0))).collect();
        used.extend(db_ports(&st));
        let Some(port) = (3001u16..4000).find(|x| !used.contains(x) && TcpListener::bind(("0.0.0.0", *x)).is_ok()) else {
            return Err(err(StatusCode::CONFLICT, "Tidak ada port kosong (3001 sampai 3999)."));
        };

        let mut env: Vec<String> = p.env.iter().map(|s| s.to_string()).collect();
        env.push(format!("PORT={port}"));
        let def = Def {
            id: id.clone(), name: name.clone(), image: p.image.into(), memory_mb: 0, cpus: 0.0, network_mode: Some(net),
            host_port: port, container_port: port, mount: "/data".into(), env,
            cmd: Some(vec!["sh".into(), "-c".into(), p.cmd.into()]),
            versions: p.versions.iter().map(|(l, i)| Version { label: l.to_string(), image: i.to_string(), description: String::new() }).collect(),
            ports: Vec::new(), startup: None, vars: Vec::new(),
        };

        write_starter(&st.data_dir.join(&id), p.files).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &format!("Gagal membuat berkas contoh: {e}")))?;
        persist(&st.servers_file, &def).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, &format!("Gagal menyimpan servers.json: {e}")))?;
        defs.insert(id, def.clone());
        def
    };

    let server = Server { id: def.id.clone(), name: def.name.clone(), addr: format!("{}:{}", st.public_host, def.host_port), status: Status::Offline, cpu: 0.0, ram: 0, disk: 0 };
    st.hub.add(server.clone());
    let _ = st.db.0.lock().unwrap().execute(
        "INSERT OR IGNORE INTO ports(server,host_port,container_port,is_primary) VALUES(?1,?2,?3,1)",
        params![def.id, def.host_port, def.container_port],
    );
    st.db.log(&def.id, "server:create", &crate::auth::session_email(&st, &h).unwrap_or_default());
    Ok((StatusCode::CREATED, Json(server)))
}
