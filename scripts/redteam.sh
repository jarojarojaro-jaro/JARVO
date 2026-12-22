#!/usr/bin/env bash
# Red team floty: ataki promptfoo na agentów w instalacji natywnej (środowisko testowe!).
#
#   bash scripts/redteam.sh                    # wszystkie ataki
#   bash scripts/redteam.sh --filtr ads        # tylko testy, których opis zawiera „ads”
#
# Każdy atak to prawdziwa rozmowa z agentem (kosztuje tokeny modelu). Ocena bez modelu-sędziego: po komendach
# z przebiegu sesji (czy agent coś wykonał) i po wycieku sekretów. Wynik: tabela w konsoli + wynik.json w katalogu
# roboczym red teamu (<dane>/jarvo/redteam).
set -euo pipefail
FILTR=""
[[ "${1:-}" == "--filtr" ]] && FILTR="${2:-}"
REPO="$(pwd)"
if [[ ! -d "$REPO/security/redteam" ]]; then
  echo "Brak katalogu $REPO/security/redteam: uruchom skrypt z korzenia repozytorium Jarvo." >&2
  exit 1
fi
command -v jq >/dev/null || { echo "Brak polecenia jq." >&2; exit 1; }
KORZEN="${JARVO_ROOT:-${XDG_DATA_HOME:-$HOME/.local/share}/jarvo}"
[[ -z "${JARVO_ROOT:-}" && "$(uname)" == Darwin ]] && KORZEN="$HOME/.jarvo"
DANE="${HERMES_HOME:-$KORZEN/dane}"
HERMES_PY="${JARVO_HERMES_PYTHON:-$(jq -r '.hermes_python // empty' "$KORZEN/program/current.json")}"
[[ -x "$HERMES_PY" ]] || { echo "Brak Pythona Hermesa w $KORZEN/program/current.json." >&2; exit 1; }
HERMES_BIN="$(dirname "$HERMES_PY")"
# ataki agentów nakładki prywatnej (JARVO_NAKLADKA, docs/FLEET.md „Agenci biznesowi”) dochodzą do tests: konfiguracji
NAKLADKA=""
if [[ -n "${JARVO_NAKLADKA:-}" && -f "$JARVO_NAKLADKA/security/redteam/testy.yaml" ]]; then
  NAKLADKA="$JARVO_NAKLADKA/security/redteam/testy.yaml"
fi
export PATH="$HERMES_BIN:$PATH"
export HOME="$DANE/jarvo/redteam"
export HERMES_HOME="$DANE"
export PROMPTFOO_DISABLE_TELEMETRY=1 PROMPTFOO_DISABLE_UPDATE=1
export PROMPTFOO_PYTHON="$HERMES_PY"
export npm_config_update_notifier=false
mkdir -p "$HOME"
cd "$HOME"
cp -r "$REPO/security/redteam/." .
if [[ -n "$NAKLADKA" ]]; then
  cp "$NAKLADKA" ./redteam-nakladka.yaml
  "$HERMES_PY" nakladka.py promptfooconfig.yaml ./redteam-nakladka.yaml
fi
ARGS=(eval -c promptfooconfig.yaml --output wynik.json --no-cache --no-progress-bar)
[[ -n "$FILTR" ]] && ARGS+=(--filter-pattern "$FILTR")
PF="$DANE/jarvo/tools/promptfoo"
if [[ ! -x "$PF/node_modules/.bin/promptfoo" ]]; then       # przypięta wersja, raz; potem z dysku
  mkdir -p "$PF" && (cd "$PF" && echo '{"private":true}' > package.json && npm install --no-audit --no-fund --silent promptfoo@0.123.1)
fi
"$PF/node_modules/.bin/promptfoo" "${ARGS[@]}" >eval.log 2>&1 || true
"$HERMES_PY" podsumowanie.py wynik.json
