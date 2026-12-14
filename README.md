<div align="center">

# Example API

**Backend panel server yang ringan. Kelola container Docker dari browser, bahkan dari HP.**

![Rust](https://img.shields.io/badge/Rust-Axum-000000?logo=rust)
![Docker](https://img.shields.io/badge/Docker-runtime-2496ED?logo=docker&logoColor=white)
![SQLite](https://img.shields.io/badge/SQLite-storage-003B57?logo=sqlite&logoColor=white)
![Platform](https://img.shields.io/badge/Ubuntu%20%7C%20Debian-supported-E95420?logo=ubuntu&logoColor=white)

[Mulai cepat](#-mulai-cepat) · [Konfigurasi](#%EF%B8%8F-konfigurasi) · [API](docs/API.md) · [Keamanan](#-keamanan)

</div>

---

Example API adalah backend untuk [Example Panel](https://github.com/USERNAME/example-panel).

```
Browser ──▶ Example Panel (:5173) ──/api──▶ Example API (:8080) ──▶ Docker
```

## ✨ Fitur

| | |
|---|---|
| **Server** | Start, stop, restart, buat server Node.js, Python, Rust, atau Go |
| **Konsol** | Log, statistik, dan perintah lewat WebSocket |
| **File** | Jelajah, edit, upload (maks 64 MiB), hapus |
| **Backup** | Arsip `.tar.gz`, kunci, pulihkan, unduh (maks 5 per server) |
| **Otomasi** | Jadwal cron (UTC) untuk perintah, power, dan backup |
| **Lainnya** | Startup, port, versi image, database PostgreSQL, log aktivitas |

## 🚀 Mulai cepat

**Syarat:** Ubuntu atau Debian dengan systemd (termasuk Droidspaces di HP) dan akses root.

```bash
git clone https://github.com/USERNAME/example-api.git
cd example-api
chmod +x install.sh
sudo ./install.sh --email kamu@contoh.com \
  --panel-url https://panel.contoh.com \
  --host contoh.com
```

Installer memasang Docker dan Rust, membuat `.env`, membangun API, dan menyalakan layanan.

> [!IMPORTANT]
> Password admin dibuat acak dan ditampilkan **sekali** di akhir instalasi. Simpan baik-baik.

> [!TIP]
> Build di HP bisa memakan 10–40 menit. Pakai `--api-bin-url URL` jika sudah punya binary jadi.

Cek hasilnya:

```bash
curl http://127.0.0.1:8080/api/health
```

Lanjutkan dengan memasang [Example Panel](https://github.com/USERNAME/example-panel).

## 🧰 Perintah installer

| Perintah | Fungsi |
|---|---|
| `./install.sh` | Pasang semuanya (aman diulang) |
| `./install.sh status` | Status layanan dan cek kesehatan |
| `./install.sh check` | Cek update di GitHub |
| `./install.sh update` | Tarik kode, bangun ulang, restart |
| `./install.sh uninstall` | Hapus layanan, data tetap aman |
| `./install.sh uninstall --purge --yes` | ⚠️ Hapus juga `.env`, database, data server, backup |

<details>
<summary><b>Semua opsi</b></summary>

| Opsi | Fungsi |
|---|---|
| `--email EMAIL` | Email admin |
| `--panel-url URL` | Alamat panel yang boleh mengakses API |
| `--host DOMAIN` | Domain pada alamat server |
| `--tunnel-token TOKEN` | Pasang Cloudflare Tunnel |
| `--api-bin-url URL` | Unduh binary jadi |
| `--server-network MODE` | `host` (bawaan) atau `bridge` |
| `--no-limits` | Matikan batas CPU/RAM |
| `--skip-docker` | Mode simulasi |
| `--skip-services` | Tanpa layanan systemd |

</details>

## ⚙️ Konfigurasi

Diatur di `.env` (contoh: `.env.example`).

| Variabel | Keterangan |
|---|---|
| `BIND` | Alamat API, contoh `127.0.0.1:8080` |
| `FRONTEND_ORIGIN` | Harus sama dengan alamat panel di browser |
| `ADMIN_EMAIL`, `ADMIN_PASSWORD` | Akun login |
| `SECURE_COOKIE` | Isi jika memakai HTTPS |
| `RUNTIME` | `docker`, atau kosong untuk simulasi |
| `DATA_DIR`, `BACKUP_DIR`, `DB_PATH` | Lokasi penyimpanan |
| `DB_ADMIN_URL` | Admin PostgreSQL (opsional) |
| `NEW_SERVER_NETWORK` | Jaringan server baru |

## 💻 Development

```bash
cp .env.example .env
set -a; . ./.env; set +a
cargo run                      # mode simulasi

cp servers.example.json servers.json
RUNTIME=docker cargo run       # mode Docker
```

## 🔒 Keamanan

> [!WARNING]
> Akses socket Docker setara **root**. Jangan buka port 8080 ke publik.

Keterbatasan saat ini, pertimbangkan sebelum dipakai produksi:

- Sesi disimpan di memori dan hilang saat restart. Belum ada kedaluwarsa sesi atau batas percobaan login.
- Izin per user tersimpan tetapi **belum ditegakkan**.
- Pemeriksaan symlink belum kebal race condition.
- Koneksi admin PostgreSQL tanpa TLS. Gunakan localhost atau jaringan privat.
- Statistik disk belum dihitung.
