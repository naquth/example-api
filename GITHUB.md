# Hubungkan example-api ke GitHub

Setelah ini, kalau ada update di GitHub, setiap kamu membuka terminal muncul pemberitahuan seperti ini:

```
🔔 Ada update baru untuk example-api (2 perubahan di GitHub)
   • 24c3bee perbaiki bug login
   • 8bf72bf tambah fitur baru
   Untuk update, ketik:  update-api
```

Kamu cukup mengetik `update-api`. Kode ditarik dari GitHub, disusun ulang, dan layanan restart sendiri.
Kamu tidak perlu membuat skrip apa pun. Semuanya sudah ada di `install.sh`.

## Langkah 1. Taruh kode di GitHub (sekali saja)

1. Buka https://github.com/new, isi nama repo `example-api`, pilih **Private**, lalu **Create repository**.
2. Upload isi folder `example-api` ke repo itu. Cara termudah dari HP: pakai zippush, lalu push ZIP-nya.
   Cara lain: di halaman repo, **Add file → Upload files**.
3. Pastikan file `install.sh` ikut ter-upload. File `.env` dan database tidak ikut karena sudah diabaikan oleh `.gitignore`.

## Langkah 2. Hubungkan folder di server ke GitHub (sekali saja)

Kalau repo **Private**, buat token dulu agar server boleh menarik kode:
GitHub → Settings → Developer settings → Personal access tokens → Fine-grained tokens → Generate.
Pilih repo ini saja, izin **Contents: Read-only**. Salin tokennya, lalu pakai di alamat berikut.
Kalau repo **Public**, hapus bagian `TOKEN@`.

Pilih satu:

**A. Folder sudah terpasang dan berjalan** (tidak perlu pasang ulang, `.env` dan data aman):

```bash
cd example-api
git init -b main
git remote add origin https://TOKEN@github.com/USERNAME/example-api.git
git fetch origin
git reset --mixed origin/main
git branch --set-upstream-to=origin/main main
sudo ./install.sh update
```

**B. Pasang baru dari nol:**

```bash
git clone https://TOKEN@github.com/USERNAME/example-api.git
cd example-api
chmod +x install.sh
./install.sh
```

Ganti `USERNAME` dan `TOKEN`. Di langkah terakhir, installer memasang perintah `update-api` dan
pemberitahuan di terminal. Hasilnya langsung terlihat saat kamu membuka terminal berikutnya.

## Setiap kali mau memperbarui

1. Ubah kode, lalu push ke GitHub (zippush atau cara biasa).
2. Buka terminal di server. Muncul pemberitahuan update.
3. Ketik `update-api`.

## Perintah lain

| Perintah | Fungsi |
| --- | --- |
| `update-api` | Tarik kode terbaru dari GitHub lalu pasang dan restart |
| `update-api check` | Cek sekarang juga apakah ada update |
| `update-api status` | Status layanan, sekaligus menampilkan pemberitahuan kalau ada update |

## Kalau ada masalah

- **`git pull gagal`**: ada file yang kamu ubah langsung di server. Buang perubahan itu dengan `git checkout -- .`, lalu ketik `update-api` lagi.
- **Pemberitahuan tidak muncul**: pastikan `git status -sb` menampilkan `main...origin/main`, dan token belum kedaluwarsa. Pemberitahuan mengecek GitHub paling sering tiap 5 menit.
- **Perlu login sebagai root**: `update-api` harus dijalankan sebagai root (atau `sudo update-api`).
