# setup.sh <editor> <dir>: a fresh home and project for one run.
WORK=${WORK:-${TMPDIR:-/tmp}/qstar-vs-zed}; E=$1; D=$2; S=$(cd "$(dirname "$0")" && pwd); R="${REAL_HOME:-$HOME}"
set -eu
case "$E" in qstar|zed) ;; *) exit 2 ;; esac
mkdir "$D" || { echo "Choose a fresh run name. Keeping $D" >&2; exit 1; }
mkdir "$D/home" "$D/tmp"; [ -d "$WORK/proj-template" ] || python3 -I "$S/gen.py" "$WORK/proj-template"
cp -R "$WORK/proj-template" "$D/proj"
RA=$(PATH="$R/.cargo/bin:$PATH" command -v rust-analyzer)
if [ "$E" = zed ]; then
  # With --user-data-dir, Zed reads its settings from there.
  mkdir -p "$D/zed-data/config"
  cat > "$D/zed-data/config/settings.json" <<J
{
  "telemetry": { "diagnostics": false, "metrics": false },
  "auto_update": false,
  "disable_ai": true,
  "buffer_font_size": 14,
  "session": { "trust_all_worktrees": true },
  "lsp": { "rust-analyzer": { "binary": { "path": "$RA" } } }
}
J
else
  mkdir -p "$D/home/Library/Application Support/qstar"
  printf '{ "tour_seen": true, "auto_update": false, "check_for_updates": false }\n' > "$D/home/Library/Application Support/qstar/settings.json"
fi
