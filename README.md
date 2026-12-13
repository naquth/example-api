# Example API (Rust, Axum)
cp .env.example .env && export $(cat .env | grep -v '^#' | xargs)
cargo run            # http://127.0.0.1:8080
cargo build --release

Endpoint (semua kecuali login/health butuh cookie sesi):
POST /api/auth/login {email,password} | POST /api/auth/logout | GET /api/me
GET /api/servers | GET /api/servers/:id | POST /api/servers/:id/power {action: start|stop|restart}
WS  /api/servers/:id/ws  -> {type:"log"|"stats"|"status"}; kirim {"data":"perintah"} untuk command

Mode simulasi (default): data palsu di src/hub.rs.
Mode Docker: cp servers.example.json servers.json, lalu RUNTIME=docker cargo run.
Tiap server = satu container `example-<id>` dengan batas memori/CPU, port, dan folder data ./data/<id>.
Akses socket Docker setara root di host: jalankan API sebagai user khusus dan jangan buka port 8080 ke publik.
Disk belum dihitung (selalu 0). Command konsol dikirim ke stdin container (hanya jika proses membacanya).
Sesi disimpan di memori: hilang saat restart. TODO sebelum produksi: batas percobaan login, database, kedaluwarsa sesi.

Files: GET /api/servers/:id/files?path= | GET/PUT /files/content?path= (PUT = simpan/upload, body mentah, maks 64 MiB)
       POST /files/mkdir {path} | POST /files/delete {paths:[...]}
Folder server = DATA_DIR/<id>. Path divalidasi (tanpa .., symlink keluar folder ditolak).
Catatan: file buatan container bisa dimiliki root; jika penulisan gagal, atur `user` container atau izin folder.
Batas: pemeriksaan symlink belum kebal dari race condition; untuk isolasi penuh gunakan chroot/openat2.

Backups: GET/POST /api/servers/:id/backups {name} | DELETE /backups/:bid | POST /backups/:bid/lock {locked}
         POST /backups/:bid/restore (server harus mati) | GET /backups/:bid/download
Arsip .tar.gz di BACKUP_DIR/<id>/ (maks 5 per server). Backup server yang sedang jalan bisa berisi file setengah tertulis.

Database SQLite (DB_PATH): activity, settings, users, schedules.
GET /api/servers/:id/activity | GET/PUT /settings {name,description} | GET/POST /users, PUT/DELETE /users/:uid | GET/POST /schedules, PUT/DELETE /schedules/:sid
Jadwal: cron 5 bagian dalam UTC, tugas Command/Power/Backup, diperiksa tiap menit. Aktivitas dicatat otomatis (src/manage.rs: audit).
Users: daftar dan izin sudah tersimpan, tetapi belum ada login terpisah per user, jadi izin belum ditegakkan.

Startup: GET/PUT /api/servers/:id/startup {command, variables:[{name,value}]}. Gunakan {{NAMA}} di command; dijalankan lewat `sh -c`.
Network: GET/POST /api/servers/:id/network {host_port, container_port?} | POST /network/:pid/primary | DELETE /network/:pid
Perubahan startup dan port berlaku saat server dinyalakan berikutnya (container dibuat ulang; data di folder mount aman). Hanya efektif di mode Docker.

Databases: GET/POST /api/servers/:id/databases | POST /databases/:did/password (reset) | DELETE /databases/:did
Butuh PostgreSQL dan DB_ADMIN_URL. Satu database + satu role per entri (maks 2 per server). Password tidak disimpan; tampil sekali.
Koneksi admin memakai NoTls: pakai server PostgreSQL di localhost atau jaringan privat.

Software: GET/PUT /api/servers/:id/software {image}. Pilihan diambil dari `versions` di servers.json; hanya image di daftar itu yang diterima.
Berlaku saat server dinyalakan berikutnya. Backup dulu sebelum ganti versi: data bisa tidak kompatibel.

## Pasang dengan satu perintah

```bash
chmod +x install.sh
./install.sh --email emailmu@gmail.com --panel-url https://panel.domainmu.com --host domainmu.com
```

Panduan lengkap (update, status, uninstall, pasang ulang): lihat `INSTALL.md`.

## Buat server dari panel

`POST /api/servers` dengan `{"name": "...", "framework": "node" | "python" | "rust" | "go"}`
membuat server baru dari preset (image Docker, perintah start, dan program contoh),
menyimpannya ke `servers.json`, dan langsung menampilkannya di panel. Hanya di mode Docker.
Server baru memakai jaringan `host` (ubah lewat `NEW_SERVER_NETWORK`) dan tanpa batas CPU/RAM
(kernel tertentu, seperti di HP, tidak mendukung batas itu).
