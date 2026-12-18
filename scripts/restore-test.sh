#!/usr/bin/env bash
# Miesięczny test odtworzenia backupu (cron hosta: 40 4 1 * *). Odtwarza ostatni snapshot do katalogu
# tymczasowego i sprawdza, czy kluczowe pliki są czytelne. Wynik → /srv/jarvo/backups/restore-test.log.
set -euo pipefail
RESTIC_ENV="${JARVO_RESTIC_ENV:-/srv/jarvo/restic.env}"   # root, 0600, POZA /srv/jarvo/secrets (kontener go nie widzi)
set -a; source "$RESTIC_ENV"; set +a
TMP="$(mktemp -d /srv/jarvo/backups/restore-XXXX)"
trap 'rm -rf "$TMP"' EXIT

restic restore latest --tag jarvo --target "$TMP" --verify >/dev/null
DANE="$TMP/srv/jarvo/data/hermes"
[[ -s "$DANE/config.yaml" && -s "$DANE/profiles/jarvo/config.yaml" && -f "$DANE/jarvo/missions/INDEX.md" ]] || {
  echo "Brak konfiguracji hosta, profilu Jarva lub dziennika misji" >&2
  exit 1
}
shopt -s nullglob
runs=("$TMP"/srv/jarvo/backups/stage/run-*)
[[ ${#runs[@]} == 1 ]] || { echo "Brak jednoznacznego spisu baz dla tej kopii" >&2; exit 1; }
python3 -I "$(dirname "$0")/kopia_sqlite.py" sprawdz "${runs[0]}"
echo "$(date -Is) test odtworzenia OK"
