# Pasang backend (example-api)

Semua dikerjakan oleh `install.sh` di folder ini. Aman dijalankan berulang kali.

## Pasang pertama kali

```bash
cd example-api
chmod +x install.sh
./install.sh --email emailmu@gmail.com --panel-url https://panel.domainmu.com --host domainmu.com
```

Skrip memasang Docker (dan memperbaikinya kalau gagal menyala di HP), Rust, membuat `.env`
dengan **password admin acak**, membangun API, lalu menyalakan layanan otomatis.
Di akhir, password admin ditampilkan **sekali**. Catat.

- `--panel-url` adalah alamat panel yang boleh mengakses API.
- `--tunnel-token TOKEN` (opsional) memasang Cloudflare Tunnel. Hanya perlu kalau API
  diakses dari mesin lain. Kalau panel dipasang di mesin yang sama, tidak perlu.

## Perintah

| Perintah | Fungsi |
| --- | --- |
| `./install.sh update` | Tarik kode terbaru dari GitHub, bangun ulang, lalu restart (`.env`, database, data tidak disentuh) |
| `./install.sh check` | Cek apakah ada update baru di GitHub |
| `./install.sh status` | Lihat status layanan |
| `./install.sh uninstall` | Hapus layanan (data aman) |
| `./install.sh uninstall --purge --yes` | Hapus juga data, database, backup |
| `./install.sh help` | Semua opsi |

## Pasang ulang di HP baru atau setelah container terhapus

Salin folder ini, lalu jalankan perintah pasang pertama kali lagi.

## Lebih cepat: build otomatis di GitHub (opsional, belum diuji)

Build di HP butuh 10 sampai 40 menit. `.github/workflows/build-api.yml` membangun API otomatis
di GitHub. Setelah ada hasil build:

```bash
./install.sh --api-bin-url https://github.com/USER/REPO/releases/latest/download/example-api-linux-arm64
```

## Pemberitahuan update lewat GitHub

Hubungkan folder ini ke GitHub sekali saja (lihat `GITHUB.md`). Setelah itu terminal memberi tahu kalau ada update, dan kamu cukup mengetik `update-api`.
