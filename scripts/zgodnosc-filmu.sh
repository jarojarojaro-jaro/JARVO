#!/usr/bin/env bash
# Trasy filmowe panelu (/edit/…): ten sam zestaw żądań na dwóch wersjach kodu i różnice odpowiedzi, plików i poleceń.
#
#   scripts/zgodnosc-filmu.sh [COMMIT] [GRUPA…]
#
# COMMIT to wersja wzorcowa (domyślnie 4810431f7: panel sprzed scalenia z jarvo-wideo), druga strona to bieżące drzewo.
# Grupy: projekty kolor mowa dzwiek looki nauka ksztalty mowa_obok chwile sonda sciezki tresc recenzja (domyślnie wszystkie).
# Wymaga Linuksa i cargo; ffmpeg nie jest potrzebny (atrapy). Zestaw: rust/jarvo-panel/src/zgodnosc_filmu.rs.
# JARVO_ZGODNOSC=zapisz przy zwykłym `cargo test -p jarvo-panel zgodnosc_filmu` zamraża wzorce w tests/dane/zgodnosc-filmu/.
set -euo pipefail
cd "$(dirname "$0")/.."
wzor=${1:-4810431f7}
shift || true
filtry=()
for g in "$@"; do filtry+=("zgodnosc_filmu::$g"); done
[ ${#filtry[@]} -gt 0 ] || filtry=(zgodnosc_filmu)
praca=$(mktemp -d)
trap 'git worktree remove --force "$praca/drzewo" 2>/dev/null || true; echo "Pełne odpowiedzi: $praca/bylo i $praca/jest"' EXIT
git worktree add --quiet --detach "$praca/drzewo" "$wzor"
panel=rust/jarvo-panel/src
cp "$panel/zgodnosc_filmu.rs" "$praca/drzewo/$panel/"
grep -q '^mod zgodnosc_filmu;' "$praca/drzewo/$panel/main.rs" ||
  sed -i 's/^mod zbieracz;$/&\n#[cfg(all(test, target_os = "linux"))]\nmod zgodnosc_filmu;/' "$praca/drzewo/$panel/main.rs"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/rust/target}
(cd "$praca/drzewo/rust" && JARVO_ZGODNOSC=zapisz JARVO_ZGODNOSC_ZRZUT="$praca/bylo" cargo test -q -p jarvo-panel -- "${filtry[@]}")
(cd rust && JARVO_ZGODNOSC=pelna JARVO_ZGODNOSC_ZRZUT="$praca/jest" cargo test -q -p jarvo-panel -- "${filtry[@]}") || true
diff -r "$praca/bylo" "$praca/jest" && echo "Bez różnic: $(find "$praca/jest" -type f | wc -l) przypadków."
