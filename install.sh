#!/usr/bin/env bash
# Installer Example API (backend)
# Untuk Ubuntu/Debian (termasuk container Droidspaces di HP). Aman dijalankan berulang kali.
set -Eeuo pipefail
trap 'printf "\n[X] Gagal di baris %s. Perbaiki masalahnya lalu jalankan perintah yang sama lagi (aman diulang).\n" "$LINENO" >&2' ERR

SELF="$(readlink -f "${BASH_SOURCE[0]}")"
API_DIR="$(dirname "$SELF")"
CALLED_AS="$(basename "${BASH_SOURCE[0]}")"
ORIG_ARGS=("$@")
ENV_FILE="$API_DIR/.env"
API_BIN="${CARGO_TARGET_DIR:-$API_DIR/target}/release/example-api"

CMD="all"; EMAIL=""; PANEL_URL=""; HOST=""; TUNNEL_TOKEN=""; API_BIN_URL=""; NETWORK=""
SKIP_DOCKER=0; SKIP_SERVICES=0; NO_LIMITS=0; PURGE=0; YES=0
GEN_PASS=""; APT_UPDATED=0

if [ -t 1 ]; then G=$'\e[32m' Y=$'\e[33m' R=$'\e[31m' B=$'\e[1m' N=$'\e[0m'; else G="" Y="" R="" B="" N=""; fi
say()  { printf '%s\n' "$*"; }
step() { printf '\n%s==> %s%s\n' "$B" "$*" "$N"; }
ok()   { printf '%s[OK]%s %s\n' "$G" "$N" "$*"; }
warn() { printf '%s[!]%s %s\n' "$Y" "$N" "$*" >&2; }
die()  { printf '%s[X]%s %s\n' "$R" "$N" "$*" >&2; trap - ERR; exit 1; }
has()  { command -v "$1" >/dev/null 2>&1; }

usage() {
  cat <<'EOF'
Installer Example API (backend)
Pemakaian: ./install.sh [perintah] [opsi]

Perintah:
  all         Pasang semuanya (bawaan): Docker, API, layanan otomatis.
  update      Tarik kode terbaru dari GitHub, bangun ulang, lalu restart layanan.
  status      Tampilkan status layanan dan cek kesehatan.
  check       Cek apakah ada update baru di GitHub.
  uninstall   Hapus layanan API (data tetap aman).

Opsi:
  --email EMAIL          Email admin untuk login panel.
  --panel-url URL        Alamat panel yang boleh mengakses API, misalnya https://panel.contoh.com
  --host DOMAIN          Domain yang tampil di alamat server, misalnya contoh.com
  --tunnel-token TOKEN   Pasang Cloudflare Tunnel memakai token dari dashboard Cloudflare.
  --api-bin-url URL      Unduh API yang sudah jadi (lebih cepat daripada build di HP).
  --server-network MODE  Jaringan server baru: host (bawaan) atau bridge.
  --no-limits            Matikan batas CPU/RAM di servers.json (otomatis di kernel Android).
  --skip-docker          Jangan pasang/cek Docker (API berjalan mode simulasi).
  --skip-services        Jangan buat layanan systemd.
  --purge --yes          (uninstall) Hapus juga .env, database, data server, dan backup.
  -h, --help             Tampilkan bantuan ini.

Contoh:
  ./install.sh --email saya@gmail.com --panel-url https://panel.contoh.com --host contoh.com
  ./install.sh update
EOF
}

# ---------- argumen ----------
case "$CALLED_AS" in update-*) CMD="update";; esac
if [ $# -gt 0 ]; then
  case "$1" in all|update|uninstall|status|check|notice|help) CMD="$1"; shift;; esac
fi
val() { [ $# -ge 2 ] && [ -n "$2" ] || die "Opsi $1 butuh nilai."; }
while [ $# -gt 0 ]; do
  case "$1" in
    --email)          val "$@"; EMAIL="$2"; shift 2;;
    --panel-url)      val "$@"; PANEL_URL="$2"; shift 2;;
    --host)           val "$@"; HOST="$2"; shift 2;;
    --tunnel-token)   val "$@"; TUNNEL_TOKEN="$2"; shift 2;;
    --api-bin-url)    val "$@"; API_BIN_URL="$2"; shift 2;;
    --server-network) val "$@"; NETWORK="$2"; shift 2;;
    --no-limits)      NO_LIMITS=1; shift;;
    --skip-docker)    SKIP_DOCKER=1; shift;;
    --skip-services)  SKIP_SERVICES=1; shift;;
    --purge)          PURGE=1; shift;;
    --yes|-y)         YES=1; shift;;
    -h|--help)        CMD=help; shift;;
    *) die "Opsi tidak dikenal: $1 (lihat ./install.sh help)";;
  esac
done

need_root()   { [ "$(id -u)" -eq 0 ] || die "Jalankan sebagai root (sudo ./install.sh ...)."; }
have_systemd() { [ -d /run/systemd/system ]; }

apt_i() {
  has apt-get || die "Installer ini untuk Ubuntu/Debian (butuh apt)."
  if [ "$APT_UPDATED" -eq 0 ]; then apt-get update -qq; APT_UPDATED=1; fi
  DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$@" >/dev/null
}

check_sources() {
  step "Memeriksa kode sumber"
  [ -f "$API_DIR/Cargo.toml" ] || die "Cargo.toml tidak ditemukan. Jalankan skrip ini dari dalam folder example-api."
  ok "Kode sumber ada di $API_DIR"
}

install_base() {
  step "Paket dasar"
  local need=()
  has curl    || need+=(curl)
  has unzip   || need+=(unzip)
  has openssl || need+=(openssl)
  dpkg -s ca-certificates >/dev/null 2>&1 || need+=(ca-certificates)
  if [ -z "$API_BIN_URL" ] && ! has cc; then need+=(build-essential); fi
  if [ "${#need[@]}" -gt 0 ]; then say "Memasang: ${need[*]}"; apt_i "${need[@]}"; fi
  ok "Paket dasar siap"
}

# ---------- Docker ----------
docker_ok()   { docker info >/dev/null 2>&1; }
wait_docker() { local _i; for _i in $(seq 1 25); do docker_ok && return 0; sleep 1; done; return 1; }

write_docker_fallback() {
  local f=/etc/docker/daemon.json
  mkdir -p /etc/docker
  if [ ! -s "$f" ]; then
    printf '{\n  "iptables": false,\n  "ip6tables": false\n}\n' > "$f"
  elif has python3; then
    cp -n "$f" "$f.bak"
    python3 - "$f" <<'PY'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
d["iptables"] = False
d["ip6tables"] = False
json.dump(d, open(p, "w"), indent=2)
PY
  else
    die "File $f sudah ada dan python3 tidak tersedia. Tambahkan \"iptables\": false di sana secara manual."
  fi
}

install_docker() {
  step "Docker"
  if ! has docker; then say "Memasang Docker (beberapa menit)..."; curl -fsSL https://get.docker.com | sh >/dev/null 2>&1; fi
  has docker || die "Docker gagal terpasang."
  systemctl enable docker >/dev/null 2>&1 || true
  if docker_ok; then ok "Docker sudah berjalan"; return 0; fi
  systemctl restart containerd >/dev/null 2>&1 || true
  systemctl restart docker >/dev/null 2>&1 || true
  if wait_docker; then ok "Docker berjalan"; return 0; fi
  warn "Docker gagal menyala. Mencoba mode tanpa firewall iptables (umum di kernel Android)..."
  write_docker_fallback
  systemctl reset-failed docker >/dev/null 2>&1 || true
  systemctl restart docker >/dev/null 2>&1 || true
  wait_docker || die "Docker tetap tidak mau menyala. Lihat penyebabnya: journalctl -u docker -n 30 --no-pager"
  ok "Docker berjalan tanpa iptables (server baru otomatis memakai jaringan host)"
}

# ---------- Rust ----------
install_rust() {
  step "Rust"
  if [ -f "$HOME/.cargo/env" ]; then . "$HOME/.cargo/env"; fi
  if has cargo; then ok "$(cargo --version)"; return 0; fi
  say "Memasang Rust..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal >/dev/null 2>&1
  . "$HOME/.cargo/env"
  ok "$(cargo --version)"
}

# ---------- .env ----------
env_get() { grep -E "^$1=" "$ENV_FILE" 2>/dev/null | head -n1 | cut -d= -f2- || true; }
env_set() {
  local k="$1" v="$2" esc
  touch "$ENV_FILE"
  if grep -qE "^$k=" "$ENV_FILE"; then
    esc="$(printf '%s' "$v" | sed -e 's/[\\|&]/\\&/g')"
    sed -i "s|^$k=.*|$k=$esc|" "$ENV_FILE"
  else
    printf '%s=%s\n' "$k" "$v" >> "$ENV_FILE"
  fi
}
env_del() { if [ -f "$ENV_FILE" ]; then sed -i "/^$1=/d" "$ENV_FILE"; fi; }

setup_env() {
  step "Pengaturan API"
  if [ ! -f "$ENV_FILE" ]; then
    GEN_PASS="$(openssl rand -hex 12)"
    cat > "$ENV_FILE" <<EOF
BIND=127.0.0.1:8080
FRONTEND_ORIGIN=http://localhost:5173
ADMIN_EMAIL=admin@localhost
ADMIN_PASSWORD=$GEN_PASS
SERVERS_FILE=$API_DIR/servers.json
DATA_DIR=$API_DIR/data
BACKUP_DIR=$API_DIR/backups
DB_PATH=$API_DIR/panel.db
PUBLIC_HOST=localhost
EOF
    ok ".env dibuat dengan password admin acak"
  else
    ok ".env sudah ada, isinya tidak ditimpa"
  fi
  chmod 600 "$ENV_FILE"
  if [ "$SKIP_DOCKER" -eq 0 ] && [ -z "$(env_get RUNTIME)" ]; then env_set RUNTIME docker; fi
  if [ -n "$EMAIL" ];     then env_set ADMIN_EMAIL "$EMAIL"; fi
  if [ -n "$HOST" ];      then env_set PUBLIC_HOST "$HOST"; fi
  if [ -n "$NETWORK" ];   then env_set NEW_SERVER_NETWORK "$NETWORK"; fi
  if [ -n "$PANEL_URL" ]; then
    env_set FRONTEND_ORIGIN "${PANEL_URL%/}"
    case "$PANEL_URL" in https://*) env_set SECURE_COOKIE 1;; *) env_del SECURE_COOKIE;; esac
  fi
  if [ ! -f "$API_DIR/servers.json" ]; then
    cp "$API_DIR/servers.example.json" "$API_DIR/servers.json"
    if [ "$NO_LIMITS" -eq 1 ] || grep -qi android /proc/version 2>/dev/null; then
      sed -i -E 's/"cpus": *[0-9.]+/"cpus": 0/; s/"memory_mb": *[0-9]+/"memory_mb": 0/' "$API_DIR/servers.json"
      ok "servers.json dibuat (batas CPU/RAM dimatikan karena kernel Android tidak mendukungnya)"
    else
      ok "servers.json dibuat dari contoh"
    fi
  fi
}

# ---------- build ----------
build_api() {
  step "API"
  mkdir -p "$(dirname "$API_BIN")"
  if [ -n "$API_BIN_URL" ]; then
    say "Mengunduh API yang sudah jadi..."
    curl -fL --progress-bar -o "$API_BIN.new" "$API_BIN_URL"
    chmod +x "$API_BIN.new"; mv -f "$API_BIN.new" "$API_BIN"
  else
    local mem jobs
    mem="$(awk '/MemTotal/ {print int($2/1024)}' /proc/meminfo 2>/dev/null || echo 4096)"
    if   [ "$mem" -lt 3000 ]; then jobs=1
    elif [ "$mem" -lt 6000 ]; then jobs=2
    else jobs="$(nproc)"; fi
    say "Membangun API dengan $jobs proses. Pertama kali bisa 10 sampai 40 menit di HP, update berikutnya jauh lebih singkat."
    ( cd "$API_DIR" && CARGO_BUILD_JOBS="$jobs" cargo build --release )
  fi
  [ -x "$API_BIN" ] || die "File API tidak ditemukan di $API_BIN"
  ok "API siap: $API_BIN"
}

# ---------- layanan ----------
write_units() {
  have_systemd || die "systemd tidak aktif di sini. Pakai container Droidspaces yang memakai systemd, atau jalankan dengan --skip-services."
  cat > /etc/systemd/system/example-api.service <<EOF
[Unit]
Description=Example API
After=network-online.target docker.service
Wants=docker.service

[Service]
WorkingDirectory=$API_DIR
EnvironmentFile=$ENV_FILE
ExecStart=$API_BIN
Restart=always
RestartSec=3

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
}

start_units() {
  step "Menyalakan layanan"
  systemctl enable example-api >/dev/null 2>&1 || true
  systemctl restart example-api
  ok "Layanan aktif dan akan menyala otomatis setelah restart"
}

install_tunnel() {
  [ -n "$TUNNEL_TOKEN" ] || return 0
  step "Cloudflare Tunnel"
  have_systemd || die "Tunnel butuh systemd."
  local arch
  case "$(uname -m)" in aarch64|arm64) arch=arm64;; x86_64) arch=amd64;; *) die "Arsitektur $(uname -m) belum didukung untuk cloudflared.";; esac
  if ! has cloudflared; then
    curl -fsSL -o /tmp/cloudflared.deb "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-$arch.deb"
    dpkg -i /tmp/cloudflared.deb >/dev/null
    rm -f /tmp/cloudflared.deb
  fi
  cloudflared service uninstall >/dev/null 2>&1 || true
  cloudflared service install "$TUNNEL_TOKEN" >/dev/null
  ok "Tunnel terpasang. Di dashboard Cloudflare, buat Public Hostname (misalnya api.contoh.com) ke http://localhost:8080"
}

wait_http() { local _i; for _i in $(seq 1 "${2:-30}"); do curl -fsS -o /dev/null --max-time 3 "$1" && return 0; sleep 1; done; return 1; }

verify() {
  step "Pemeriksaan akhir"
  if wait_http "http://127.0.0.1:8080/api/health" 40; then ok "API menjawab"; else die "API belum menjawab. Lihat: journalctl -u example-api -n 30 --no-pager"; fi
}

summary() {
  step "Selesai"
  say "API         : http://127.0.0.1:8080  (cek: curl http://127.0.0.1:8080/api/health)"
  say "Panel boleh : $(env_get FRONTEND_ORIGIN)"
  say "Email admin : $(env_get ADMIN_EMAIL)"
  if [ -n "$GEN_PASS" ]; then
    say "Password    : $GEN_PASS   <- catat sekarang, ini hanya ditampilkan sekali"
  else
    say "Password    : sudah ada di $ENV_FILE (baris ADMIN_PASSWORD)"
  fi
  say ""
  say "Langkah berikut: pasang panel dengan ./install.sh di folder example-panel."
  say "Update nanti  : update-api  (muncul pemberitahuan otomatis kalau ada update di GitHub)"
  say "Cek status    : ./install.sh status"
}

# ---------- pemberitahuan update (GitHub) ----------
HOOK=/etc/profile.d/example-api-update.sh
SHORTCMD=/usr/local/bin/update-api

g()       { git -C "${API_DIR}" -c safe.directory="${API_DIR}" "$@"; }
is_repo() { has git && [ -d "${API_DIR}/.git" ] && g rev-parse --abbrev-ref '@{u}' >/dev/null 2>&1; }

# Hitung commit baru di GitHub. Cek ke GitHub paling sering tiap 5 menit (atau paksa dengan "fresh").
update_count() {
  is_repo || return 0
  local fh="${API_DIR}/.git/FETCH_HEAD"
  if [ "${1:-}" = fresh ] || [ ! -f "$fh" ] || [ -z "$(find "$fh" -mmin -5 2>/dev/null)" ]; then
    GIT_TERMINAL_PROMPT=0 timeout 5 git -C "${API_DIR}" -c safe.directory="${API_DIR}" fetch -q 2>/dev/null || true
  fi
  g rev-list --count 'HEAD..@{u}' 2>/dev/null || true
}

show_update_notice() {
  local n pre=""; n="$(update_count "${1:-}")"
  [ -n "$n" ] && [ "$n" -gt 0 ] 2>/dev/null || return 1
  [ "$(id -u)" -eq 0 ] || pre="sudo "
  printf '\n%s🔔 Ada update baru untuk example-api%s (%s perubahan di GitHub)\n' "$B" "$N" "$n"
  g log --oneline -5 'HEAD..@{u}' | sed 's/^/   • /'
  printf '   Untuk update, ketik:  %s%s\n\n' "$pre" "update-api"
}

pull_code() {
  step "Menarik kode terbaru dari GitHub"
  g pull --ff-only || die "git pull gagal (mungkin ada file yang diubah manual). Simpan atau buang perubahan itu, lalu ulangi."
  ok "Kode terbaru: $(g log -1 --format='%h %s')"
}

install_notice() {
  step "Pemberitahuan update"
  ln -sf "$SELF" "$SHORTCMD"
  ok "Perintah pendek terpasang: update-api"
  if ! is_repo; then
    warn "Folder ini belum terhubung ke GitHub (bukan hasil git clone), jadi pemberitahuan update belum aktif. Lihat GITHUB.md."
    return 0
  fi
  if [ -d /etc/profile.d ]; then
    cat > "$HOOK" <<EOF
# Pemberitahuan update example-api (dipasang oleh install.sh)
case "\$-" in *i*) [ -x "$SELF" ] && "$SELF" notice 2>/dev/null; true;; esac
EOF
    ok "Pemberitahuan aktif: muncul tiap kali kamu membuka terminal"
  fi
}

# ---------- perintah ----------
do_install() {
  check_sources
  install_base
  if [ "$SKIP_DOCKER" -eq 0 ]; then install_docker; fi
  if [ -z "$API_BIN_URL" ]; then install_rust; fi
  setup_env
  build_api
  if [ "$SKIP_SERVICES" -eq 0 ]; then
    write_units; start_units; install_tunnel; verify
  else
    warn "Layanan systemd dilewati (--skip-services). Jalankan API secara manual."
  fi
  install_notice
  summary
}

do_status() {
  local u s
  for u in docker example-api cloudflared; do
    s="$(systemctl is-active "$u" 2>/dev/null || true)"
    printf '%-16s %s
' "$u" "${s:-tidak-ada}"
  done
  if curl -fsS -o /dev/null --max-time 3 "http://127.0.0.1:8080/api/health"; then say "API   : menjawab"; else say "API   : TIDAK menjawab"; fi
  show_update_notice fresh || say "Versi    : sudah terbaru (atau belum terhubung ke GitHub)"
}

do_uninstall() {
  step "Menghapus layanan"
  if [ "$PURGE" -eq 1 ] && [ "$YES" -ne 1 ]; then
    die "--purge menghapus .env, database, data server, dan backup. Tambahkan --yes kalau kamu yakin."
  fi
  systemctl disable --now example-api >/dev/null 2>&1 || true
  rm -f /etc/systemd/system/example-api.service
  systemctl daemon-reload >/dev/null 2>&1 || true
  ok "Layanan API dihapus"
  rm -f "$HOOK" "$SHORTCMD"
  if [ "$PURGE" -eq 1 ]; then
    if has docker; then docker ps -aq --filter "name=^example-" 2>/dev/null | xargs -r docker rm -f >/dev/null 2>&1 || true; fi
    rm -rf "$API_DIR/data" "$API_DIR/backups" "$API_DIR/panel.db" "$API_DIR"/panel.db-* "$ENV_FILE" "$API_DIR/servers.json"
    ok "Data, database, backup, dan pengaturan dihapus"
  else
    say "Data tetap aman. Untuk menghapus semuanya: ./install.sh uninstall --purge --yes"
  fi
  say "Kode sumber, Docker, dan Cloudflare Tunnel tidak dihapus."
}

case "$CMD" in
  help)       usage;;
  status)     do_status;;
  notice)     show_update_notice || true;;
  check)      show_update_notice fresh || say "✅ example-api sudah versi terbaru.";;
  uninstall)  need_root; do_uninstall;;
  all)        need_root; do_install;;
  update)
    need_root
    # Tarik kode dulu, lalu jalankan ulang skrip yang baru (install.sh sendiri bisa ikut berubah).
    if [ -z "${UPDATE_PULLED:-}" ] && is_repo; then
      pull_code
      rest=(${ORIG_ARGS[@]+"${ORIG_ARGS[@]}"})
      if [ "${rest[0]:-}" = update ]; then rest=("${rest[@]:1}"); fi
      UPDATE_PULLED=1 exec bash "$SELF" update ${rest[@]+"${rest[@]}"}
    fi
    do_install;;
esac
