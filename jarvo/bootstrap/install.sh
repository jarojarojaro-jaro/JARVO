#!/usr/bin/env bash
# Jarvo natywnie: instalacja jednym poleceniem na macOS (Apple Silicon) i Linuksie (docs/NATYWNIE.md, L02 i c3).
#
#   curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.sh | bash
#
# Bez sudo, bez Homebrew i bez Dockera. Skrypt zna tylko dwa pliki dla platformy: uv i Pythona 3.13
# (python-build-standalone). Adresy i sumy sha256 są wpisane niżej, te same co w vendor/natywne.lock.json
# (tests/test_natywne_cli.py pilnuje zgodności). Kroki jak w install.ps1:
#   1. platforma: macOS arm64 (Mac z Intelem: odmowa, decyzja I06; Terminal pod Rosettą nie myli wykrycia), Linux
#      x64 i arm64 z glibc; korzeń: $JARVO_ROOT albo ~/.jarvo (macOS), ${XDG_DATA_HOME:-~/.local/share}/jarvo
#      (Linux), jak jarvo/sciezki.py,
#   2. uv i Python do <root>/program/narzedzia/<nazwa>/<wersja>: curl -fL#, suma (sha256sum albo shasum -a 256)
#      przed rozpakowaniem, tar; znacznik .jarvo-suma jak w jarvo/pobieracz.py, więc instalator w Pythonie
#      niczego nie pobiera drugi raz,
#   3. kod Jarva: ref ($JARVO_REF albo gałąź stabilna) -> SHA przez API GitHuba, archiwum commitu do <root>/program/app/<sha12>,
#   4. python3 -I -X utf8 <app>/jarvo/start.py instaluj: dalej instalator w Pythonie (jarvo/instalator.py), już bez
#      JARVO_TOKEN w otoczeniu (klucz był potrzebny tylko do pobrania kodu).
#
# Zmienne (opcjonalne): JARVO_ROOT, JARVO_REF (gałąź, tag albo pełny SHA), JARVO_TOKEN (klucz do prywatnej kopii
# repo: curl dostaje go na wejściu (-K -), więc nie widać go w liście procesów ani na ekranie), JARVO_NO_AUTOSTART=1,
# JARVO_WEB_LOKALNIE=1, JARVO_BEZ_PATH=1 (polecenie jarvo tylko w <root>/bin, bez ~/.local/bin i plików startowych
# powłoki: próby), JARVO_LEKKA=1 (lekka instalacja: sam rdzeń, dodatki później `jarvo dodatki`; instalator dostaje
# ją z otoczenia i zapamiętuje), JARVO_DODATKI (dodatki lekkiej instalacji od razu, np. ocr,lektor), JARVO_DRY_RUN=1
# (tylko plan, bez pobierania i zapisu), JARVO_JEZYK=pl albo en (inaczej język systemu). Zmienna idzie przed bash: curl … | JARVO_LEKKA=1 bash.
# Bash 3.2 (macOS): bez tablic asocjacyjnych, ${x,,} i mapfile. Całość siedzi w funkcji main, więc ucięty transfer
# `curl | bash` niczego nie uruchomi; wczytany przez `source` (testy) skrypt tylko definiuje funkcje.
if [ -z "${BASH_VERSION:-}" ]; then              # `curl … | sh` (dash): czytelna odmowa zamiast błędu pipefail
  echo "JARVO: uruchom ten skrypt przez bash / run this script with bash: curl -fsSL <adres>/install.sh | bash" >&2
  exit 1
fi
set -euo pipefail

REPO_GH="jarojarojaro-jaro/JARVO"
ZNACZNIK="Jarvo natywnie (jarvo instaluj)"      # ten sam co w jarvo/instalator.py

# Język komputera, jak w jarvo/angielski.py: JARVO_JEZYK=pl|en, na macOS pierwszy język systemu, na Linuksie locale.
# Każdy tekst dla człowieka to para: po polsku, po angielsku.
jezyk() {
  local l
  l="${JARVO_JEZYK:-}"
  case "${l//[[:space:]]/}" in
    [pP][lL]) echo pl; return 0 ;;
    [eE][nN]) echo en; return 0 ;;
  esac
  if [ "$(uname -s)" = Darwin ]; then
    l="$(/usr/bin/defaults read -g AppleLanguages 2>/dev/null | sed -n 's/^[^A-Za-z]*\([A-Za-z][A-Za-z-]*\).*/\1/p' | head -n 1 || true)"
  else
    l="${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}"
  fi
  case "$l" in [pP][lL]|[pP][lL][-_.@]*) echo pl ;; *) echo en ;; esac
}
JEZYK="$(jezyk)"
t() { if [ "$JEZYK" = pl ]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }

say() { printf '[jarvo] %s\n' "$(t "$1" "${2:-$1}")"; }
plan() { printf '  (%s) %s\n' "$(t 'na sucho' 'dry run')" "$(t "$1" "${2:-$1}")"; }
die() { printf 'JARVO: %s\n' "$(t "$1" "$2")" >&2; exit 1; }

# plik <platforma> <nazwa>: ustawia U (adres), S (sha256), P (ile katalogów zdjąć), K (katalog wersji), F (format)
# z vendor/natywne.lock.json: uv 0.14.0, python313 3.13.17+20261021
plik() {
  case "$1:$2" in
    macos-arm64:uv) K=0.14.0; P=1; F=tar.gz
      U='https://github.com/astral-sh/uv/releases/download/0.14.0/uv-aarch64-apple-darwin.tar.gz'
      S=9f29a3f22aff771cb5695eb5e3f77e359177e6d09ea0278b0aa3928ec6b63fb1 ;;
    macos-arm64:python313) K=3.13.17; P=1; F=tar.gz
      U='https://github.com/astral-sh/python-build-standalone/releases/download/20261021/cpython-3.13.17%2B20261021-aarch64-apple-darwin-install_only_stripped.tar.gz'
      S=8dc60610a82f1e73be7faf964383e02520f95f6e39592a5c37c3809f5a7b798e ;;
    linux-x64:uv) K=0.14.0; P=1; F=tar.gz
      U='https://github.com/astral-sh/uv/releases/download/0.14.0/uv-x86_64-unknown-linux-gnu.tar.gz'
      S=5ef099434875a9c9178db4c6d058b829f9b0619aaf9258ee38dec848acc216b9 ;;
    linux-x64:python313) K=3.13.17; P=1; F=tar.gz
      U='https://github.com/astral-sh/python-build-standalone/releases/download/20261021/cpython-3.13.17%2B20261021-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz'
      S=f829adc9d888e76c8801b4799ed444188d35239fcae3a9808a99ec5cb0d8d92c ;;
    linux-arm64:uv) K=0.14.0; P=1; F=tar.gz
      U='https://github.com/astral-sh/uv/releases/download/0.14.0/uv-aarch64-unknown-linux-gnu.tar.gz'
      S=8c02faed8eca1fba99194a9ee56c4795ff78d894bb28559cc2898257d7a88fef ;;
    linux-arm64:python313) K=3.13.17; P=1; F=tar.gz
      U='https://github.com/astral-sh/python-build-standalone/releases/download/20261021/cpython-3.13.17%2B20261021-aarch64-unknown-linux-gnu-install_only_stripped.tar.gz'
      S=c6857c65b996701a5da104cbb49b35249c0c026dc0664239b04f7156aa88326a ;;
    *) return 1 ;;
  esac
}

platforma() {   # ustawia PLATFORMA
  local s m
  s="$(uname -s)"
  m="$(uname -m)"
  case "$s" in
    Darwin)
      # Terminal pod Rosettą podaje x86_64 także na Apple Silicon; sysctl mówi, jaki jest procesor
      if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = "1" ]; then m=arm64; fi
      case "$m" in
        arm64|aarch64) PLATFORMA=macos-arm64 ;;
        *) die "Jarvo nie działa na Macach z procesorem Intel: Hermes ich nie wspiera (docs/NATYWNIE.md, decyzja I06). Potrzebny Mac z Apple Silicon (M1 i nowsze)." \
               "Jarvo doesn't run on Macs with an Intel processor: Hermes doesn't support them (docs/NATYWNIE.md, decision I06). You need a Mac with Apple Silicon (M1 or newer)." ;;
      esac ;;
    Linux)
      case "$m" in
        x86_64|amd64) PLATFORMA=linux-x64 ;;
        aarch64|arm64) PLATFORMA=linux-arm64 ;;
        *) die "Jarvo na Linuksie działa na x86_64 i aarch64, a ten komputer ma $m." \
               "On Linux Jarvo runs on x86_64 and aarch64, but this computer is $m." ;;
      esac
      if ls /lib/ld-musl-* >/dev/null 2>&1 && ! ls /lib/ld-linux* /lib64/ld-linux* >/dev/null 2>&1; then
        die "Ten Linux używa biblioteki musl (np. Alpine), a Python Jarva potrzebuje glibc." \
            "This Linux uses musl (e.g. Alpine), but Jarvo's Python needs glibc."
      fi ;;
    *) s="$(t "Ten skrypt jest dla macOS i Linuksa (system: $s). Na Windows:" "This script is for macOS and Linux (system: $s). On Windows:") irm https://raw.githubusercontent.com/$REPO_GH/main/jarvo/bootstrap/install.ps1 | iex"
       die "$s" "$s" ;;
  esac
}

katalogi() {   # ROOT, PROGRAM, POBRANE jak jarvo/sciezki.py
  local cache
  if [ -n "${JARVO_ROOT:-}" ] && [ "${JARVO_ROOT%/}" != "${XDG_DATA_HOME:-$HOME/.local/share}/jarvo" ]; then
    # JARVO_ROOT równy domyślnemu korzeniowi niczego nie przenosi (jak jarvo/sciezki.py: logi i cache w XDG)
    ROOT="$JARVO_ROOT"
    case "$ROOT" in "~"/*) ROOT="$HOME/${ROOT#\~/}" ;; esac
    case "$ROOT" in /*) ;; *) ROOT="$PWD/$ROOT" ;; esac
    export JARVO_ROOT="$ROOT"
    cache="$ROOT/cache"
  elif [ "$PLATFORMA" = macos-arm64 ]; then
    ROOT="$HOME/.jarvo"            # bez spacji (nie ~/Library/Application Support): skille mają niecytowane ścieżki
    cache="$ROOT/cache"
  else
    ROOT="${XDG_DATA_HOME:-$HOME/.local/share}/jarvo"
    cache="${XDG_CACHE_HOME:-$HOME/.cache}/jarvo"
  fi
  PROGRAM="$ROOT/program"
  POBRANE="$cache/pobrane"
}

suma() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# serwer, który przyjął połączenie i zamilkł, nie wstrzyma instalacji: koniec po minucie bez ani jednego bajtu
LIMITY=(--connect-timeout 30 --speed-limit 1 --speed-time 60)

pobierz() {   # <adres> <cel> <sha256>: plik z dobrą sumą zostaje; zła suma = plik usunięty i koniec
  local url="$1" cel="$2" sha="$3" jest
  if [ -f "$cel" ] && [ "$(suma "$cel")" = "$sha" ]; then return 0; fi
  mkdir -p "$(dirname "$cel")"
  rm -f "$cel.czesc"
  curl -fL# "${LIMITY[@]}" --retry 3 --retry-delay 2 -o "$cel.czesc" "$url" \
    || die "Nie udało się pobrać $url (sieć?). Uruchom polecenie ponownie." \
           "Couldn't download $url (network?). Run the command again."
  jest="$(suma "$cel.czesc")"
  if [ "$jest" != "$sha" ]; then
    rm -f "$cel.czesc"
    die "Suma sha256 pliku $url się nie zgadza (jest ${jest:0:12}…, ma być ${sha:0:12}…). Plik usunięty, niczego nie uruchomiłem." \
        "The sha256 checksum of $url doesn't match (it is ${jest:0:12}…, it should be ${sha:0:12}…). The file was deleted, nothing was run."
  fi
  mv -f "$cel.czesc" "$cel"
}

narzedzie() {   # <nazwa>: do $PROGRAM/narzedzia/<nazwa>/<wersja>; ustawia KAT
  local nazwa="$1" arch bin wariant nowy stary
  plik "$PLATFORMA" "$nazwa" \
    || die "Brak pliku $nazwa dla $PLATFORMA w tym skrypcie." "This script has no $nazwa file for $PLATFORMA."
  KAT="$PROGRAM/narzedzia/$nazwa/$K"
  bin=uv
  if [ "$nazwa" = python313 ]; then bin=bin/python3; fi
  wariant="$PROGRAM/narzedzia/$nazwa/r${S:0:12}"
  if [ -f "$KAT/$bin" ] && [ -f "$KAT/.jarvo-suma" ] && [ "$(tr -d '[:space:]' < "$KAT/.jarvo-suma")" = "$S" ]; then
    say "$nazwa $K: już jest" "$nazwa $K: already there"
    return 0
  fi
  if [ -f "$wariant/$bin" ] && [ -f "$wariant/.jarvo-suma" ] && [ "$(tr -d '[:space:]' < "$wariant/.jarvo-suma")" = "$S" ]; then
    KAT="$wariant"
    say "$nazwa $K: już jest" "$nazwa $K: already there"
    return 0
  fi
  if [ -e "$KAT" ]; then KAT="$wariant"; fi
  arch="$POBRANE/${S:0:16}-${U##*/}"
  if [ "$DRY" = 1 ]; then
    plan "pobierz $U" "download $U"
    plan "  sha256 $S -> $arch"
    plan "  rozpakuj ($F, poziom $P) -> $KAT" "  unpack ($F, level $P) -> $KAT"
    return 0
  fi
  say "pobieram $nazwa $K" "downloading $nazwa $K"
  pobierz "$U" "$arch" "$S"
  mkdir -p "${KAT%/*}"
  nowy=$(mktemp -d "${KAT%/*}/.nowy.XXXXXXXX")
  tar -xzf "$arch" -C "$nowy" --strip-components="$P" \
    || die "Nie udało się rozpakować $arch." "Couldn't unpack $arch."
  [ -f "$nowy/$bin" ] || die "Brak programu $bin w $arch." "Missing $bin in $arch."
  printf '%s\n' "$S" > "$nowy/.jarvo-suma"
  stary=""
  if [ -e "$KAT" ]; then
    stary="$KAT.stary-$$"
    [ ! -e "$stary" ] || die "Katalog kopii jest zajęty: $stary" "Backup directory in use: $stary"
    mv "$KAT" "$stary"
  fi
  if ! mv "$nowy" "$KAT"; then
    if [ -n "$stary" ] && [ ! -e "$KAT" ]; then mv "$stary" "$KAT"; fi
    die "Nie udało się zapisać $KAT." "Couldn't install $KAT."
  fi
  say "$nazwa $K: $KAT"
}

naglowki() {   # konfiguracja curl na wejście (-K -): klucz nie trafia do argv (ps) ani na ekran
  if [ -n "${JARVO_TOKEN:-}" ]; then printf 'header = "Authorization: Bearer %s"\n' "$JARVO_TOKEN"; fi
}

ukryty() { if [ -n "${JARVO_TOKEN:-}" ]; then printf ' (Authorization: Bearer <%s>)' "$(t ukryty hidden)"; fi; }

wersja() {   # ustawia SHA: pełny SHA z JARVO_REF albo z API (Accept: application/vnd.github.sha = sam SHA, bez JSON)
  local ref="${JARVO_REF:-stabilna}" adres
  REF="$ref"                       # do .jarvo-ref: `jarvo update` sprawdza potem ten sam ref (jarvo/aktualizacja.py)
  if printf '%s' "$ref" | grep -Eq '^[0-9a-fA-F]{40}$'; then
    SHA="$(printf '%s' "$ref" | tr 'A-F' 'a-f')"
    return 0
  fi
  adres="https://api.github.com/repos/$REPO_GH/commits/$ref"
  if [ "$DRY" = 1 ]; then
    plan "GET $adres$(ukryty)"
    SHA="SHA-z-${ref//\//_}"
    return 0
  fi
  SHA="$(naglowki | curl -fsSL "${LIMITY[@]}" -K - -H 'Accept: application/vnd.github.sha' -H 'User-Agent: jarvo-instalator' "$adres")" \
    || die "Nie znalazłem wersji '$ref' w $REPO_GH. Prywatna kopia repo: ustaw JARVO_TOKEN; kopia bez gałęzi stabilna: JARVO_REF=main." \
           "Couldn't find version '$ref' in $REPO_GH. Private copy of the repo: set JARVO_TOKEN; a copy without the stabilna branch: JARVO_REF=main."
  printf '%s' "$SHA" | grep -Eq '^[0-9a-f]{40}$' \
    || die "API GitHuba nie podało SHA dla '$ref'." "The GitHub API gave no SHA for '$ref'."
}

adres_kodu() {   # archiwum commitu $1. Prywatna kopia: API przekierowuje na jednorazowy adres codeload; curl od 7.58
  # nie przenosi nagłówka Authorization na inny host po przekierowaniu, więc klucz trafia tylko do api.github.com
  if [ -n "${JARVO_TOKEN:-}" ]; then printf '%s\n' "https://api.github.com/repos/$REPO_GH/tarball/$1"
  else printf '%s\n' "https://codeload.github.com/$REPO_GH/tar.gz/$1"; fi
}

kod() {   # kod Jarva z commitu $SHA do $PROGRAM/app/<sha12> (bez .git); ustawia APP
  local adres arch
  APP="$PROGRAM/app/${SHA:0:12}"
  adres="$(adres_kodu "$SHA")"
  arch="$POBRANE/jarvo-$SHA.tar.gz"
  if [ "$DRY" = 1 ]; then
    plan "pobierz $adres$(ukryty)" "download $adres$(ukryty)"
    plan "  rozpakuj (tar.gz, poziom 1) -> $APP" "  unpack (tar.gz, level 1) -> $APP"
    return 0
  fi
  if [ -f "$APP/jarvo/start.py" ]; then
    say "kod Jarva ${SHA:0:12}: już jest" "Jarvo code ${SHA:0:12}: already there"
    return 0
  fi
  say "pobieram kod Jarva ${SHA:0:12}" "downloading Jarvo code ${SHA:0:12}"
  mkdir -p "$POBRANE"
  rm -f "$arch"
  naglowki | curl -fL# "${LIMITY[@]}" -K - -H 'User-Agent: jarvo-instalator' -o "$arch" "$adres" \
    || die "Nie udało się pobrać kodu Jarva ($adres). Uruchom polecenie ponownie." \
           "Couldn't download Jarvo's code ($adres). Run the command again."
  rm -rf "$APP.new"
  mkdir -p "$APP.new"
  tar -xzf "$arch" -C "$APP.new" --strip-components=1 \
    || die "Nie udało się rozpakować kodu Jarva." "Couldn't unpack Jarvo's code."
  [ -f "$APP.new/jarvo/start.py" ] \
    || die "Archiwum $adres nie ma jarvo/start.py (zły ref? ustaw JARVO_REF)." \
           "The archive $adres has no jarvo/start.py (wrong ref? set JARVO_REF)."
  printf '%s\n' "$SHA" > "$APP.new/.jarvo-wersja"
  if [ -n "${REF:-}" ]; then printf '%s\n' "$REF" > "$APP.new/.jarvo-ref"; fi
  rm -rf "$APP"                    # niepełny katalog po przerwanej próbie: mv wsunąłby nowy do środka
  mv "$APP.new" "$APP"
  rm -f "$arch"
}

instalator() {   # python -I -X utf8 <app>/jarvo/start.py instaluj [opcje]
  local py="$PY_KAT/bin/python3"
  set -- -I -X utf8 "$APP/jarvo/start.py" instaluj ${1+"$@"}
  if [ "${JARVO_NO_AUTOSTART:-}" = 1 ]; then set -- "$@" --bez-autostartu; fi
  if [ "${JARVO_WEB_LOKALNIE:-}" = 1 ]; then set -- "$@" --web-lokalnie; fi
  if [ "${JARVO_BEZ_PATH:-}" = 1 ]; then set -- "$@" --bez-path; fi
  if [ "$DRY" = 1 ]; then
    plan "$py $*"
    return 0
  fi
  # bez JARVO_TOKEN: klucz był potrzebny tylko do pobrania kodu, a z otoczenia instalatora przeszedłby do gita, uv,
  # npm i serwisu Jarva (skrypt działa we własnym procesie, więc powłoka właściciela go nie traci)
  unset JARVO_TOKEN
  # przy `curl | bash` wejściem jest sam skrypt: pytania instalatora czytają z terminala, a bez niego z /dev/null
  KOD=0
  if [ -t 0 ]; then
    "$py" "$@" || KOD=$?
  elif (: < /dev/tty) 2>/dev/null; then
    "$py" "$@" < /dev/tty || KOD=$?
  else
    "$py" "$@" < /dev/null || KOD=$?
  fi
  case "$KOD" in
    0) ;;
    *) die "Instalator Jarva zakończył się błędem (opis wyżej)." "Jarvo's installer ended with an error (described above)." ;;
  esac
}

main() {
  DRY="${JARVO_DRY_RUN:-0}"
  KOD=0
  say "Jarvo natywnie: instalacja bez Dockera i bez Homebrew" "Jarvo native: installing without Docker or Homebrew"
  command -v curl >/dev/null 2>&1 \
    || die "Brak programu curl: zainstaluj go menedżerem pakietów i uruchom polecenie ponownie." \
           "curl is missing: install it with your package manager and run the command again."
  command -v tar >/dev/null 2>&1 \
    || die "Brak programu tar: zainstaluj go menedżerem pakietów i uruchom polecenie ponownie." \
           "tar is missing: install it with your package manager and run the command again."
  platforma
  katalogi
  say "platforma $PLATFORMA, katalog $ROOT" "platform $PLATFORMA, folder $ROOT"
  if [ "${JARVO_LEKKA:-}" = 1 ]; then
    say "lekka instalacja (JARVO_LEKKA=1): sam rdzeń${JARVO_DODATKI:+ i dodatki: $JARVO_DODATKI}; reszta później: jarvo dodatki" \
        "light installation (JARVO_LEKKA=1): just the core${JARVO_DODATKI:+ and the add-ons: $JARVO_DODATKI}; the rest later: jarvo dodatki"
  fi
  narzedzie uv
  narzedzie python313
  PY_KAT="$KAT"
  wersja
  kod
  instalator ${1+"$@"}
  if [ "$DRY" = 1 ]; then return 0; fi
  if [ "${JARVO_BEZ_PATH:-}" = 1 ]; then
    say "Gotowe. Polecenie: $ROOT/bin/jarvo (PATH bez zmian: JARVO_BEZ_PATH=1), np. $ROOT/bin/jarvo panel." \
        "Done. Command: $ROOT/bin/jarvo (PATH unchanged: JARVO_BEZ_PATH=1), e.g. $ROOT/bin/jarvo panel."
    return 0
  fi
  case ":$PATH:" in
    *":$HOME/.local/bin:"*) say "Gotowe. Polecenia: jarvo (rozmowa w terminalu), jarvo panel, jarvo status, jarvo doctor." \
                                "Done. Commands: jarvo (chat in the terminal), jarvo panel, jarvo status, jarvo doctor." ;;
    *) if [ "$PLATFORMA" = macos-arm64 ]; then kiedy="$(t "w nowym oknie Terminala" "in a new Terminal window")"
       else kiedy="$(t "po ponownym zalogowaniu (terminal w GNOME i KDE nie czyta ~/.profile)" "after you log in again (the GNOME and KDE terminals don't read ~/.profile)")"; fi
       say "Gotowe. Polecenie jarvo zadziała $kiedy; od razu: pełną ścieżką z wiersza „Polecenia” wyżej albo po export PATH=\"\$HOME/.local/bin:\$PATH\"." \
           "Done. The jarvo command will work $kiedy; right now: use the full path from the Commands line above or run export PATH=\"\$HOME/.local/bin:\$PATH\"." ;;
  esac
}

if [ -n "${BASH_SOURCE[0]:-}" ] && [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0          # wczytany przez source (testy): tylko funkcje
fi
main ${1+"$@"}
