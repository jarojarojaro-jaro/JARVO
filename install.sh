#!/usr/bin/env bash
# Instalator Jarvo: krótszy adres instalacji na Linuksie i macOS.
# Instalacja jest natywna, bez Dockera i bez Homebrew: ten skrypt sprawdza, czy nie ma obcej albo starej instalacji,
# a potem pobiera i uruchamia jarvo/bootstrap/install.sh z tego samego refu (JARVO_REF, domyślnie stabilna).
# Na WSL wypisuje polecenie PowerShella do natywnej instalacji na Windows (jarvo/bootstrap/install.ps1).
#
#   curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/install.sh | bash
#
# Zmienne (opcjonalne): JARVO_REF, JARVO_TOKEN, JARVO_ROOT, JARVO_LOCAL, JARVO_BEZ_PATH, JARVO_JEZYK=pl|en, JARVO_DRY_RUN=1.
# Bash 3.2 (macOS): całość siedzi w funkcji main, więc ucięty transfer `curl | bash` niczego nie uruchomi.
set -euo pipefail

DRY="${JARVO_DRY_RUN:-0}"
REF="${JARVO_REF:-stabilna}"
NATYWNIE="https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/$REF/jarvo/bootstrap"
ZNACZNIK="Jarvo natywnie (jarvo instaluj)"
STARA_LOKAL="${JARVO_LOCAL:-$HOME/jarvo-local}"

if [[ -t 1 ]]; then R=$'\e[38;2;212;33;61m'; W=$'\e[1;38;2;242;241;232m'; D=$'\e[2m'; N=$'\e[0m'
else R=; W=; D=; N=; fi
# język komputera, jak w jarvo/bootstrap/install.sh; każdy tekst to para: po polsku, po angielsku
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
t() { if [[ "$JEZYK" == pl ]]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }
say() { printf '%s▌%s %s\n' "$R" "$N" "$(t "$1" "$2")"; }
warn() { printf '%s!%s %s\n' "$R" "$N" "$(t "$1" "$2")"; }
die() { printf '%s✗%s %s\n' "$R" "$N" "$(t "$1" "$2")" >&2; exit 1; }

sprawdz_obca_instalacje() {
  local cel
  if [[ -f "$STARA_LOKAL/.installed" ]]; then
    die "W $STARA_LOKAL jest stara instalacja Jarvo z Dockerem: zatrzymałem się, żeby jej nie nadpisać. Usuń ją albo uruchom instalację z innym katalogiem." \
        "There is an old Jarvo installation with Docker in $STARA_LOKAL: stopped, so it isn't overwritten. Remove it or install into another folder."
  fi
  if [[ "${JARVO_BEZ_PATH:-0}" == 1 ]]; then
    return 0
  fi
  for cel in "$HOME/.local/bin/jarvo" /usr/local/bin/jarvo; do
    if [[ -L "$cel" || -e "$cel" ]]; then
      if [[ -f "$cel" && ! -L "$cel" ]] && grep -qF "$ZNACZNIK" "$cel" 2>/dev/null; then
        continue
      fi
      die "$cel należy do innej instalacji Jarvo (np. starej z Dockerem): zatrzymałem się, żeby jej nie nadpisać. Usuń ją albo uruchom z JARVO_BEZ_PATH=1." \
          "$cel belongs to another Jarvo installation (e.g. an old one with Docker): stopped, so it isn't overwritten. Remove it or run with JARVO_BEZ_PATH=1."
    fi
  done
}

# serwer, który przyjął połączenie i zamilkł, nie wstrzyma instalacji: koniec po minucie bez ani jednego bajtu
LIMITY=(--connect-timeout 30 --speed-limit 1 --speed-time 60)

naglowki() {
  if [[ -n "${JARVO_TOKEN:-}" ]]; then
    printf 'header = "Authorization: Bearer %s"\n' "$JARVO_TOKEN"
  fi
}

detect_os() {
  case "$(uname -s)" in
    Darwin) OS=macos ;;
    Linux)
      OS=linux
      if grep -qi microsoft "${JARVO_PROC_VERSION:-/proc/version}" 2>/dev/null; then
        OS=wsl
      fi ;;
    *) die "Nieobsługiwany system: $(uname -s). Na Windows uruchom polecenie PowerShell ze strony." \
           "Unsupported system: $(uname -s). On Windows run the PowerShell command from the website." ;;
  esac
  ARCH="$(uname -m)"
  case "$ARCH" in
    x86_64|amd64) ARCH=x86_64 ;;
    aarch64|arm64) ARCH=arm64 ;;
    *) die "Nieobsługiwany procesor: $ARCH (potrzebny x86_64 albo arm64)." "Unsupported processor: $ARCH (x86_64 or arm64 needed)." ;;
  esac
}

przekieruj() {
  local s
  case "$OS" in
    macos) set -- "Jarvo na macOS działa natywnie, bez Dockera i Homebrew: uruchamiam instalację natywną." \
                  "Jarvo runs natively on macOS, without Docker or Homebrew: starting the native installation." ;;
    linux) set -- "Jarvo na Linuksie działa natywnie, bez Dockera: uruchamiam instalację natywną." \
                  "Jarvo runs natively on Linux, without Docker: starting the native installation." ;;
    wsl)
      die "Jarvo na Windows działa natywnie, bez WSL i Dockera. W PowerShellu (zwykły użytkownik): irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex" \
          "Jarvo runs natively on Windows, without WSL or Docker. In PowerShell (a regular user): irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex" ;;
  esac
  sprawdz_obca_instalacje
  say "$1" "$2"
  if [[ "$DRY" == 1 ]]; then
    say "(na sucho) curl -fsSL $NATYWNIE/install.sh | bash" "(dry run) curl -fsSL $NATYWNIE/install.sh | bash"
    exit 0
  fi
  s="$(naglowki | curl -fsSL "${LIMITY[@]}" -K - --retry 3 "$NATYWNIE/install.sh")" \
    || die "Nie pobrałem instalacji natywnej ($NATYWNIE/install.sh). Sprawdź sieć i uruchom polecenie ponownie." \
           "Couldn't download the native installer ($NATYWNIE/install.sh). Check the network and run the command again."
  exec bash -c "$s" jarvo-install
}

main() {
  [[ "${JARVO_NO_BANNER:-0}" == 1 ]] || printf '\n%s  ██████  %sJ A R V O%s\n%s  ██████  %sfrom idea to reality.%s\n\n' "$W" "$W" "$N" "$R" "$D" "$N"
  [[ "$DRY" == 1 ]] && warn "Na sucho (JARVO_DRY_RUN=1): tylko pokazuję, co bym zrobił." "Dry run (JARVO_DRY_RUN=1): only showing what would be done."
  if [[ ! -t 0 ]] && { : < /dev/tty; } 2>/dev/null; then exec < /dev/tty; fi
  detect_os
  przekieruj
}

main "$@"; exit
