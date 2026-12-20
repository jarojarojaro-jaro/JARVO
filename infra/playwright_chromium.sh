#!/bin/sh
# Uruchamia polecenie, które startuje Chromium przez Playwright. Gdy Playwright nie znajduje przeglądarki swojej
# rewizji w PLAYWRIGHT_BROWSERS_PATH, w tym miejscu staje dowiązanie do Chromium z obrazu (CHROMIUM, domyślnie
# /usr/local/bin/chromium) i polecenie rusza jeszcze raz. Niczego nie pobiera: Playwright nie sprawdza sumy
# pobranej przeglądarki. Kod wyjścia polecenia; 1, gdy przeglądarka nie działa także z dowiązaniem.
set -u
chromium="$(readlink -f "${CHROMIUM:-/usr/local/bin/chromium}")"
[ -x "$chromium" ] || { echo "Brak Chromium: $chromium" >&2; exit 1; }
for proba in 1 2 3; do
    if wyjscie="$("$@" 2>&1)"; then
        printf '%s\n' "$wyjscie"
        exit 0
    fi
    brak="$(printf '%s\n' "$wyjscie" | sed -n 's/.*Executable doesn.t exist at \(\/[^ ]*\).*/\1/p' | head -n 1)"
    if [ -z "$brak" ] || [ -e "$brak" ]; then
        break
    fi
    mkdir -p "$(dirname "$brak")"
    ln -s "$chromium" "$brak"
    touch "$(dirname "$(dirname "$brak")")/INSTALLATION_COMPLETE"
    echo "playwright: $brak -> $chromium"
done
printf '%s\n' "$wyjscie" >&2
exit 1
