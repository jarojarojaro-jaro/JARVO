#!/bin/bash
# W katalogu głównym repo: rust/zgodnosc/archiwum.sh PLIK.tar.gz
set -eu
git archive --format=tar.gz -o "${1:?podaj ścieżkę archiwum}" c69cbc2b \
    jarvo 'hq/plugin/*.py' 'komputer/*.py' 'wiedza/*.py' vendor/natywne.lock.json
