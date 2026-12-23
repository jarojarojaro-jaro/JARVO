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
#      (Linux), jak rust/jarvo-fundament/src/sciezki.rs,
#   2. uv i Python do <root>/program/narzedzia/<nazwa>/<wersja>: curl -fL#, suma (sha256sum albo shasum -a 256)
#      przed rozpakowaniem, tar; znacznik .jarvo-suma jak w rust/jarvo-logika-instalacji/src/pobieracz.rs, więc instalator w Pythonie
#      niczego nie pobiera drugi raz,
#   3. kod Jarva: ref ($JARVO_REF albo gałąź stabilna) -> SHA przez API GitHuba, archiwum commitu do <root>/program/app/<sha12>,
#      potem moduł natywny jarvo_rdzen tego kodu: python3 <app>/scripts/rdzen.py zapewnij (wydanie GitHuba z sumą),
#   4. python3 -I -X utf8 <app>/jarvo/start.py instaluj: dalej instalator w Pythonie (rust/jarvo-logika-instalacji/src/instalator.rs), już bez
#      JARVO_TOKEN w otoczeniu (klucz był potrzebny tylko do pobrania kodu).
#
# Zmienne (opcjonalne): JARVO_ROOT, JARVO_REF (gałąź, tag albo pełny SHA), JARVO_TOKEN (klucz do prywatnej kopii
# repo: curl dostaje go na wejściu (-K -), więc nie widać go w liście procesów ani na ekranie), JARVO_NO_AUTOSTART=1,
# JARVO_WEB_LOKALNIE=1, JARVO_BEZ_PATH=1 (polecenie jarvo tylko w <root>/bin, bez ~/.local/bin i plików startowych
# powłoki: próby), JARVO_LEKKA=1 (lekka instalacja: sam rdzeń, dodatki później `jarvo dodatki`; instalator dostaje
# ją z otoczenia i zapamiętuje), JARVO_DODATKI (dodatki lekkiej instalacji od razu, np. ocr,lektor), JARVO_DRY_RUN=1
# (tylko plan, bez pobierania i zapisu), JARVO_EKRAN=0 (bez żywego ekranu). Zmienna idzie przed bash:
# curl … | JARVO_LEKKA=1 bash.
# Na terminalu skrypt pokazuje robota i jedną żywą linię postępu, a szczegóły pisze do <logi>/instalacja.log; potem
# oddaje ekran instalatorowi zmienną JARVO_EKRAN (rust/jarvo-logika-instalacji/src/ekran.rs). W potoku, w CI, przy
# TERM=dumb i NO_COLOR: zwykły tekst linia po linii (zawsze po polsku: czyta go CI i `jarvo update`).
# Ekran i błędy mówią językiem komputera (funkcja jezyk): polski albo, przy każdym innym, angielski.
# Zmienna tuż przed znakiem spoza ASCII zawsze w klamrach (${x}▄): bash 3.2 od Apple bierze bajty znaku za część nazwy.
# Bash 3.2 (macOS): bez tablic asocjacyjnych, ${x,,} i mapfile. Całość siedzi w funkcji main, więc ucięty transfer
# `curl | bash` niczego nie uruchomi; wczytany przez `source` (testy) skrypt tylko definiuje funkcje.
if [ -z "${BASH_VERSION:-}" ]; then              # `curl … | sh` (dash): czytelna odmowa zamiast błędu pipefail
  case "${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}" in
    pl*) echo "JARVO: uruchom ten skrypt przez bash: curl -fsSL https://jarvo.pl/install.sh | bash" >&2 ;;
    *) echo "JARVO: run this script with bash: curl -fsSL https://jarvo.pl/install.sh | bash" >&2 ;;
  esac
  exit 1
fi
set -euo pipefail

REPO_GH="jarojarojaro-jaro/JARVO"
ZNACZNIK="Jarvo natywnie (jarvo instaluj)"      # ten sam co w rust/jarvo-logika-instalacji/src/instalator.rs

JEZYK=''                 # pl | en, ustawia go jezyk przy pierwszym tekście
ZNAKI=utf8               # ascii = konsola bez UTF-8 (ekran_start)
EKRAN=0                  # 1 = żywy ekran (ekran_start), 0 = linia po linii
CURL_POSTEP=-#           # pasek curl; na żywym ekranie cisza (-sS), bo postęp rysuje linia

say() { if [ "$EKRAN" = 1 ]; then dziennik "$*"; else printf '[jarvo] %s\n' "$*"; fi; }
plan() { printf '  (na sucho) %s\n' "$*"; }
die() {   # <komunikat po polsku> <po angielsku> [siec]
  t "$1" "$2"
  if [ "$EKRAN" = 1 ]; then ekran_blad "$T" "${3:-}"; else printf 'JARVO: %s\n' "$T" >&2; fi
  exit 1
}

# ---------------------------------------------------------------- żywy ekran
# Robot, napis i czasy te same co w rust/jarvo-logika-instalacji/src/ekran.rs (pilnuje tests/test_natywne_cli.py).
CZAS_LEKKA=310
CZAS_PELNA=460
ROBOT='................kk....
...............kggk...
...............kggk...
...kkkkkkkkkkkkksk....
..kwwwwwwwwwwwwwwwk...
.kwwwwwwwwwwwwwwwwwk..
krwwbbbbbbbbbbbbbwwrk.
rrwwbbbbbbbbbbbbbwwrr.
rrwwbbggbbggbbbbbwwrr.
rrwwbbggbbbbggbbbwwrr.
rrwwbbggbbggbbbbbwwrr.
rrwwbbbbbbbbbbbbbwwrr.
krwwwwwwwwwwwwwwwwsrk.
.kwsssssssssssssssk...
..kkkkrrrbbbrrrkkkk...
...krrrrrbbbrrrrrk....
..krrkrrrbbbrggkrrk...
..kddkrrrbbbrrrkddk...
..kwwkdddbbbdddkwwk...
...kkknnnnnnnnnkkk....
....kwwwrk..krwwwk....
....kkkkkk..kkkkkk....'
NAPIS='..##...##...###...#..#...##....
...#..#..#..#..#..#..#..#..#...
...#..####..###...#..#..#..#...
#..#..#..#..#.#....##...#..#.gg
.##...#..#..#..#...##....##..gg
...............................'
ROBOT_ASCII='   .---------.o   
 [|  |  >     |]  
  \-----------/   
    /|  #  |\     
     |_____|      
     _|   |_      '

dziennik() { printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >> "$LOG"; }

jezyk() {   # ustawia JEZYK jak ekran.rs: macOS z ustawień systemu (pierwszy z AppleLanguages), Linux z locale
  local l
  if [ "$(uname -s)" = Darwin ]; then
    l="$(defaults read -g AppleLanguages 2>/dev/null | sed -n 's/^[^A-Za-z]*\([A-Za-z][A-Za-z-]*\).*/\1/p' | head -n 1 || true)"
  else
    l="${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}"
  fi
  case "$l" in pl|pl[-_.@]*) JEZYK=pl ;; *) JEZYK=en ;; esac
}

t() {   # <po polsku> <po angielsku>: ustawia T
  local q='"'
  if [ -z "$JEZYK" ]; then jezyk; fi
  if [ "$JEZYK" = en ]; then T="$2"; return 0; fi
  T="$1"
  if [ "$ZNAKI" = ascii ]; then
    T="${T//ą/a}"; T="${T//ć/c}"; T="${T//ę/e}"; T="${T//ł/l}"; T="${T//ń/n}"; T="${T//ó/o}"; T="${T//ś/s}"
    T="${T//ż/z}"; T="${T//ź/z}"; T="${T//Ż/Z}"; T="${T//Ś/S}"; T="${T//Ł/L}"
    T="${T//„/$q}"; T="${T//”/$q}"
  fi
}

barwa() {   # <litera z rysunku> <38 tekst | 48 tło>: ustawia B
  local rgb p
  case "$1" in
    k) rgb='35;43;59' p=235 ;;
    w) rgb='242;241;232' p=255 ;;
    s) rgb='201;197;182' p=250 ;;
    r) rgb='212;33;61' p=160 ;;
    d) rgb='152;22;44' p=88 ;;
    b) rgb='14;18;26' p=233 ;;
    g) rgb='184;255;61' p=155 ;;
    n) rgb='82;92;114' p=60 ;;
    *) B=$(($2 + 1)); return 0 ;;
  esac
  if [ "$KOLORY" = 24 ]; then B="$2;2;$rgb"; else B="$2;5;$p"; fi
}

piksele() {   # <górny wiersz> <dolny wiersz>: ustawia W (dwa wiersze pikseli w jednym wierszu znaków)
  local i=0 g d styl teraz='' znak
  W=''
  while [ "$i" -lt "${#1}" ]; do
    g="${1:$i:1}"; d="${2:$i:1}"; i=$((i + 1))
    if [ "$g$d" = .. ]; then znak=' ' styl=''
    elif [ "$d" = . ]; then barwa "$g" 38; znak='▀' styl="$B"
    elif [ "$g" = . ]; then barwa "$d" 38; znak='▄' styl="$B"
    elif [ "$g" = "$d" ]; then barwa "$g" 38; znak='█' styl="$B"
    else barwa "$g" 38; styl="$B"; barwa "$d" 48; styl="$styl;$B"; znak='▀'; fi
    if [ "$styl" != "$teraz" ]; then W="$W${ESC}[0m${styl:+${ESC}[${styl}m}"; teraz="$styl"; fi
    W="$W$znak"
  done
  W="$W${ESC}[0m"
}

obraz() {   # <rysunek>: ustawia tablicę O (wiersz na element)
  local g d
  O=()
  if [ "$ZNAKI" = ascii ]; then
    while IFS= read -r g; do O+=("$g"); done <<EOF
$1
EOF
    return 0
  fi
  while IFS= read -r g && IFS= read -r d; do piksele "$g" "$d"; O+=("$W"); done <<EOF
$1
EOF
}

naglowek() {
  local minuty=$(((RAZEM + 30) / 60)) lewa obok i gora
  if [ "$ZNAKI" = ascii ]; then obok=("J A R V O"); else obraz "$NAPIS"; obok=("${O[@]}"); fi
  obok+=("")
  if [ -f "$PROGRAM/current.json" ]; then
    t "Sprawdzam tę instalację" "Checking this installation"; obok+=("$T")
    t "i dokładam, czego brakuje." "and adding what's missing."; obok+=("$T")
  else
    t "Wprowadzam się na Twój komputer." "I'm moving into your computer."; obok+=("$T")
    if [ -z "${SSH_CONNECTION:-}${SSH_TTY:-}" ] \
        && { [ "$PLATFORMA" = macos-arm64 ] || [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; }; then
      t "Za około $minuty minut otworzę panel." "Panel opens in $minuty minutes or so."
    else
      t "Za około $minuty minut będę gotowy." "I'll be ready in $minuty min or so."
    fi
    obok+=("$T")
  fi
  printf '\n'
  if [ "$KOLUMNY" -lt 60 ]; then
    for i in "${obok[@]}"; do printf '  %s\n' "$i"; done
  else
    if [ "$ZNAKI" = ascii ]; then obraz "$ROBOT_ASCII"; else obraz "$ROBOT"; fi
    lewa=("${O[@]}")
    gora=$(((${#lewa[@]} - ${#obok[@]} + 1) / 2))
    i=0
    while [ "$i" -lt "${#lewa[@]}" ]; do
      if [ "$i" -ge "$gora" ] && [ $((i - gora)) -lt "${#obok[@]}" ]; then
        printf '  %s   %s\n' "${lewa[$i]}" "${obok[$((i - gora))]}"
      else
        printf '  %s\n' "${lewa[$i]}"
      fi
      i=$((i + 1))
    done
  fi
  printf '\n'
}

rozmiar_okna() {   # ustawia WIERSZE i KOLUMNY
  local rozmiar
  rozmiar="$(stty size 2>/dev/null < /dev/tty || true)"
  case "$rozmiar" in [1-9]*' '[1-9]*) ;; *) rozmiar='24 80' ;; esac
  WIERSZE="${rozmiar% *}"; KOLUMNY="${rozmiar#* }"
}

ekran_start() {   # żywy ekran tylko tam, gdzie terminal go umie; inaczej zostaje linia po linii
  if [ "$DRY" = 1 ] || [ ! -t 1 ] || [ "${JARVO_EKRAN:-}" = 0 ] || [ -n "${NO_COLOR:-}" ] || [ -n "${CI:-}" ]; then
    return 0
  fi
  case "${TERM:-}" in ''|dumb) return 0 ;; esac
  rozmiar_okna
  if [ "$KOLUMNY" -lt 50 ] || [ "$WIERSZE" -lt 12 ]; then return 0; fi
  mkdir -p "$LOGI" 2>/dev/null && : 2>/dev/null >> "$LOGI/instalacja.log" || return 0
  LOG="$LOGI/instalacja.log"
  case "$PLATFORMA:${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    macos-*|*[Uu][Tt][Ff]8*|*[Uu][Tt][Ff]-8*) ;;
    *) ZNAKI=ascii ;;
  esac
  case "${COLORTERM:-}" in truecolor|24bit) KOLORY=24 ;; *) KOLORY=256 ;; esac
  ESC=$'\033'
  if [ "${JARVO_LEKKA:-}" = 1 ]; then RAZEM=$CZAS_LEKKA; else RAZEM=$CZAS_PELNA; fi
  SECONDS=0
  START="$(date +%s)"
  CURL_POSTEP=-sS
  EKRAN=1
  PID_TLA=''
  LINIA=''
  TYKNIEC=0
  OKNO=''                          # 1 = okno zmieniło rozmiar, więc linia rysuje ekran od nowa
  # wciskane klawisze nie psują rysunku; ustawienie terminala wraca przy każdym końcu skryptu
  STTY="$(stty -g 2>/dev/null < /dev/tty || true)"
  trap ekran_koniec EXIT
  trap ekran_przerwane INT TERM
  trap 'OKNO=1' WINCH
  stty -echo 2>/dev/null < /dev/tty || true
  naglowek
  printf '\n'
}

ekran_koniec() { if [ -n "${STTY:-}" ]; then stty "$STTY" 2>/dev/null < /dev/tty || true; fi; }

ekran_przerwane() {
  trap - INT TERM
  if [ -n "$PID_TLA" ]; then kill "$PID_TLA" 2>/dev/null || true; fi
  polecenie_ponowne
  t "Przerwane. Dokończysz tym samym poleceniem (gotowe części zostają):" \
    "Interrupted. Run the same command to finish (finished parts are kept):"
  printf '\n  %s\n    %s\n\n' "$T" "$P"
  exit 130
}

krok() {   # <która część z 4> <sekunda przebiegu> <ile zwykle trwa>
  if [ "$EKRAN" != 1 ]; then return 0; fi
  t "$1 z 4" "$1 of 4"; K_OPIS="$T"; K_OD="$2"; K_ILE="$3"; K_START=$SECONDS
  linia
}

linia() {   # żywa linia: pasek, procent, etap i czas do końca (jak Obraz::region w ekran.rs)
  if [ -n "$OKNO" ]; then          # terminal zawinął stare wiersze po swojemu: czysty ekran zamiast liczenia wierszy
    OKNO=''; LINIA=''
    rozmiar_okna
    printf '%s[2;1H%s[J%s[H%s[2K' "$ESC" "$ESC" "$ESC" "$ESC"      # nie [2J: część terminali odkłada wtedy ekran do historii
    naglowek
    printf '\n'
  fi
  local szer=18 prawa=$((KOLUMNY - 2)) minelo=$((SECONDS - K_START)) reszta procent pelne czas tekst miejsce pasek i
  if [ "$KOLUMNY" -lt 70 ]; then szer=10; elif [ "$KOLUMNY" -ge 100 ]; then szer=26; fi
  if [ "$prawa" -gt 96 ]; then prawa=96; fi
  if [ "$minelo" -gt "$K_ILE" ]; then minelo=$K_ILE; fi
  reszta=$((RAZEM - K_OD - minelo))
  procent=$((SECONDS * 100 / (SECONDS + reszta)))
  t "ok. $(((reszta + 30) / 60)) min" "about $(((reszta + 30) / 60)) min"; czas="$T"
  t "Pobieram Jarva" "Downloading Jarvo"; tekst="$T"
  miejsce=$((prawa - 2 - szer - 10 - ${#czas}))
  if [ $((${#tekst} + 2 + ${#K_OPIS})) -le "$miejsce" ]; then tekst="$tekst: $K_OPIS"; fi
  pelne=$((procent * szer / 100))
  TYKNIEC=$(((TYKNIEC + 1) % 10))
  if [ "$ZNAKI" = ascii ]; then
    pasek='['; i=0
    while [ "$i" -lt $((szer - 2)) ]; do if [ "$i" -lt "$pelne" ]; then pasek="$pasek#"; else pasek="$pasek-"; fi; i=$((i + 1)); done
    pasek="$pasek]"
  else
    barwa r 38; pasek="${ESC}[${B}m"; i=0
    while [ "$i" -lt "$pelne" ]; do pasek="${pasek}▄"; i=$((i + 1)); done
    if [ "$TYKNIEC" -lt 5 ]; then barwa g 38; else B='38;5;107'; fi
    pasek="$pasek${ESC}[${B}m▄${ESC}[38;5;240m"; i=$((i + 1))
    while [ "$i" -lt "$szer" ]; do pasek="${pasek}▄"; i=$((i + 1)); done
    pasek="$pasek${ESC}[0m"
  fi
  i="$(printf '  %s  %3d%%  %-*s  %s' "$pasek" "$procent" "$miejsce" "$tekst" "${ESC}[38;5;245m$czas${ESC}[0m")"
  if [ "$i" != "$LINIA" ]; then LINIA="$i"; printf '%s[?7l%s[1A\r%s%s[K\n%s[?7h' "$ESC" "$ESC" "$i" "$ESC" "$ESC"; fi
}

wykonaj() {   # program z wyjściem na ekran, a przy żywym ekranie do logu, z odświeżaną linią
  local kod=0
  if [ "$EKRAN" != 1 ]; then "$@"; return; fi
  "$@" >> "$LOG" 2>&1 &
  PID_TLA=$!
  while kill -0 "$PID_TLA" 2>/dev/null; do linia; sleep 0.1; done
  wait "$PID_TLA" || kod=$?
  if [ "$kod" = 156 ]; then kod=0; wait "$PID_TLA" || kod=$?; fi       # czekanie przerwał sygnał zmiany okna
  PID_TLA=''
  return "$kod"
}

polecenie_ponowne() {   # ustawia P: to samo polecenie z ustawieniami, z którymi ruszyło (bez klucza JARVO_TOKEN)
  local n x
  P=''
  for n in JARVO_ROOT JARVO_REF JARVO_LEKKA JARVO_DODATKI JARVO_NO_AUTOSTART JARVO_WEB_LOKALNIE JARVO_BEZ_PATH; do
    x="${!n:-}"
    if [ -n "$x" ]; then P="$P$n=$(printf '%q' "$x") "; fi
  done
  P="curl -fsSL https://jarvo.pl/install.sh | ${P}bash"
}

ekran_blad() {   # <komunikat> [siec]: co się stało, co zrobić (jedno polecenie), gdzie log
  local powod w log="$LOG" wzor='^(BŁĄD|curl:|tar:)'
  if [ "$JEZYK" = en ]; then wzor='^(curl:|tar:)'; fi       # wiersze BŁĄD są po polsku: zostają w logu
  case "$log" in "$HOME"/*) log="~/${log#"$HOME"/}" ;; esac
  dziennik "BŁĄD: $1"
  powod="$(tail -n 5 "$LOG" | grep -E "$wzor" | tail -n 1 || true)"
  barwa r 38
  if [ "$2" = siec ]; then t "Nie udało się pobrać plików." "The download failed."
  else t "Nie udał się etap „Pobieram Jarva”." "This step failed: Downloading Jarvo."; fi
  w='■'; if [ "$ZNAKI" = ascii ]; then w='!'; fi
  printf '%s[1A\r%s[J\n  %s %s\n' "$ESC" "$ESC" "${ESC}[${B}m$w${ESC}[0m" "${ESC}[1m$T${ESC}[0m"
  printf '%s\n' "${powod:-$1}" | fold -s -w "$((KOLUMNY > 96 ? 90 : KOLUMNY - 6))" | while IFS= read -r w; do
    printf '    %s[38;5;245m%s%s[0m\n' "$ESC" "$w" "$ESC"
  done
  if [ "$2" = siec ]; then
    t "Sprawdź internet i uruchom jeszcze raz (pobrane części zostają):" \
      "Check your connection and run it again (finished parts are kept):"
  else t "Uruchom jeszcze raz (gotowe części zostają):" "Run it again (finished parts are kept):"; fi
  polecenie_ponowne
  printf '\n    %s\n      %s\n' "$T" "${ESC}[1m$P${ESC}[0m"
  t "Szczegóły:" "Details:"
  printf '\n    %s[38;5;245m%s %s%s[0m\n\n' "$ESC" "$T" "$log" "$ESC"
}

# ---------------------------------------------------------------- kroki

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
             "Jarvo doesn't run on Intel Macs: Hermes doesn't support them. You need a Mac with Apple Silicon (M1 or newer)." ;;
      esac ;;
    Linux)
      case "$m" in
        x86_64|amd64) PLATFORMA=linux-x64 ;;
        aarch64|arm64) PLATFORMA=linux-arm64 ;;
        *) die "Jarvo na Linuksie działa na x86_64 i aarch64, a ten komputer ma $m." \
             "Jarvo on Linux runs on x86_64 and aarch64, and this computer is $m." ;;
      esac
      if ls /lib/ld-musl-* >/dev/null 2>&1 && ! ls /lib/ld-linux* /lib64/ld-linux* >/dev/null 2>&1; then
        die "Ten Linux używa biblioteki musl (np. Alpine), a Python Jarva potrzebuje glibc." \
          "This Linux uses musl (e.g. Alpine), and Jarvo's Python needs glibc."
      fi ;;
    *) die "Ten skrypt jest dla macOS i Linuksa (system: $s). Na Windows: irm https://raw.githubusercontent.com/$REPO_GH/main/jarvo/bootstrap/install.ps1 | iex" \
         "This script is for macOS and Linux (system: $s). On Windows: irm https://raw.githubusercontent.com/$REPO_GH/main/jarvo/bootstrap/install.ps1 | iex" ;;
  esac
}

katalogi() {   # ROOT, PROGRAM, POBRANE, LOGI jak rust/jarvo-fundament/src/sciezki.rs
  local cache
  LOGI=''
  if [ -n "${JARVO_ROOT:-}" ] && [ "${JARVO_ROOT%/}" != "${XDG_DATA_HOME:-$HOME/.local/share}/jarvo" ]; then
    # JARVO_ROOT równy domyślnemu korzeniowi niczego nie przenosi (jak rust/jarvo-fundament/src/sciezki.rs: logi i cache w XDG)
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
    LOGI="${XDG_STATE_HOME:-$HOME/.local/state}/jarvo/logi"
  fi
  LOGI="${LOGI:-$ROOT/logi}"
  PROGRAM="$ROOT/program"
  POBRANE="$cache/pobrane"
}

suma() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

pobierz() {   # <adres> <cel> <sha256>: plik z dobrą sumą zostaje; zła suma = plik usunięty i koniec
  local url="$1" cel="$2" sha="$3" jest
  if [ -f "$cel" ] && [ "$(suma "$cel")" = "$sha" ]; then return 0; fi
  mkdir -p "$(dirname "$cel")"
  rm -f "$cel.czesc"
  wykonaj curl -fL "$CURL_POSTEP" --retry 3 --retry-delay 2 -o "$cel.czesc" "$url" \
    || die "Nie udało się pobrać $url (sieć?). Uruchom polecenie ponownie." \
           "Could not download $url (network?). Run the command again." siec
  jest="$(suma "$cel.czesc")"
  if [ "$jest" != "$sha" ]; then
    rm -f "$cel.czesc"
    die "Suma sha256 pliku $url się nie zgadza (jest ${jest:0:12}…, ma być ${sha:0:12}…). Plik usunięty, niczego nie uruchomiłem." \
      "The sha256 of $url doesn't match (got ${jest:0:12}…, expected ${sha:0:12}…). The file was removed and nothing was run."
  fi
  mv -f "$cel.czesc" "$cel"
}

narzedzie() {   # <nazwa>: do $PROGRAM/narzedzia/<nazwa>/<wersja>; ustawia KAT
  local nazwa="$1" arch
  plik "$PLATFORMA" "$nazwa" || die "Brak pliku $nazwa dla $PLATFORMA w tym skrypcie." \
    "This script has no $nazwa file for $PLATFORMA."
  KAT="$PROGRAM/narzedzia/$nazwa/$K"
  if [ -f "$KAT/.jarvo-suma" ] && [ "$(tr -d '[:space:]' < "$KAT/.jarvo-suma")" = "$S" ]; then
    say "$nazwa $K: już jest"
    return 0
  fi
  arch="$POBRANE/${S:0:16}-${U##*/}"
  if [ "$DRY" = 1 ]; then
    plan "pobierz $U"
    plan "  sha256 $S -> $arch"
    plan "  rozpakuj ($F, poziom $P) -> $KAT"
    return 0
  fi
  say "pobieram $nazwa $K"
  pobierz "$U" "$arch" "$S"
  rm -rf "$KAT.new"
  mkdir -p "$KAT.new"
  wykonaj tar -xzf "$arch" -C "$KAT.new" --strip-components="$P" || die "Nie udało się rozpakować $arch." "Could not unpack $arch."
  printf '%s\n' "$S" > "$KAT.new/.jarvo-suma"
  rm -rf "$KAT"
  mv "$KAT.new" "$KAT"
  say "$nazwa $K: $KAT"
}

naglowki() {   # konfiguracja curl na wejście (-K -): klucz nie trafia do argv (ps) ani na ekran
  if [ -n "${JARVO_TOKEN:-}" ]; then printf 'header = "Authorization: Bearer %s"\n' "$JARVO_TOKEN"; fi
}

ukryty() { if [ -n "${JARVO_TOKEN:-}" ]; then printf ' (Authorization: Bearer <ukryty>)'; fi; }

sha_z_api() { naglowki | curl -fsSL -K - -H 'Accept: application/vnd.github.sha' -H 'User-Agent: jarvo-instalator' "$1"; }

wersja() {   # ustawia SHA: pełny SHA z JARVO_REF albo z API (Accept: application/vnd.github.sha = sam SHA, bez JSON)
  local ref="${JARVO_REF:-stabilna}" adres
  REF="$ref"                       # do .jarvo-ref: `jarvo update` sprawdza potem ten sam ref (rust/jarvo-logika-instalacji/src/aktualizacja.rs)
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
  if [ "$EKRAN" = 1 ]; then SHA="$(sha_z_api "$adres" 2>> "$LOG")"; else SHA="$(sha_z_api "$adres")"; fi \
    || die "Nie znalazłem wersji '$ref' w $REPO_GH. Prywatna kopia repo: ustaw JARVO_TOKEN; kopia bez gałęzi stabilna: JARVO_REF=main." \
           "Version '$ref' not found in $REPO_GH. Private copy of the repo: set JARVO_TOKEN; copy without the stabilna branch: JARVO_REF=main." siec
  printf '%s' "$SHA" | grep -Eq '^[0-9a-f]{40}$' || die "API GitHuba nie podało SHA dla '$ref'." \
    "The GitHub API returned no SHA for '$ref'."
}

adres_kodu() {   # archiwum commitu $1. Prywatna kopia: API przekierowuje na jednorazowy adres codeload; curl od 7.58
  # nie przenosi nagłówka Authorization na inny host po przekierowaniu, więc klucz trafia tylko do api.github.com
  if [ -n "${JARVO_TOKEN:-}" ]; then printf '%s\n' "https://api.github.com/repos/$REPO_GH/tarball/$1"
  else printf '%s\n' "https://codeload.github.com/$REPO_GH/tar.gz/$1"; fi
}

pobierz_kod() { naglowki | curl -fL "$CURL_POSTEP" -K - -H 'User-Agent: jarvo-instalator' -o "$1" "$2"; }

kod() {   # kod Jarva z commitu $SHA do $PROGRAM/app/<sha12> (bez .git); ustawia APP
  local adres arch
  APP="$PROGRAM/app/${SHA:0:12}"
  adres="$(adres_kodu "$SHA")"
  arch="$POBRANE/jarvo-$SHA.tar.gz"
  if [ "$DRY" = 1 ]; then
    plan "pobierz $adres$(ukryty)"
    plan "  rozpakuj (tar.gz, poziom 1) -> $APP"
    return 0
  fi
  if [ -f "$APP/jarvo/start.py" ]; then
    say "kod Jarva ${SHA:0:12}: już jest"
    return 0
  fi
  say "pobieram kod Jarva ${SHA:0:12}"
  mkdir -p "$POBRANE"
  rm -f "$arch"
  wykonaj pobierz_kod "$arch" "$adres" \
    || die "Nie udało się pobrać kodu Jarva ($adres). Uruchom polecenie ponownie." \
           "Could not download Jarvo's code ($adres). Run the command again." siec
  rm -rf "$APP.new"
  mkdir -p "$APP.new"
  wykonaj tar -xzf "$arch" -C "$APP.new" --strip-components=1 || die "Nie udało się rozpakować kodu Jarva." \
    "Could not unpack Jarvo's code."
  [ -f "$APP.new/jarvo/start.py" ] || die "Archiwum $adres nie ma jarvo/start.py (zły ref? ustaw JARVO_REF)." \
    "The archive $adres has no jarvo/start.py (wrong ref? set JARVO_REF)."
  printf '%s\n' "$SHA" > "$APP.new/.jarvo-wersja"
  if [ -n "${REF:-}" ]; then printf '%s\n' "$REF" > "$APP.new/.jarvo-ref"; fi
  rm -rf "$APP"                    # niepełny katalog po przerwanej próbie: mv wsunąłby nowy do środka
  mv "$APP.new" "$APP"
  rm -f "$arch"
}

# Moduł natywny jarvo_rdzen nowego kodu (rust/README.md): wydanie GitHuba rdzen-<skrót12> z sumą, zanim cokolwiek
# zaimportuje pakiet jarvo. Jeszcze z kluczem prywatnej kopii w otoczeniu (tylko do nagłówka API GitHuba). Kod sprzed
# modułu (stary JARVO_REF) nie ma scripts/rdzen.py: nic do zrobienia.
rdzen() {
  local py="$PY_KAT/bin/python3"
  if [ "$DRY" = 1 ]; then
    plan "$py -I -X utf8 $APP/scripts/rdzen.py zapewnij"
    return 0
  fi
  [ -f "$APP/scripts/rdzen.py" ] || return 0
  say "moduł natywny Jarva (jarvo_rdzen)"
  wykonaj "$py" -I -X utf8 "$APP/scripts/rdzen.py" zapewnij \
    || die "Nie ma modułu natywnego Jarva (opis wyżej). Uruchom polecenie ponownie za kilka minut." \
           "Jarvo's native module isn't available yet. Run the command again in a few minutes." siec
  if [ "$EKRAN" != 1 ]; then return 0; fi
  if [ ! -f "$APP/rust/jarvo-logika-instalacji/src/ekran.rs" ]; then
    EKRAN=0                        # starsza wersja (JARVO_REF) nie zna żywego ekranu: dalej linia po linii
    export JARVO_EKRAN=0
    return 0
  fi
  krok 4 18 2                      # start.py pobiera programy przy pierwszym wywołaniu: teraz, z postępem
  wykonaj "$py" -I -X utf8 "$APP/jarvo/start.py" --wersja \
    || die "Nie udało się pobrać programów Jarva (opis wyżej). Uruchom polecenie ponownie." \
           "Could not download Jarvo's programs. Run the command again." siec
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
  if [ "$EKRAN" = 1 ]; then export JARVO_EKRAN="$START $JEZYK $KOLORY $ZNAKI 1 $KOLUMNY"; fi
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
    1) if [ "$EKRAN" = 1 ]; then exit 1; fi      # instalator pokazał już błąd, radę i log
       die "Instalator Jarva zakończył się błędem (opis wyżej)." "Jarvo's installer failed (details above)." ;;
    *) die "Instalator Jarva zakończył się błędem (opis wyżej)." "Jarvo's installer failed (details above)." ;;
  esac
}

main() {
  DRY="${JARVO_DRY_RUN:-0}"
  KOD=0
  command -v curl >/dev/null 2>&1 || die "Brak programu curl: zainstaluj go menedżerem pakietów i uruchom polecenie ponownie." \
    "curl is missing: install it with your package manager and run the command again."
  command -v tar >/dev/null 2>&1 || die "Brak programu tar: zainstaluj go menedżerem pakietów i uruchom polecenie ponownie." \
    "tar is missing: install it with your package manager and run the command again."
  platforma
  katalogi
  ekran_start
  say "Jarvo natywnie: instalacja bez Dockera i bez Homebrew"
  say "platforma $PLATFORMA, katalog $ROOT"
  if [ "${JARVO_LEKKA:-}" = 1 ]; then
    say "lekka instalacja (JARVO_LEKKA=1): sam rdzeń${JARVO_DODATKI:+ i dodatki: $JARVO_DODATKI}; reszta później: jarvo dodatki"
  fi
  krok 1 0 5
  narzedzie uv
  krok 2 5 7
  narzedzie python313
  PY_KAT="$KAT"
  krok 3 12 4
  wersja
  kod
  krok 4 16 2
  rdzen
  instalator ${1+"$@"}
  if [ "$DRY" = 1 ] || [ "$EKRAN" = 1 ]; then return 0; fi      # żywy ekran: koniec pokazał instalator
  if [ "${JARVO_BEZ_PATH:-}" = 1 ]; then
    say "Gotowe. Polecenie: $ROOT/bin/jarvo (PATH bez zmian: JARVO_BEZ_PATH=1), np. $ROOT/bin/jarvo panel."
    return 0
  fi
  case ":$PATH:" in
    *":$HOME/.local/bin:"*) say "Gotowe. Polecenia: jarvo (rozmowa w terminalu), jarvo panel, jarvo status, jarvo doctor." ;;
    *) if [ "$PLATFORMA" = macos-arm64 ]; then kiedy="w nowym oknie Terminala"
       else kiedy="po ponownym zalogowaniu (terminal w GNOME i KDE nie czyta ~/.profile)"; fi
       say "Gotowe. Polecenie jarvo zadziała $kiedy; od razu: pełną ścieżką z wiersza „Polecenia” wyżej albo po export PATH=\"\$HOME/.local/bin:\$PATH\"." ;;
  esac
}

if [ -n "${BASH_SOURCE[0]:-}" ] && [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0          # wczytany przez source (testy): tylko funkcje
fi
main ${1+"$@"}
