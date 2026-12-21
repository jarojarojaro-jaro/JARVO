# Jarvo w Ruście

Warstwa Jarva przechodzi do Rusta moduł po module: moduł Pythona przenosimy w całości, a jego plik `.py` zostaje
samym re-eksportem z modułu natywnego (te same nazwy, sygnatury, typy zwracane i wyjątki). Testy pytest są wyrocznią.

| skrzynia | co |
|---|---|
| [`jarvo-rdzen`](jarvo-rdzen) | logika bez Pythona: `sciezki`, `przenosne`, `manifest`, `chrome`, `srodowisko`, `tesseract`, `pobieracz`, `mozg_sesji`, `straz_omp`, `manimgx`, `venvy`, `hermes`, `sprzatanie_kart` (jak pliki w `jarvo/`) i `system` (zachowanie biblioteki standardowej Pythona: ścieżki, katalog domowy, `shutil.which`) |
| [`jarvo-py`](jarvo-py) | moduł natywny `jarvo_rdzen` (PyO3, stabilne ABI od Pythona 3.11) w pakiecie jako `jarvo/jarvo_rdzen.abi3.so` (Windows `.pyd`); `jarvo/sciezki.py`, `przenosne.py`, `manifest.py`, `chrome.py`, `srodowisko.py`, `tesseract.py`, `pobieracz.py`, `mozg_sesji.py`, `straz_omp.py`, `manimgx.py`, `venvy.py`, `hermes.py` i `sprzatanie_kart.py` re-eksportują jego podmoduły |
| [`jarvo`](jarvo) | binarka polecenia `jarvo`; na razie tylko `jarvo version` (ten sam wiersz co w Pythonie) |

Wersję Rusta przypina [`rust-toolchain.toml`](rust-toolchain.toml) (rustup pobiera ją sam), zależności `Cargo.lock`.

`venvy.py` i `hermes.py` zachowują funkcję `zainstaluj` widoczną dla `inspect.getsource`.
`manimgx.py` jest też punktem wejścia programu w `bin-floty`: ładuje moduł natywny obok programu przy `-I -S`
i przekazuje do niego wywołania z uwzględnieniem podmian w testach.

## Moduł w repo i w instalacji

Jedno polecenie z korzenia repo (sama biblioteka standardowa Pythona):

```
python scripts/rdzen.py zapewnij
```

Moduł zgodny z `rust/` zostaje; inaczej przychodzi z wydania GitHuba `rdzen-<skrót12>` (plik tej platformy, suma
z `SUMY.txt`), a gdy wydania nie ma i jest `cargo`, buduje się na miejscu przez [maturin](https://www.maturin.rs)
(`python -m pip install "maturin>=1.16,<2"`). Moduł trafia do `jarvo/` obok plików pakietu (`jarvo_rdzen.abi3.so`,
Windows `jarvo_rdzen.pyd`), a obok niego `jarvo/jarvo_rdzen.skrot` ze skrótem i platformą; oba ignoruje git.
`pytest` bez zgodnego modułu kończy się od razu tą radą (`tests/conftest.py`), a `scripts/validate.py` zgłasza
moduł z innego `rust/`.

Skrót (`python scripts/rdzen.py skrot`) to SHA-256 listy `<sha256 pliku>  <ścieżka>` śledzonych plików pod `rust/`,
liczony tak samo z checkoutu i z archiwum wersji: commit, który nie rusza `rust/`, używa tej samej paczki. Wydanie
buduje [`rdzen.yml`](../.github/workflows/rdzen.yml) przy pushu na `main` albo `rust` ze zmianą w `rust/`:
na 5 platformach (`linux-x64`, `linux-arm64`, `macos-arm64`, `windows-x64`, `windows-arm64`) moduł i binarka,
`cargo test`, import modułu, potem pliki `jarvo_rdzen-<platforma>.<so|pyd>`, `jarvo-<platforma>[.exe]` i `SUMY.txt`.

`zapewnij` wołają: bootstrap (`jarvo/bootstrap/install.sh`, `install.ps1`) na nowym kodzie przed instalatorem,
`jarvo update` na kodzie nowej wersji przed jej instalatorem (błąd = koniec bez przełączenia), `jarvo/start.py`, gdy
modułu brak (tak przechodzi na wersję z Rustem także aktualizacja ze starej wersji),
i workflow testów. Binarki `jarvo` instalator jeszcze nie używa.

## Kontrole

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Binarka: `cargo build --release -p jarvo`, potem `target/release/jarvo version`.
