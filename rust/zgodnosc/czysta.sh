#!/bin/bash
# Próba samej dystrybucji CLI: bez checkoutu Jarva, .py, bibliotek PyO3 i programu python w PATH.
set -euo pipefail
binarka=$(realpath "${1:?podaj binarkę}")
manifest=$(realpath "${2:?podaj vendor/natywne.lock.json}")
proba=$(mktemp -d)
trap 'rm -f "$proba/bin/jarvo" "$proba/vendor/natywne.lock.json"; rmdir "$proba/bin" "$proba/vendor" "$proba/dom" "$proba"' EXIT
mkdir "$proba"/{bin,vendor,dom}
ln "$binarka" "$proba/bin/jarvo" 2>/dev/null || install -m 755 "$binarka" "$proba/bin/jarvo"
install -m 644 "$manifest" "$proba/vendor/natywne.lock.json"
cd "$proba"
env -i HOME="$proba/dom" JARVO_ROOT="$proba/root" PATH="$proba/bin" LC_ALL=C.UTF-8 /bin/sh -eu <<'SH'
if command -v python || command -v python3; then exit 1; fi
jarvo version
jarvo help status
jarvo status --json || test $? = 1
jarvo doctor || test $? = 1
JARVO_LEKKA=1 jarvo doctor || test $? = 1
jarvo stan polecenia
jarvo logs || test $? = 1
jarvo flota os || test $? = 1
jarvo wiedza status || test $? = 1
jarvo panel siec status
jarvo komputer status || test $? = 1
jarvo local-ai status
jarvo down
test ! -e "$JARVO_ROOT"
SH
