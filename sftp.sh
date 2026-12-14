#!/usr/bin/env bash
# SFTP untuk satu server: sudo ./sftp.sh <server-id> [port]   |   hentikan: docker rm -f sftp-<id>
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
ID="${1:?Pemakaian: ./sftp.sh <server-id> [port]}"; PORT="${2:-2222}"
[[ "$ID" =~ ^[A-Za-z0-9_-]+$ ]] || { echo "ID tidak valid"; exit 1; }
DATA="$(sed -n 's/^DATA_DIR=//p' .env 2>/dev/null | tail -1)"; DIR="$(realpath "${DATA:-./data}/$ID")"
PASS="$(head -c 18 /dev/urandom | base64 | tr -dc 'A-Za-z0-9')"
docker rm -f "sftp-$ID" >/dev/null 2>&1 || true
docker run -d --name "sftp-$ID" --restart unless-stopped -p "$PORT:22" -v "$DIR:/home/panel/data" atmoz/sftp:alpine "panel:$PASS:1000" >/dev/null
echo "SFTP port $PORT | user: panel | password: $PASS | folder: /data"
