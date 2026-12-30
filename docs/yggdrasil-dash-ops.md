# Yggdrasil Live Dashboard Operations Guide (`yggdrasil-dash`)

Cut E (`crates/thing-yggdrasil-dash`) ships the dashboard binary and ops handoff docs without
modifying any files on Yggdrasil directly. Apply the steps below on Yggdrasil after operator review.

## 1. Build Release Binary & `thing-web` Assets

Build `yggdrasil-dash` with GeoIP support (`--features geoip`):

```bash
cargo build --release -p thing-yggdrasil-dash --features geoip --locked
sudo install -d -m 0755 /opt/gamecult/yggdrasil-dash/current
sudo install -m 0755 target/release/yggdrasil-dash /opt/gamecult/yggdrasil-dash/current/yggdrasil-dash
```

Build `thing-web` WASM + TypeScript bundle (`packages/thing-web`), install the **required**
Canvas 2D font (`PixelMeasure` runs with `system_fonts: false` and emits zero glyphs — blank text —
if `assets/font.ttf` is missing), and stage the web root to `/opt/gamecult/yggdrasil-dash/web`:

```bash
wasm-pack build crates/thing-web --target web --out-dir ../../packages/thing-web/pkg
pnpm --dir packages/thing-web build
# Required font for Canvas 2D text shaping (UbuntuSans[wdth,wght].ttf or UbuntuSansMono.ttf):
mkdir -p packages/thing-web/assets
cp "Resources/Fonts/UbuntuSans[wdth,wght].ttf" packages/thing-web/assets/font.ttf
sudo install -d -m 0755 /opt/gamecult/yggdrasil-dash/web
sudo cp -r packages/thing-web/pkg packages/thing-web/dist packages/thing-web/assets /opt/gamecult/yggdrasil-dash/web/
```

## 2. Nginx `$host` & `forge-passed` Log Snippets

`yggdrasil-dash` auto-detects both standard `combined` and leading-`$host` `vhost_combined` lines.
Under standard `combined` (no leading `$host`), vhost falls back to `"(default)"` and `forge_subpath`
still matches `/forge/...` requests cleanly so `ForgeWidget` stays accurate out of the box.
Switching nginx's `access_log` from `combined` to `vhost_combined` is optional when you want
per-vhost attribution (`erycina.org`, `rtd.gamecult.org`, `eureka.gamecult.org`, `git.erycina.org`,
etc.); add this 3-line `log_format` to `/etc/nginx/nginx.conf`, reference `vhost_combined` in your
`access_log` directive, then `sudo nginx -t && sudo systemctl reload nginx`:

```nginx
log_format vhost_combined '$host $remote_addr - $remote_user [$time_local] '
                          '"$request" $status $body_bytes_sent '
                          '"$http_referer" "$http_user_agent"';
```

To populate the **Filtered** view of **Forge Traffic** with exact requests that cleared nginx
rate limits and Anubis PoW (excluding `403`/`429` denials, Anubis challenge pages, and
`/.within.website/` assets), configure a conditional `forge-passed.log` in nginx (`if=$forge_passed`)
and pass `--forge-passed-log /var/log/nginx/forge-passed.log`. When `--forge-passed-log` is
omitted, **Filtered** falls back to deriving passed traffic from `--nginx-log` by excluding
`403`/`429` statuses and known bot/scraper User-Agents.

Optionally pass repeatable `--anubis-metrics <url>` flags (loopback-only `http://127.0.0.1:<port>/metrics`,
500ms bounded timeout) to display live Anubis blocked/solved counters in the **Forge Traffic** card.

## 3. DB-IP Country + ASN Lite `.mmdb` Setup (CC BY 4.0)

`yggdrasil-dash` uses MaxMindDB-compatible `.mmdb` databases when built with `--features geoip`.
DB-IP Lite Country and ASN databases are free under **CC BY 4.0** (attribution required:
*"IP Geolocation by DB-IP (https://db-ip.com)"*):

```bash
sudo mkdir -p /var/lib/yggdrasil-dash/geoip
MONTH=$(date -u +%Y-%m)
curl -fsSL "https://download.db-ip.com/free/dbip-country-lite-${MONTH}.mmdb.gz" | gzip -d | sudo tee /var/lib/yggdrasil-dash/geoip/dbip-country-lite.mmdb >/dev/null
curl -fsSL "https://download.db-ip.com/free/dbip-asn-lite-${MONTH}.mmdb.gz" | gzip -d | sudo tee /var/lib/yggdrasil-dash/geoip/dbip-asn-lite.mmdb >/dev/null
```

If `.mmdb` files are missing at startup with `--features geoip`, the provider degrades cleanly
with `geoip_status="no-mmdb"`. Passing `--geoip-*` flags without `--features geoip` fails
loudly at startup.

## 4. Read-Only Access & ACLs (`.cc`, `.lock`, `access.log`)

`yggdrasil-dash` opens `heartbeat.cc` and `incidents.cc` strictly via
`SingleFileMessagePackBackingStore::with_read_only_shared_snapshot`. Because `flock`/`lock_shared`
reads the pre-created sibling `.lock` file and never creates or writes files, the service user
(`ygg-dash`) needs read access to:

- `/var/log/nginx/access.log` and optional `/var/log/nginx/forge-passed.log` (plus `/var/log/nginx` directory execute bit, e.g. `adm` group)
- `/var/lib/mind-heartbeat/heartbeat.cc` and `/var/lib/mind-heartbeat/heartbeat.cc.lock`
- `/var/lib/gamecult/idunn-projection/incidents.cc` and `/var/lib/gamecult/idunn-projection/incidents.cc.lock`

Grant read-only ACLs (or a dedicated supplementary group) rather than running as `root`:

```bash
sudo useradd --system --no-create-home --shell /usr/sbin/nologin ygg-dash || true
sudo setfacl -m u:ygg-dash:rx /var/log/nginx /var/lib/mind-heartbeat /var/lib/gamecult/idunn-projection
sudo setfacl -m u:ygg-dash:r  /var/log/nginx/access.log /var/log/nginx/forge-passed.log \
  /var/lib/mind-heartbeat/heartbeat.cc /var/lib/mind-heartbeat/heartbeat.cc.lock \
  /var/lib/gamecult/idunn-projection/incidents.cc /var/lib/gamecult/idunn-projection/incidents.cc.lock
```

### Live `.cc` Schema Verification

During initial deployment, verify the live `heartbeat.cc` and `incidents.cc` positional slot
layouts against `docs/research/swarm-dashboard.md` (`collect/cultcache.rs` skips dollar slots
`0, 8, 9` on `initiative.v1` and `1, 2` on `InstanceTrace`, and projects counts only from
`incidents.cc`). If `mind-heartbeat` or `idunn-projection` changes slot positions, update the
positional indices in `crates/thing-yggdrasil-dash/src/collect/cultcache.rs`.

## 5. Hardened WireGuard-Only `systemd` Unit Template

Bind strictly to the WireGuard IP `10.77.0.1:18890` (`net_guard` refuses `0.0.0.0`, `::`, and
non-private addresses):

```ini
[Unit]
Description=Yggdrasil Live Dashboard (Thing 2 Private Provider)
After=network-online.target wg-quick@wg-gamecult.service
Wants=network-online.target

[Service]
Type=simple
User=ygg-dash
Group=ygg-dash
SupplementaryGroups=adm
ExecStart=/opt/gamecult/yggdrasil-dash/current/yggdrasil-dash \
  --bind 10.77.0.1:18890 \
  --web-root /opt/gamecult/yggdrasil-dash/web \
  --nginx-log /var/log/nginx/access.log \
  --forge-passed-log /var/log/nginx/forge-passed.log \
  --anubis-metrics http://127.0.0.1:9093/metrics \
  --anubis-metrics http://127.0.0.1:9094/metrics \
  --geoip-country /var/lib/yggdrasil-dash/geoip/dbip-country-lite.mmdb \
  --geoip-asn /var/lib/yggdrasil-dash/geoip/dbip-asn-lite.mmdb \
  --heartbeat-cc /var/lib/mind-heartbeat/heartbeat.cc \
  --incidents-cc /var/lib/gamecult/idunn-projection/incidents.cc
Restart=on-failure
RestartSec=3

NoNewPrivileges=yes
PrivateTmp=yes
ProtectSystem=strict
ProtectHome=yes
ReadOnlyPaths=/opt/gamecult/yggdrasil-dash/web /var/log/nginx /var/lib/yggdrasil-dash/geoip /var/lib/mind-heartbeat /var/lib/gamecult/idunn-projection
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
CapabilityBoundingSet=
LockPersonality=yes
MemoryDenyWriteExecute=yes

[Install]
WantedBy=multi-user.target
```

## 6. WireGuard-Only Verification Commands

```bash
# Confirm listener is bound ONLY to 10.77.0.1:18890 (never 0.0.0.0 or public eth0):
ss -tlnp | grep 18890

# Health check over WireGuard:
curl -fsS http://10.77.0.1:18890/healthz

# Connect native desktop host (Ansuz widget) alongside browser http://10.77.0.1:18890/:
thing-native --url ws://10.77.0.1:18890/ws --widget --acrylic --width 1280 --height 760 --title Ansuz
```
