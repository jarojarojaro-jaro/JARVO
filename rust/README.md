# Jarvo w Ruście

Program `jarvo` korzysta bezpośrednio z rdzenia i natywnych adapterów. Nie ładuje `jarvo-py`.
Hermes nadal jest osobnym procesem ze swoim środowiskiem. Pakiet Pythona pozostaje dostępny podczas migracji.
Zgodność poleceń sprawdzamy względem wersji `c69cbc2b`, łącznie z kodami wyjścia i zmianami plików.

| skrzynia | co |
|---|---|
| [`jarvo-fundament`](jarvo-fundament) | ścieżki, otoczenie, pliki, zamki, procesy, sieć, SQLite, JSON, tekst, liczby i błędy |
| [`jarvo-logika-instalacji`](jarvo-logika-instalacji) | instalacja, aktualizacja, konfiguracja, polecenia i nadzór usług |
| [`jarvo-narzedzia`](jarvo-narzedzia) | fasada narzędzi floty i skryptów: re-eksportuje [`jarvo-narzedzia-inne`](jarvo-narzedzia-inne) i cztery grupy profili [`jarvo-narzedzia-profili-1`](jarvo-narzedzia-profili-1)…[`jarvo-narzedzia-profili-4`](jarvo-narzedzia-profili-4), budowane równolegle |
| [`jarvo-skrypty`](jarvo-skrypty) | polecenia `jarvo skrypt` i logika skryptów floty bez Pythona |
| [`jarvo-logika-panelu`](jarvo-logika-panelu) | logika rozmów i panelu, niezależna od serwera HTTP |
| [`jarvo-logika-wiedzy`](jarvo-logika-wiedzy) | pamięć sesji i polecenia wiedzy |
| [`jarvo-logika-komputera`](jarvo-logika-komputera) | okna i zasady Komputera |
| [`jarvo-argumenty`](jarvo-argumenty) | parser i pomoc argumentów polecenia `jarvo` oraz skryptów agentów (zgodność z argparse) |
| [`jarvo-py`](jarvo-py) | moduł natywny `jarvo_rdzen` (PyO3, stabilne ABI od Pythona 3.11) w pakiecie jako `jarvo/jarvo_rdzen.abi3.so` (Windows `.pyd`); `jarvo/sciezki.py`, `przenosne.py`, `manifest.py`, `chrome.py`, `srodowisko.py`, `tesseract.py`, `pobieracz.py`, `mozg_sesji.py`, `straz_omp.py`, `manimgx.py`, `venvy.py`, `hermes.py` i `sprzatanie_kart.py` re-eksportują jego podmoduły |
| [`jarvo`](jarvo) | binarka CLI: wersja i pomoc, diagnoza i logi, serwis, instalacja, flota, sesje i urządzenia |
| [`jarvo-panel`](jarvo-panel) | osobny serwer HTTP panelu z Axum, bez ładowania interpretera Pythona |
| [`jarvo-kanal`](jarvo-kanal), [`jarvo-nadzorca`](jarvo-nadzorca), [`jarvo-siec`](jarvo-siec) | kanał sterowania, procesy usług i panel w sieci |
| [`jarvo-stan`](jarvo-stan), [`jarvo-os`](jarvo-os), [`jarvo-wiedza-cli`](jarvo-wiedza-cli), [`jarvo-skarbiec`](jarvo-skarbiec) | raporty, oś floty, skarbiec i rutyny |
| [`jarvo-instalacja`](jarvo-instalacja), [`jarvo-aktualizacja`](jarvo-aktualizacja), [`jarvo-odinstalowanie`](jarvo-odinstalowanie), [`jarvo-dodatki`](jarvo-dodatki) | instalacja i utrzymanie programu |
| [`jarvo-flota`](jarvo-flota), [`jarvo-build`](jarvo-build), [`jarvo-install-fleet`](jarvo-install-fleet), [`jarvo-branding`](jarvo-branding), [`jarvo-bin-floty`](jarvo-bin-floty) | przygotowanie floty, panelu i poleceń narzędziowych |
| [`jarvo-agenci`](jarvo-agenci), [`jarvo-sesje`](jarvo-sesje), [`jarvo-local-ai`](jarvo-local-ai), [`jarvo-telefon`](jarvo-telefon), [`jarvo-komputer-polecenie`](jarvo-komputer-polecenie) | agenci, silniki sesji, modele lokalne, telefon i polecenie Komputera |
| [`jarvo-komputer`](jarvo-komputer) | usługa Chromium, bramka MCP i obsługa wtyczek `jarvo-komputer` i `jarvo-przegladarka` |

Wersję Rusta przypina [`rust-toolchain.toml`](rust-toolchain.toml) (rustup pobiera ją sam), zależności `Cargo.lock`.

## Osobny serwer panelu

`jarvo-panel` jest osobnym procesem Axum, nie wymaga modułu Pythona. Budowa: `cargo build -p jarvo-panel`.
Nadzorca programu `jarvo` uruchamia go na porcie panelu (`JARVO_PANEL_PORT`, domyślnie 9119), gdy binarka
`jarvo-panel` jest w katalogu wersji; bez niej działa dotychczasowy dashboard Hermesa. Dashboard Hermesa stoi
wtedy za panelem na prywatnym porcie (`JARVO_HERMES_PORT`, domyślnie 9121, a gdy panel ma 9121, to 9122),
jako ukryta usługa `hermes-panel`: ma `HERMES_DASHBOARD_SESSION_TOKEN` równy losowemu `JARVO_PANEL_KEY`
(co najmniej 32 bajty), `JARVO_HQ_SILNIK=0` i `JARVO_HQ_SIEC=0`, a jego stan trafia do
`<stan>/nadzorca-ukryte.json`, nie do `nadzorca.json`, więc `jarvo status` i `doctor` widzą tylko panel.
Panel dostaje `HERMES_HOME`, `JARVO_HERMES_PORT`, `JARVO_PANEL_KEY`, `JARVO_HERMES_PYTHON`,
`JARVO_PANEL_OBSERWATOR=1` i `JARVO_PANEL_BEZ_STDIN=1`. Proces wypisuje adres `127.0.0.1:port`
i kończy pracę po zamknięciu stdin (albo sygnałem, gdy działa pod nadzorcą). Klient używa
`X-Hermes-Session-Token` jak w dashboardzie. Tylko podczas porównania `JARVO_PANEL_PROBA=1` przekazuje
nieprzeniesione trasy wtyczek Jarva do Hermesa i zlicza je. Bez tej opcji brak trasy Jarva daje 404.
Przy `JARVO_E2E=1` nagłówek `X-Jarvo-Silnik: 0` symuluje niedostępny silnik rozmów bez przekazywania tras.

Paczka `jarvo` i wydanie `rdzen-<skrót12>` zawierają `jarvo-panel` (`scripts/pakiet_jarva.py --panel`,
`scripts/rdzen.py program`, `jarvo update` przez `jarvo-aktualizacja`): sumy są sprawdzane przed zapisem,
a aktualizacja zachowuje istniejącą binarkę `jarvo` i dokłada panel. `jarvo-panel` jest uruchamiany przez
nadzorcę tylko na oddzielnej instalacji albo w próbie, nie obok żywego dashboardu.

`JARVO_PANEL_OBSERWATOR=1` uruchamia obsługę kolejki rozmów, obserwatora i zbieranie osi floty.
Włączaj tę opcję tylko na oddzielnej instalacji, bez drugiego procesu prowadzącego te same rozmowy.
Podgląd plików działa pod osobnym adresem `127.0.0.1:9120`. Ustawienie `JARVO_PREVIEW_PORT=0`
wyłącza go. Konfiguracja dostępu sieciowego pozostaje w `jarvo/konfig/panel-siec.json`.
`JARVO_HQ_API_BASE` wskazuje bramę profili Hermesa, domyślnie na `127.0.0.1:8642`.
`JARVO_HERMES_PYTHON` wskazuje interpreter Hermesa dla wywołań jego prywatnych funkcji oraz skryptów
aplikacji agentów. Odczyty zadań, raportów, osi i rozmów oraz strumień nie potrzebują tego pomocnika.

Porównanie po HTTP na Linuksie (z korzenia repo, po budowie, w środowisku testów z `requirements-dev.txt`,
Python 3.11 lub nowszy z dynamiczną biblioteką SQLite). Skrypt buduje do próby tę samą wersję SQLite,
której używa Rust. Dzięki temu porównuje nawet numer wersji w nagłówkach plików baz.

```sh
tmp=$(mktemp -d)
git archive c69cbc2b hq/plugin/'*.py' komputer/zgoda_karty.py tests/test_silnik_rozmow.py tests/test_raporty.py tests/test_os_floty.py tests/test_os_floty_odwolaj.py tests/test_aplikacje_agentow.py tests/test_mozg_zrodla.py | tar x -C "$tmp"
bash tests/porownanie_panelu/http.sh "$tmp" rust/target/debug/jarvo-panel
```

Test zgodności z przypiętą wersją Hermesa porównuje redakcję, ścieżki i projekcję historii.
W środowisku testowym Hermesa uruchom `python tests/porownanie_panelu/hermes.py "$tmp" "$hermes" "$tmp/porcja.jsonl"`
(`hermes` to katalog jego źródeł z wersji w `vendor/natywne.yaml`), potem z katalogu `rust`
`JARVO_PORCJA_HERMESA="$tmp/porcja.jsonl" cargo test -p jarvo-panel porownanie`.

Bramkę sieciową porównasz bez udostępniania panelu w sieci. Użyj tego samego zegara dla obu procesów
(z korzenia repo, `tmp` to katalog z rozpakowanym archiwum jak wyżej):

```sh
cc -O2 -Wall -shared -fPIC tests/porownanie_panelu/zegar.c -o "$tmp/zegar.so"
LD_PRELOAD="$tmp/zegar.so" python tests/porownanie_panelu/dostep.py "$tmp" "$tmp/siec.jsonl"
(cd rust && JARVO_PORCJA_DOSTEPU="$tmp/siec.jsonl" LD_PRELOAD="$tmp/zegar.so" cargo test -p jarvo-panel porcja_dostepu_roznicowy)
```

## Fundament dla modułów, CLI i panelu

Program i serwer korzystają bezpośrednio ze skrzyń obszarów, bez PyO3 w logice. Wspólne operacje importuj z `jarvo_fundament`.

* `sciezki::uklad` wyznacza katalogi instalacji z `otoczenie::Proces` lub przekazanego słownika.
* `jarvo_fundament::sciezka` łączy ścieżki i wyznacza rodzica, nazwę oraz ścieżkę względną, a `system` obsługuje różnice systemów.
* `jarvo_fundament::usun_drzewo` sprawdza przerwanie przy każdym wpisie. Dowiązania i junction usuwa bez wchodzenia do celu. Tylko przy sprzątaniu archiwum na Windows może zdjąć atrybut tylko do odczytu ze zwykłego pliku.
* `przenosne::zapisz_atomowo` zapisuje prywatny plik z synchronizacją, `zapisz_tekst` zachowuje podany tryb, a `zapisz_program` obsługuje zajęty plik wykonywalny.
* `przenosne::Zamek` blokuje plik do zwolnienia lub końca życia blokady, `zajety` rozpoznaje konflikt, a `chron` ustawia dostęp właściciela.
* `jarvo_fundament::proces::wynik` uruchamia polecenie z limitem i przerwaniem całego drzewa, a `strumien` przekazuje oczyszczone wiersze do logu.
* `Blad` przenosi rodzaj błędu i ścieżki, `jarvo_fundament::sprawdz_przerwanie` przekazuje przerwanie IO, a `wspolne::przerwanie_py` w wiązaniu zachowuje wyjątek Ctrl+C.
* `jarvo_fundament::sqlite::otworz_ro` otwiera bazę tylko do odczytu z limitem zajętości, a `odczyt` pozwala przerwać czekanie.
* `jarvo_fundament::json::loads` i `z_bajtow` zachowują dowolnie duże liczby całkowite, `NaN`, nieskończoność i samotne surogaty. `wczytaj_json` czyta słownik stanu. Do zapisu służą `dumps` i `kompakt`, do odczytu liczby zmiennoprzecinkowej `jako_float`.
* `jarvo_fundament::tekst::zloz` normalizuje nazwy do porównań, `sekret` rozpoznaje nazwy zmiennych, a `bez_sekretow` maskuje dane logowania w URL.
* `jarvo_fundament::skrot::plik_hex` liczy SHA-256 porcjami, a `skrot_srodowiska` wyznacza wspólny identyfikator środowiska.
* `jarvo_fundament::siec::Klient` pobiera przez HTTPS z kontrolą celu i przekierowań, a wyjątek dla lokalnego HTTP służy wyłącznie instalatorowi.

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
na 5 platformach (`linux-x64`, `linux-arm64`, `macos-arm64`, `windows-x64`, `windows-arm64`) moduł i programy,
`cargo test`, import modułu, potem pliki `jarvo_rdzen-<platforma>.<so|pyd>`, `jarvo-<platforma>[.exe]`,
`jarvo-panel-<platforma>[.exe]`, `jarvo-komputer-<platforma>[.exe]` i `SUMY.txt`.

Bootstrap i testy używają `zapewnij` do pobrania modułu wtyczek. Po wywołaniu `jarvo update` z wersji Python
`jarvo/start.py` w archiwum nowej wersji pobiera również binarkę z tego samego wydania, sprawdza sumy i przekazuje
jej instalację oraz diagnozę. Brak pliku lub błędna suma zatrzymują zmianę wersji. Polecenie i nadzorca po zmianie
uruchamiają binarkę. Powrót przez `jarvo update --ref <pełny SHA poprzedniej wersji>` korzysta z jej instalatora
i Pythona 3.13 w katalogu Jarva, nie z interpretera w PATH.

### Dystrybucja w jednym pliku

Po zbudowaniu modułu wtyczek i `jarvo-panel` (`cargo build --release -p jarvo-panel`) z korzenia repo wykonaj
`python scripts/pakiet_jarva.py --panel rust/target/release/jarvo-panel <plik.tar.gz>`.
Przy `cargo build --release --locked -p jarvo` w `rust/` ustaw `JARVO_PAKIET` na pełną ścieżkę tego pliku
oraz `JARVO_PAKIET_SHA` na pełny SHA bieżącego commita. Uruchomienie tej binarki poza drzewem kodu z argumentem
`instaluj` rozpakowuje zasoby w katalogu wersji (w tym `bin/jarvo-panel`), skąd działa dalej zainstalowane polecenie.
Na gałęzi `proba/instalacja` osobna maszyna każdego systemu sprawdza instalację bez checkoutu i bez Pythona
w PATH polecenia, aktualizację, powrót i stan komputera po odinstalowaniu.

## Granica wtyczek Hermesa

[Zgody](jarvo-zgody) i [wiedza](jarvo-wiedza) korzystają z jednego modułu `jarvo_rdzen`.
Przed uruchomieniem wtyczek z repo przygotuj go poleceniem `python scripts/rdzen.py zapewnij`.
Hermes rejestruje haki i narzędzia w Pythonie, przekazuje kontekst sesji i udostępnia model.
Decyzje podejmuje Rust. Błąd oceny blokuje wywołanie. Kod Pythona w poleceniu rozpoznaje
`ast` tej samej wersji CPythona, która uruchamia Hermesa.

W jednym procesie dany plik SQLite może otwierać tylko jeden silnik, także do odczytu.
W Hermesie jego bazy, rozmowy i oś floty obsługuje `sqlite3`. Indeks `wiedza.db` obsługuje
[skarbiec](jarvo-skarbiec) przez `rusqlite`, również w panelu i usłudze wektorów.
Model i obliczenia macierzy pozostają w `wektory.py`.

## Kontrole

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Binarka: `cargo build --release -p jarvo`, potem `target/release/jarvo version`.

## Skrypty agentów

`jarvo skrypt --help` wypisuje nazwy z `jarvo-skrypty`. Po nazwie wszystkie opcje, również `--help`, trafiają do skryptu.
Agent Ads uruchamia `jarvo skrypt planer`, `jarvo skrypt eksperyment`, `jarvo skrypt eksport` i `jarvo skrypt paczka`.
Testy poleceń korzystają z `cargo build --locked -p jarvo` w `rust/` albo binarki wskazanej przez `JARVO_TEST_BIN`.

* `profiles/jarvo-studio/scripts/check_media.py`: `jarvo.jarvo_rdzen.profiles_check_media`.
* `profiles/jarvo/scripts/briefy.py`: `jarvo.jarvo_rdzen.profiles_briefy`.
* `profiles/jarvo/scripts/liczby.py`: `jarvo.jarvo_rdzen.profiles_liczby`.
* `profiles/jarvo/scripts/swiezosc.py`: `jarvo.jarvo_rdzen.profiles_swiezosc`.
* `profiles/jarvo-lowca/scripts/ceidg.py`: `jarvo.jarvo_rdzen.profiles_ceidg`.
* `profiles/jarvo-lowca/scripts/krs.py`: `jarvo.jarvo_rdzen.profiles_krs`.
* `profiles/jarvo-mobile/scripts/paczki.py`: `jarvo.jarvo_rdzen.profiles_paczki`.
* `profiles/jarvo-mobile/scripts/ze_strony.py`: `jarvo.jarvo_rdzen.profiles_ze_strony`.
* `profiles/jarvo/scripts/kopalnia.py`: `jarvo.jarvo_rdzen.profiles_kopalnia`.
* `profiles/jarvo-mobile/scripts/bramka.py`: `jarvo.jarvo_rdzen.profiles_bramka`.
* `profiles/jarvo/scripts/brief_daily.py`: `jarvo.jarvo_rdzen.profiles_brief_daily`.
* `profiles/jarvo/scripts/review_weekly.py`: `jarvo.jarvo_rdzen.profiles_review_weekly`.
* `profiles/jarvo-mobile/scripts/utrzymanie.py`: `jarvo.jarvo_rdzen.profiles_utrzymanie`.
* `profiles/jarvo/scripts/_sciezki.py`: `jarvo.jarvo_rdzen.profiles__sciezki`.
* `profiles/jarvo/scripts/pack.py`: `jarvo.jarvo_rdzen.profiles_pack`.
* `profiles/jarvo/skills/ekran/praca-na-ekranie/scripts/nagraj.py`: `jarvo.jarvo_rdzen.profiles_nagraj`.
* `profiles/jarvo/skills/warsztat/lista-wyboru/scripts/lista.py`: `jarvo.jarvo_rdzen.profiles_lista`.
* `profiles/jarvo-lowca/scripts/lowca_lib.py`: `jarvo.jarvo_rdzen.profiles_lowca_lib`.
* `profiles/jarvo-mobile/scripts/ios_ci.py`: `jarvo.jarvo_rdzen.profiles_ios_ci`.
* `profiles/jarvo-mobile/scripts/mobile_lib.py`: `jarvo.jarvo_rdzen.profiles_mobile_lib`.
* `profiles/jarvo-mobile/scripts/urzadzenie.py`: `jarvo.jarvo_rdzen.profiles_urzadzenie`.
* `profiles/jarvo-sherlock/scripts/fakty.py`: `jarvo.jarvo_rdzen.profiles_fakty`.
* `profiles/jarvo-web/scripts/seo_check.py`: `jarvo.jarvo_rdzen.profiles_seo_check`.
* `profiles/jarvo/scripts/raport_strona.py`: `jarvo.jarvo_rdzen.profiles_raport_strona`.
* `profiles/jarvo-lowca/scripts/strona.py`: `jarvo.jarvo_rdzen.profiles_strona`.
* `profiles/jarvo-mobile/scripts/audyt_mobilny.py`: `jarvo.jarvo_rdzen.profiles_audyt_mobilny`.
* `profiles/jarvo/scripts/prosty.py`: `jarvo.jarvo_rdzen.profiles_prosty`.
* `profiles/jarvo-mobile/scripts/aplikacja.py`: `jarvo.jarvo_rdzen.profiles_aplikacja`.
* `profiles/jarvo-mobile/scripts/pakiet.py`: `jarvo.jarvo_rdzen.profiles_pakiet`.
* `profiles/jarvo-web/scripts/indexnow.py`: `jarvo.jarvo_rdzen.profiles_indexnow`.
* `profiles/jarvo/scripts/lekcje.py`: `jarvo.jarvo_rdzen.profiles_lekcje`.
* `profiles/jarvo/scripts/wgraj.py`: `jarvo.jarvo_rdzen.profiles_wgraj`.
* `profiles/jarvo-lowca/scripts/przetargi.py`: `jarvo.jarvo_rdzen.profiles_przetargi`.
* `profiles/jarvo-lowca/scripts/zrodlo.py`: `jarvo.jarvo_rdzen.profiles_zrodlo`.
* `profiles/jarvo-mobile/scripts/sklep_check.py`: `jarvo.jarvo_rdzen.profiles_sklep_check`.
* `profiles/jarvo/scripts/patrol.py`: `jarvo.jarvo_rdzen.profiles_patrol`.
* `profiles/jarvo/scripts/fleet_report.py`: `jarvo.jarvo_rdzen.profiles_fleet_report`.
* `profiles/jarvo-mobile/scripts/wydanie.py`: `jarvo.jarvo_rdzen.profiles_wydanie`.

## Porównanie z wersją w Pythonie
Porównanie binarki z oryginałem na Linuksie (Python 3.13 służy wyłącznie do prób, w `PATH` poleceń nie ma Pythona):
z korzenia repo `rust/zgodnosc/archiwum.sh /tmp/oryginal.tar.gz`, następnie
`python3.13 rust/zgodnosc/porownaj.py /tmp/oryginal.tar.gz rust/target/release/jarvo`.
Każdy przypadek używa dwóch osobnych kopii pod tą samą ścieżką. Porównanie sprawdza kod wyjścia,
oba strumienie bajt po bajcie, treść plików, dowiązania i uprawnienia. Szerokość terminala ustawia `--kolumny`,
a losowanie powtarza się po podaniu tego samego `--ziarno`.
Pojedynczy zakres wybiera `--grupa poczatek`, `odczyt`, `serwis` lub `program`. Próba samej binarki bez
kodu Pythona i bez interpretera w PATH: `bash rust/zgodnosc/czysta.sh rust/target/release/jarvo vendor/natywne.lock.json`.
Opcja `--pomiar` w porównaniu dodaje numer próby, czas w µs i szczyt RSS w KiB (Python, potem Rust) oraz argumenty.
To próba na pustym korzeniu i przygotowanych układach plików, nie instalacja Hermesa ani modeli.
W `doctor` porównanie wymaga wersji i ścieżki Pythona Hermesa albo diagnozy jego braku, a także dokładnej wersji
wbudowanego SQLite, ścieżki binarki i wyniku FTS5. Osobno sprawdza SQLite Hermesa. Nagłówek `instaluj` i `up`
ma podawać wersję Pythona z manifestu.

## Narzędzia i skrypty
* `infra/bin/jarvo_tts_pl.py`: `jarvo.jarvo_rdzen.infra_jarvo_tts_pl`.
* `infra/komputer/okna.py`: `jarvo.jarvo_rdzen.infra_okna`.
* `infra/komputer/zasady.py`: `jarvo.jarvo_rdzen.infra_zasady`.
* `infra/node/node_floty.py`: `jarvo.jarvo_rdzen.infra_node_floty`.
* `scripts/atrapa_modelu.py`: `jarvo.jarvo_rdzen.scripts_atrapa_modelu`.
* `scripts/jarvo_link.py`: `jarvo.jarvo_rdzen.scripts_jarvo_link` korzysta z tych samych funkcji podglądu `hq_hq_core` co panel, bez wczytywania `hq_core.py`.
* `scripts/odcisk.py`: `jarvo.jarvo_rdzen.scripts_odcisk`.
* `scripts/odswiez_prompt.py`: `jarvo.jarvo_rdzen.scripts_odswiez_prompt`.
* `scripts/prune_skills.py`: `jarvo.jarvo_rdzen.scripts_prune_skills`.
* `shared/skills/graf-kodu/scripts/graf_kodu.py`: `jarvo.jarvo_rdzen.shared_graf_kodu`.

## Moduły pakietu Jarvo
* `jarvo/autostart.py`: `jarvo.jarvo_rdzen.autostart`.
* `jarvo/zmiany_hosta.py`: `jarvo.jarvo_rdzen.zmiany_hosta`.
* `jarvo/bin_floty.py`: `jarvo.jarvo_rdzen.bin_floty`.
* `jarvo/modele.py`: `jarvo.jarvo_rdzen.modele`.
* `jarvo/os_floty_cli.py`: `jarvo.jarvo_rdzen.os_floty_cli`.
* `jarvo/paczka.py`: `jarvo.jarvo_rdzen.paczka`.
* `jarvo/sesje_omp.py`: `jarvo.jarvo_rdzen.sesje_omp`.
* `jarvo/agenci.py`: `jarvo.jarvo_rdzen.agenci`.
* `jarvo/android.py`: `jarvo.jarvo_rdzen.android`.
* `jarvo/cli.py`: `jarvo.jarvo_rdzen.cli`.
* `jarvo/dodatki.py`: `jarvo.jarvo_rdzen.dodatki`.
* `jarvo/lekki_profil.py`: `jarvo.jarvo_rdzen.lekki_profil`.
* `jarvo/lokalny_instalator.py`: `jarvo.jarvo_rdzen.lokalny_instalator`.
* `jarvo/panel_siec.py`: `jarvo.jarvo_rdzen.panel_siec`.
* `jarvo/przy_uzyciu.py`: `jarvo.jarvo_rdzen.przy_uzyciu`.
* `jarvo/stan.py`: `jarvo.jarvo_rdzen.stan`.
* `jarvo/instalator.py`: `jarvo.jarvo_rdzen.instalator`.
* `jarvo/aktualizacja.py`: `jarvo.jarvo_rdzen.aktualizacja`.
* `jarvo/local_ai.py`: `jarvo.jarvo_rdzen.local_ai`.
* `jarvo/nadzorca.py`: `jarvo.jarvo_rdzen.nadzorca`.
* `jarvo/flota.py`: `jarvo.jarvo_rdzen.flota`.
* `jarvo/odinstalowanie.py`: `jarvo.jarvo_rdzen.odinstalowanie`.
* `jarvo/wiedza_cli.py`: `jarvo.jarvo_rdzen.wiedza_cli`.

## Logika panelu
* `hq/plugin/budzenia.py`: `jarvo.jarvo_rdzen.hq_budzenia`.
* `hq/plugin/czytnik_omp.py`: `jarvo.jarvo_rdzen.hq_czytnik_omp`.
* `hq/plugin/karty.py`: `jarvo.jarvo_rdzen.hq_karty`.
* `hq/plugin/omp_sesje.py`: `jarvo.jarvo_rdzen.hq_omp_sesje`.
* `hq/plugin/podagenci_omp.py`: `jarvo.jarvo_rdzen.hq_podagenci_omp`.
* `hq/plugin/podpowiedzi.py`: `jarvo.jarvo_rdzen.hq_podpowiedzi`.
* `hq/plugin/prace.py`: `jarvo.jarvo_rdzen.hq_prace`.
* `hq/plugin/rozmowcy.py`: `jarvo.jarvo_rdzen.hq_rozmowcy`.
* `hq/plugin/sciezki.py`: `jarvo.jarvo_rdzen.hq_sciezki`.
* `hq/plugin/wzmianki.py`: `jarvo.jarvo_rdzen.hq_wzmianki`.
* `hq/plugin/agenci.py`: `jarvo.jarvo_rdzen.hq_agenci`.
* `hq/plugin/hq_core.py`: `jarvo.jarvo_rdzen.hq_hq_core`.
* `hq/plugin/kontekst.py`: `jarvo.jarvo_rdzen.hq_kontekst`.
* `hq/plugin/rozmowy.py`: `jarvo.jarvo_rdzen.hq_rozmowy`.
* `hq/plugin/scalanie.py`: `jarvo.jarvo_rdzen.hq_scalanie`.

* Komputer używa bezpośrednio `komputer_cdp`, `komputer_kanal`, `komputer_sciezki` i `infra_zasady` z rdzenia. `cargo build --release -p jarvo-komputer` buduje program bez Pythona. Do prób pytest zbuduj dodatkowo `cargo build -p jarvo-komputer --features proby` i ustaw `JARVO_KOMPUTER_PROBY` na pełną ścieżkę programu z `target/debug`. Wydanie nie zawiera styków testowych.
* `wiedza/plugin/flota_teraz.py`: `jarvo.jarvo_rdzen.wiedza_flota_teraz`.
* `wiedza/plugin/ksiega_bledow.py`: `jarvo.jarvo_rdzen.wiedza_ksiega_bledow`.
* `wiedza/plugin/linki.py`: `jarvo.jarvo_rdzen.wiedza_linki`.
* `wiedza/plugin/styl.py`: `jarvo.jarvo_rdzen.wiedza_styl`.
