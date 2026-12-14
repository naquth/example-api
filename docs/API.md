# Referensi API

Semua endpoint kecuali login dan health membutuhkan cookie sesi.

## Auth

| Method | Path |
|---|---|
| GET | `/api/health` |
| POST | `/api/auth/login` `{email,password}` |
| POST | `/api/auth/logout` |
| GET | `/api/me` |

## Server

Path di bawah diawali `/api/servers`.

| Method | Path | Keterangan |
|---|---|---|
| GET, POST | `/` | Daftar, buat `{name,framework}` |
| GET | `/:id` | Detail |
| POST | `/:id/power` | `{action: start\|stop\|restart}` |
| WS | `/:id/ws` | `log`, `stats`, `status`; kirim `{data}` |
| GET | `/:id/activity` | Log aktivitas |
| GET, PUT | `/:id/settings` | `{name,description}` |
| GET, PUT | `/:id/startup` | `{command,variables}`, pakai `{{NAMA}}` |
| GET, PUT | `/:id/software` | `{image}` dari `servers.json` |

## File

| Method | Path |
|---|---|
| GET | `/:id/files?path=` |
| GET, PUT | `/:id/files/content?path=` |
| POST | `/:id/files/mkdir` `{path}` |
| POST | `/:id/files/delete` `{paths}` |

## Backup

| Method | Path |
|---|---|
| GET, POST | `/:id/backups` |
| DELETE | `/:id/backups/:bid` |
| POST | `/:id/backups/:bid/lock` `{locked}` |
| POST | `/:id/backups/:bid/restore` (server harus mati) |
| GET | `/:id/backups/:bid/download` |

## User, jadwal, network, database

| Method | Path |
|---|---|
| GET, POST | `/:id/users`, `/:id/schedules`, `/:id/network`, `/:id/databases` |
| PUT, DELETE | `/:id/users/:uid`, `/:id/schedules/:sid` |
| POST | `/:id/network/:pid/primary` |
| DELETE | `/:id/network/:pid`, `/:id/databases/:did` |
| POST | `/:id/databases/:did/password` |
