# Jarvo w Ruście

Cały Jarvo to programy w Ruście: `jarvo` (polecenia, instalacja, nadzorca, skrypty agentów), `jarvo-panel` (panel)
i `jarvo-komputer` (przeglądarka Jarva). Python zostaje tylko tam, gdzie wymaga go cudzy program:

* wtyczki Hermesa (`zgody`, `wiedza`, `sesje`, `komputer`, `pulpit`, `styl`, `dostawcy`): rejestrują haki i narzędzia,
  a decyzje podejmuje biblioteka `jarvo_rdzen` ([`jarvo-wtyczki`](jarvo-wtyczki)) wołana przez `jarvo/wtyczki.py`,
* modele mowy (`infra/bin/jarvo-stt`, `jarvo-tts`) i CAD (`cad_model_biblioteka.py`): biblioteki tych modeli są w Pythonie,
* cienkie styki bibliotek w skillach: `ocr_model.py` (Indra, PDFium), `konwertuj_model.py` (Pillow, pikepdf),
  `ostrozna_model.py` (Camoufox, trafilatura); trasy, limity i komunikaty są w `jarvo skrypt`,
* `scripts/rdzen.py` i `scripts/pakiet_jarva.py`: pobranie i złożenie programów, zanim jest `jarvo`.

| skrzynia | co |
|---|---|
| [`jarvo-fundament`](jarvo-fundament) | ścieżki, otoczenie, pliki, zamki, procesy, sieć, SQLite, JSON, tekst, liczby i błędy |
| [`jarvo-logika-instalacji`](jarvo-logika-instalacji) | instalacja, aktualizacja, konfiguracja, polecenia i nadzór usług |
| [`jarvo-narzedzia`](jarvo-narzedzia) | fasada narzędzi floty i skryptów: re-eksportuje [`jarvo-narzedzia-inne`](jarvo-narzedzia-inne) i cztery grupy profili [`jarvo-narzedzia-profili-1`](jarvo-narzedzia-profili-1)…[`jarvo-narzedzia-profili-4`](jarvo-narzedzia-profili-4), budowane równolegle |
| [`jarvo-skrypty`](jarvo-skrypty) | polecenia `jarvo skrypt` i logika skryptów floty bez Pythona |
| [`jarvo-konwerter`](jarvo-konwerter) | zamiany plików wbudowane w `jarvo skrypt konwertuj`: obrazy, SVG, PSD, PDF, modele 3D, napisy, czcionki; każdy wynik czytany od nowa |
| [`jarvo-logika-panelu`](jarvo-logika-panelu) | logika rozmów i panelu, niezależna od serwera HTTP |
| [`jarvo-logika-wiedzy`](jarvo-logika-wiedzy) | pamięć sesji i polecenia wiedzy |
| [`jarvo-logika-komputera`](jarvo-logika-komputera) | okna i zasady Komputera |
| [`jarvo-argumenty`](jarvo-argumenty) | parser i pomoc argumentów polecenia `jarvo` oraz skryptów agentów (zgodność z argparse) |
| [`jarvo`](jarvo) | binarka CLI: wersja i pomoc, diagnoza i logi, serwis, instalacja, flota, sesje i urządzenia |
| [`jarvo-panel`](jarvo-panel) | osobny serwer HTTP panelu z Axum, bez ładowania interpretera Pythona |
| [`jarvo-kanal`](jarvo-kanal), [`jarvo-nadzorca`](jarvo-nadzorca), [`jarvo-siec`](jarvo-siec) | kanał sterowania, procesy usług i panel w sieci |
| [`jarvo-stan`](jarvo-stan), [`jarvo-os`](jarvo-os), [`jarvo-wiedza-cli`](jarvo-wiedza-cli), [`jarvo-skarbiec`](jarvo-skarbiec) | raporty, oś floty, skarbiec i rutyny |
| [`jarvo-instalacja`](jarvo-instalacja), [`jarvo-aktualizacja`](jarvo-aktualizacja), [`jarvo-odinstalowanie`](jarvo-odinstalowanie), [`jarvo-dodatki`](jarvo-dodatki) | instalacja i utrzymanie programu |
| [`jarvo-flota`](jarvo-flota), [`jarvo-build`](jarvo-build), [`jarvo-install-fleet`](jarvo-install-fleet), [`jarvo-branding`](jarvo-branding), [`jarvo-bin-floty`](jarvo-bin-floty) | przygotowanie floty, panelu i poleceń narzędziowych |
| [`jarvo-agenci`](jarvo-agenci), [`jarvo-sesje`](jarvo-sesje), [`jarvo-local-ai`](jarvo-local-ai), [`jarvo-telefon`](jarvo-telefon), [`jarvo-komputer-polecenie`](jarvo-komputer-polecenie) | agenci, silniki sesji, modele lokalne, telefon i polecenie Komputera |
| [`jarvo-komputer`](jarvo-komputer) | usługa Chromium, bramka MCP i obsługa wtyczek `jarvo-komputer` i `jarvo-przegladarka` |

| [`jarvo-wtyczki`](jarvo-wtyczki) | biblioteka `jarvo_rdzen` z C ABI dla wtyczek Hermesa i programów mowy; tu też strumień rozmowy panelu |
| [`jarvo-wektory`](jarvo-wektory) | usługa wyszukiwania po znaczeniu: model e5 w ONNX Runtime i ranking notatek |
| [`jarvo-wideo`](jarvo-wideo) | edytor, film, napisy i render Wideografa |

Wersję Rusta przypina [`rust-toolchain.toml`](rust-toolchain.toml) (rustup pobiera ją sam), zależności `Cargo.lock`.

## Panel

Nadzorca programu `jarvo` uruchamia go na porcie panelu (`JARVO_PANEL_PORT`, domyślnie 9119).
Dashboard Hermesa stoi za panelem na prywatnym porcie (`JARVO_HERMES_PORT`, domyślnie pierwszy wolny od 9121),
jako ukryta usługa `hermes-panel`: ma `HERMES_DASHBOARD_SESSION_TOKEN` równy losowemu `JARVO_PANEL_KEY`
(co najmniej 32 bajty), `JARVO_HQ_SILNIK=0` i `JARVO_HQ_SIEC=0`, a jego stan trafia do
`<stan>/nadzorca-ukryte.json`, nie do `nadzorca.json`, więc `jarvo status` i `doctor` widzą tylko panel.
Panel dostaje `HERMES_HOME`, `JARVO_HERMES_PORT`, `JARVO_PANEL_KEY`, `JARVO_HERMES_PYTHON`,
`JARVO_PANEL_OBSERWATOR=1` i `JARVO_PANEL_BEZ_STDIN=1`. Proces wypisuje adres `127.0.0.1:port`
i kończy pracę po zamknięciu stdin (albo sygnałem, gdy działa pod nadzorcą). Klient używa `X-Hermes-Session-Token` jak w dashboardzie.

Podgląd plików działa pod osobnym adresem `127.0.0.1:9120`. Ustawienie `JARVO_PREVIEW_PORT=0`
wyłącza go. Konfiguracja dostępu sieciowego pozostaje w `jarvo/konfig/panel-siec.json`.
`JARVO_HQ_API_BASE` wskazuje bramę profili Hermesa, domyślnie na `127.0.0.1:8642`.
`JARVO_HERMES_PYTHON` wskazuje interpreter Hermesa dla wywołań jego prywatnych funkcji oraz skryptów
aplikacji agentów. Odczyty zadań, raportów, osi i rozmów oraz strumień nie potrzebują tego pomocnika.

## Fundament

Wspólne operacje importuj z `jarvo_fundament`:

* `sciezki::uklad` wyznacza katalogi instalacji z `otoczenie::Proces` lub przekazanego słownika.
* `jarvo_fundament::sciezka` łączy ścieżki i wyznacza rodzica, nazwę oraz ścieżkę względną, a `system` obsługuje różnice systemów.
* `jarvo_fundament::usun_drzewo` sprawdza przerwanie przy każdym wpisie. Dowiązania i junction usuwa bez wchodzenia do celu. Tylko przy sprzątaniu archiwum na Windows może zdjąć atrybut tylko do odczytu z pliku albo katalogu.
* `przenosne::zapisz_atomowo` zapisuje prywatny plik z synchronizacją, `zapisz_tekst` zachowuje podany tryb, a `zapisz_program` obsługuje zajęty plik wykonywalny.
* `przenosne::Zamek` blokuje plik do zwolnienia lub końca życia blokady, `zajety` rozpoznaje konflikt, a `chron` ustawia dostęp właściciela.
* `jarvo_fundament::proces::wynik` uruchamia polecenie z limitem i przerwaniem całego drzewa, a `strumien` przekazuje oczyszczone wiersze do logu.
* `Blad` przenosi rodzaj błędu i ścieżki, a `jarvo_fundament::sprawdz_przerwanie` przekazuje przerwanie IO.
* `jarvo_fundament::sqlite::otworz_ro` otwiera bazę tylko do odczytu z limitem zajętości, a `odczyt` pozwala przerwać czekanie.
* `jarvo_fundament::json::loads` i `z_bajtow` zachowują dowolnie duże liczby całkowite, `NaN`, nieskończoność i samotne surogaty. `wczytaj_json` czyta słownik stanu. Do zapisu służą `dumps` i `kompakt`, do odczytu liczby zmiennoprzecinkowej `jako_float`.
* `jarvo_fundament::tekst::zloz` normalizuje nazwy do porównań, `sekret` rozpoznaje nazwy zmiennych, a `bez_sekretow` maskuje dane logowania w URL.
* `jarvo_fundament::skrot::plik_hex` liczy SHA-256 porcjami, a `skrot_srodowiska` wyznacza wspólny identyfikator środowiska.
* `jarvo_fundament::siec::Klient` pobiera przez HTTPS z kontrolą celu i przekierowań, a wyjątek dla lokalnego HTTP służy wyłącznie instalatorowi.

## Programy w repo i w instalacji

```
python scripts/rdzen.py zapewnij
```

Biblioteka zgodna z `rust/` zostaje; inaczej przychodzi z wydania GitHuba `rdzen-<skrót12>` (pliki tej platformy, suma
z `SUMY.txt`), a gdy wydania nie ma i jest `cargo`, buduje się na miejscu. Trafia do `jarvo/` (`jarvo_rdzen.abi3.so`,
Windows `jarvo_rdzen.pyd`), a obok niej `jarvo/jarvo_rdzen.skrot` ze skrótem i platformą; oba ignoruje git.
`pytest` bez zgodnej biblioteki kończy się od razu tą radą (`tests/conftest.py`).

Skrót (`python scripts/rdzen.py skrot`) to SHA-256 listy `<sha256 pliku>  <ścieżka>` śledzonych plików pod `rust/`,
liczony tak samo z checkoutu i z archiwum wersji: commit, który nie rusza `rust/`, używa tej samej paczki. Wydanie
buduje [`rdzen.yml`](../.github/workflows/rdzen.yml) przy pushu na `main` ze zmianą w `rust/`:
na 5 platformach (`linux-x64`, `linux-arm64`, `macos-arm64`, `windows-x64`, `windows-arm64`) pliki
`jarvo_rdzen-<platforma>.<so|pyd>`, `jarvo-<platforma>[.exe]`, `jarvo-panel-<platforma>[.exe]`,
`jarvo-komputer-<platforma>[.exe]`, dla testów w `ci.yml` `jarvo-komputer-proby-<platforma>[.exe]`, i `SUMY.txt`.
Wydanie wychodzi z Linuksem i Windowsem, a macOS dochodzi do niego osobno. `cargo test` biegnie obok i nie wstrzymuje
wydania: czy commit może iść dalej, mówi `python scripts/testy.py komplet SHA`.

### Dystrybucja w jednym pliku

Po zbudowaniu biblioteki wtyczek i `jarvo-panel` (`cargo build --release -p jarvo-panel`) z korzenia repo wykonaj
`python scripts/pakiet_jarva.py --panel rust/target/release/jarvo-panel <plik.tar.gz>`.
Przy `cargo build --release --locked -p jarvo` w `rust/` ustaw `JARVO_PAKIET` na pełną ścieżkę tego pliku
oraz `JARVO_PAKIET_SHA` na pełny SHA bieżącego commita. Uruchomienie tej binarki poza drzewem kodu z argumentem
`instaluj` rozpakowuje zasoby w katalogu wersji (w tym `bin/jarvo-panel`), skąd działa dalej zainstalowane polecenie.
## Wtyczki Hermesa

Błąd oceny blokuje wywołanie narzędzia. Kod Pythona w poleceniu agenta rozpoznaje `ast` tej samej wersji CPythona,
która uruchamia Hermesa (`zgody/plugin/rozbior.py`).

W jednym procesie dany plik SQLite może otwierać tylko jeden silnik, także do odczytu. W Hermesie jego bazy, rozmowy
i oś floty obsługuje `sqlite3`, a indeks `wiedza.db` [skarbiec](jarvo-skarbiec) przez `rusqlite`.

## Skrypty agentów

`jarvo skrypt --help` wypisuje nazwy z [`jarvo-skrypty`](jarvo-skrypty). Po nazwie wszystkie opcje, również `--help`,
trafiają do skryptu.

## Kontrole

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
../scripts/hooks/dlug-tylko-w-dol --liczby
```

Nieużywany kod jest błędem (`dead_code` i `unused` w `[workspace.lints.rust]`), a `pub` ma tylko to, czego używa inna
skrzynka: reszta jest `pub(crate)`, bo martwej pozycji `pub` kompilator nie zgłosi. Budowa wydania i budowa lokalna przez
`scripts/rdzen.py` mają `--cap-lints=warn`, więc nowe ostrzeżenie ich nie zatrzyma.

[`dlug.txt`](dlug.txt) trzyma liczby długu: wyłączenia ostrzeżeń, zbędne zależności i `pub` na wyrost. Mogą tylko maleć;
pilnuje tego [`scripts/hooks/dlug-tylko-w-dol`](../scripts/hooks/dlug-tylko-w-dol) przy każdym pushu i w `ci` (opis liczb
jest na górze skryptu). Po zmniejszeniu zapisz nowe: `scripts/hooks/dlug-tylko-w-dol --zapisz`. Wyłączenie potrzebuje
komentarza z powodem, a zależność potrzebna bez użycia w kodzie komentarza `# bez użycia w kodzie: powód` nad wpisem.

Testy Komputera w pytest: `cargo build -p jarvo-komputer --features proby` i `JARVO_KOMPUTER_PROBY` z pełną ścieżką
programu z `target/debug`. Programy, które pobiera instalacja, nie mają styków testowych.
