#!/usr/bin/env bash
# Instalator Jarvo: krótszy adres instalacji na Linuksie i macOS.
# Instalacja jest natywna, bez Dockera i bez Homebrew: ten skrypt sprawdza, czy nie ma obcej albo starej instalacji,
# a potem pobiera i uruchamia jarvo/bootstrap/install.sh z tego samego refu (JARVO_REF, domyślnie stabilna).
# Na WSL wypisuje polecenie PowerShella do natywnej instalacji na Windows (jarvo/bootstrap/install.ps1).
#
#   curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/install.sh | bash
#
# Zmienne (opcjonalne): JARVO_REF, JARVO_TOKEN, JARVO_ROOT, JARVO_LOCAL, JARVO_BEZ_PATH, JARVO_DRY_RUN=1.
# Bash 3.2 (macOS): całość siedzi w funkcji main, więc ucięty transfer `curl | bash` niczego nie uruchomi.
set -euo pipefail

DRY="${JARVO_DRY_RUN:-0}"
REF="${JARVO_REF:-stabilna}"
NATYWNIE="https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/$REF/jarvo/bootstrap"
ZNACZNIK="Jarvo natywnie (jarvo instaluj)"
STARA_LOKAL="${JARVO_LOCAL:-$HOME/jarvo-local}"

if [[ -t 1 ]]; then R=$'\e[38;2;212;33;61m'; W=$'\e[1;38;2;242;241;232m'; D=$'\e[2m'; N=$'\e[0m'
else R=; W=; D=; N=; fi
say() { printf '%s▌%s %s\n' "$R" "$N" "$*"; }
warn() { printf '%s!%s %s\n' "$R" "$N" "$*"; }
die() { printf '%s✗%s %s\n' "$R" "$N" "$*" >&2; exit 1; }

sprawdz_obca_instalacje() {
  local cel
  if [[ -f "$STARA_LOKAL/.installed" ]]; then
    die "W $STARA_LOKAL jest stara instalacja Jarvo z Dockerem: zatrzymałem się, żeby jej nie nadpisać. Usuń ją albo uruchom instalację z innym katalogiem."
  fi
  if [[ "${JARVO_BEZ_PATH:-0}" == 1 ]]; then
    return 0
  fi
  for cel in "$HOME/.local/bin/jarvo" /usr/local/bin/jarvo; do
    if [[ -L "$cel" || -e "$cel" ]]; then
      if [[ -f "$cel" && ! -L "$cel" ]] && grep -qF "$ZNACZNIK" "$cel" 2>/dev/null; then
        continue
      fi
      die "$cel należy do innej instalacji Jarvo (np. starej z Dockerem): zatrzymałem się, żeby jej nie nadpisać. Usuń ją albo uruchom z JARVO_BEZ_PATH=1."
    fi
  done
}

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
    *) die "Nieobsługiwany system: $(uname -s). Na Windows uruchom polecenie PowerShell ze strony." ;;
  esac
  ARCH="$(uname -m)"
  case "$ARCH" in
    x86_64|amd64) ARCH=x86_64 ;;
    aarch64|arm64) ARCH=arm64 ;;
    *) die "Nieobsługiwany procesor: $ARCH (potrzebny x86_64 albo arm64)." ;;
  esac
}

przekieruj() {
  local opis s
  case "$OS" in
    macos) opis="Jarvo na macOS działa natywnie, bez Dockera i Homebrew: uruchamiam instalację natywną." ;;
    linux) opis="Jarvo na Linuksie działa natywnie, bez Dockera: uruchamiam instalację natywną." ;;
    wsl)
      die "Jarvo na Windows działa natywnie, bez WSL i Dockera. W PowerShellu (zwykły użytkownik): irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex" ;;
  esac
  sprawdz_obca_instalacje
  say "$opis"
  if [[ "$DRY" == 1 ]]; then
    say "(na sucho) curl -fsSL $NATYWNIE/install.sh | bash"
    exit 0
  fi
  s="$(naglowki | curl -fsSL -K - --retry 3 "$NATYWNIE/install.sh")" \
    || die "Nie pobrałem instalacji natywnej ($NATYWNIE/install.sh). Sprawdź sieć i uruchom polecenie ponownie."
  exec bash -c "$s" jarvo-install
}

main() {
  [[ "${JARVO_NO_BANNER:-0}" == 1 ]] || printf '\n%s  ██████  %sJ A R V O%s\n%s  ██████  %sfrom idea to reality.%s\n\n' "$W" "$W" "$N" "$R" "$D" "$N"
  [[ "$DRY" == 1 ]] && warn "Na sucho (JARVO_DRY_RUN=1): tylko pokazuję, co bym zrobił."
  if [[ ! -t 0 ]] && { : < /dev/tty; } 2>/dev/null; then exec < /dev/tty; fi
  detect_os
  przekieruj
}

main "$@"; exit
