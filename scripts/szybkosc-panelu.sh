#!/usr/bin/env bash
# scripts/szybkosc-panelu.sh DRZEWO KATALOG_ODPOWIEDZI POPRZEDNI.json WYNIK.json
# Pierwszy zapis odniesienia: zamiast POPRZEDNI.json podaj --wzorzec. Progi obowiązują również wtedy.
set -euo pipefail
if (( $# != 4 )); then
  echo "Użycie: $0 DRZEWO ODPOWIEDZI POPRZEDNI.json WYNIK.json" >&2
  echo "Usage: $0 TREE RESPONSES PREVIOUS.json RESULT.json" >&2
  exit 2
fi
repo=$(realpath "$1")
zapis=$(realpath "$2")
wynik=$(realpath -m "$4")
pomiar=$(realpath "$(dirname "$0")/../tests/js/hq_szybkosc.mjs")
[[ -f $repo/rust/Cargo.toml && -f $zapis/dane.json && -f $zapis/statyczne.json && -f $zapis/jarvo.html ]]
# Tylko pliki publicznego frontu i anonimowe odpowiedzi. Nie wysyłamy całego katalogu Operatora.
kat=$(mktemp -d)
cel=/tmp/jarvo-pomiar-${kat##*/}
trap 'rm -r -- "$kat"' EXIT
cp "$pomiar" "$kat/pomiar.mjs"
cp "$zapis"/{jarvo.html,dane.json,statyczne.json} "$kat/"
while IFS= read -r plik; do
  [[ $plik =~ ^[[:alnum:]_.-]+\.(js|css)$ ]]
  cp "$zapis/$plik" "$kat/"
done < <(jq -r '.[].nazwa' "$zapis/statyczne.json")
if [[ $3 == --wzorzec ]]; then
  baza=--wzorzec
else
  [[ $(realpath "$3") != "$wynik" ]]
  cp "$3" "$kat/poprzedni.json"
  baza=$cel/poprzedni.json
fi
zapas-mocy uruchom --zostaw --wyslij "$kat:$cel" -- 'true'
trap 'rm -r -- "$kat"; zapas-mocy uruchom --zostaw -- "rm -r -- $cel"' EXIT
# Kod 1 z pomiaru to nie błąd transportu. Najpierw odbieramy JSON, potem oddajemy jego werdykt.
zapas-mocy rust --zostaw --czas-max 1700 --drzewo "$repo" --odbierz "$cel/wynik.json:$wynik" -- "
  set -e
  JARVO_REPO=\$(dirname \"\$PWD\") cargo run -q -p jarvo -- skrypt hqbuild --out $cel/plugin
  node $cel/pomiar.mjs $cel/plugin/dashboard/dist $cel $cel/wynik.json $baza || test -s $cel/wynik.json
"
jq -e '.zaliczono == true' "$wynik" >/dev/null
