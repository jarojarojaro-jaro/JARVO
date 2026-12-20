# Jarvo w Ruście

Warstwa Jarva przechodzi do Rusta moduł po module: moduł Pythona przenosimy w całości, a jego plik `.py` zostaje
samym re-eksportem z modułu natywnego (te same nazwy, sygnatury, typy zwracane i wyjątki). Testy pytest są wyrocznią.

| skrzynia | co |
|---|---|
| [`jarvo-rdzen`](jarvo-rdzen) | logika bez Pythona: `sciezki`, `przenosne`, `manifest`, `chrome` (jak pliki w `jarvo/`) i `system` (zachowanie biblioteki standardowej Pythona: ścieżki, katalog domowy, `shutil.which`) |
| [`jarvo-py`](jarvo-py) | moduł natywny `jarvo_rdzen` (PyO3, stabilne ABI od Pythona 3.11) w pakiecie jako `jarvo/jarvo_rdzen.abi3.so` (Windows `.pyd`); `jarvo/sciezki.py`, `przenosne.py`, `manifest.py` i `chrome.py` re-eksportują jego podmoduły |
| [`jarvo`](jarvo) | binarka polecenia `jarvo`; na razie tylko `jarvo version` (ten sam wiersz co w Pythonie) |

Wersję Rusta przypina [`rust-toolchain.toml`](rust-toolchain.toml) (rustup pobiera ją sam), zależności `Cargo.lock`.

## Moduł do testów

Jedno polecenie z katalogu `rust/`, w aktywnym venv z [maturin](https://www.maturin.rs)
(`pip install "maturin>=1.16,<2"`; `maturin develop` wymaga venv, a `--skip-install` nie instaluje niczego do niego):

```
maturin develop --release --skip-install -m jarvo-py/Cargo.toml
```

Moduł trafia do `jarvo/` obok plików pakietu, więc `python -m pytest` w korzeniu repo (każdy Python od 3.11) go
importuje, tak samo skrypty floty, które ładują pakiet `jarvo` po ścieżce. Po zmianie w Ruście to samo polecenie.

## Kontrole

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Binarka: `cargo build --release -p jarvo`, potem `target/release/jarvo version`.
