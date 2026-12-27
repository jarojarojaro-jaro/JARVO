# Instalator: jedno polecenie na Linuksie, macOS i Windowsie

Cel: użytkownik wkleja **jedno polecenie** do terminala, a po kilku minutach ma działającą flotę
i otwarty dashboard. Bez ręcznego instalowania Dockera, bez czytania dokumentacji. Ten dokument
opisuje, co już działa, czego brakuje na każdym systemie, jak to zbudować i ile to kosztuje pracy.

Stan: plan z 2026-09-30; **etap 1 (Linux) zbudowany i przetestowany 2026-09-30** (§4a), **etap 2 (obraz w GHCR)
i etap 3 (macOS) zbudowane 2026-10-09** (§4b; macOS czeka na próbę na prawdziwym Macu), **etap 4 (Windows)
zbudowany 2026-10-09** (§4c; czeka na próbę na prawdziwym Windowsie), etap 5 w toku.

**Od 2026-10-25 (etap E13): domyślna jest instalacja natywna** bez Dockera i bez WSL na trzech systemach (plan,
mapa kontener → natywnie i decyzje: [NATYWNIE.md](NATYWNIE.md)). To samo polecenie testuje CI na czystych maszynach
(`.github/workflows/natywnie.yml`: Windows x64 i arm64, macOS arm64, Linux x64 i arm64):

```
Windows        irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex
macOS, Linux   curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.sh | bash
```

Krótszy adres po wgraniu strony: `curl -fsSL https://jarvo.pl/install.sh | bash` i `irm https://jarvo.pl/install.ps1 | iex`
(`site/.htaccess` przekierowuje na ten sam bootstrap z gałęzi `main`).

- Bez Dockera, WSL, admina i sudo. Bootstrap (`jarvo/bootstrap/install.ps1`, `install.sh`) pobiera uv i Pythona 3.13
  z sumami wpisanymi w skrypt oraz kod Jarva z GitHuba, potem woła `jarvo instaluj` (kroki: [NATYWNIE.md](NATYWNIE.md)
  c3; lista składa się z manifestu dla danej platformy). macOS tylko na Apple Silicon, od macOS 15.
- Zmienne (opcjonalne): `JARVO_ROOT` (katalog instalacji, np. inny dysk; względny i z `~` zamieniany na pełną ścieżkę),
  `JARVO_REF` (gałąź, tag albo pełny SHA; domyślnie gałąź `stabilna`), `JARVO_TOKEN` (klucz do prywatnej kopii repo: tylko w nagłówku do
  api.github.com, instalator w Pythonie go nie dostaje), `JARVO_YES=1` (zgoda na przeniesienie danych starej
  instalacji bez pytań),
  `JARVO_NO_AUTOSTART=1`, `JARVO_WEB_LOKALNIE=1` (front panelu od nowa), `JARVO_BEZ_PATH=1` (polecenie `jarvo` tylko
  w `<root>/bin`), `JARVO_LEKKA=1` (lekka instalacja: sam rdzeń, niżej „Lekka instalacja”), `JARVO_DODATKI` (dodatki
  lekkiej instalacji od razu, np. `ocr,lektor`), `JARVO_DRY_RUN=1` (sam plan; w install.ps1 razem z `JARVO_FAKE_ARCH`),
  `JARVO_EKRAN=0` (bez żywego ekranu).
- Na terminalu widać robota, jedną żywą linię (etap, procent, czas do końca) i gotowe etapy, a na końcu adres panelu,
  który otwiera się sam, gdy jest przeglądarka. Po błędzie: co się stało, jedno polecenie i ścieżka logu. Szczegóły są
  w `instalacja.log` (`jarvo update`: `aktualizacja.log`) w katalogu logów. Potok, plik, CI, `TERM=dumb` i `NO_COLOR`
  dostają zwykły tekst linia po linii ([NATYWNIE.md](NATYWNIE.md), wiersz L03a).
- Programy przypięte w manifeście (`vendor/natywne.yaml`) instalator pobiera sam, z sumą sha256: uv, Python, Node.js,
  git (Windows), ffmpeg, przeglądarki, lektory, OCR, model wektorów skarbca wiedzy i inne. Na macOS i Linuksie
  potrzebny jest systemowy git (bez niego krok kończy się radą: `xcode-select --install` albo menedżer pakietów).
  Od 2026-11-08 instalacja pobiera o ok. 138 MB więcej: model `e5-small` (multilingual-e5-small int8, 135 MB,
  `<dane>/jarvo/models/e5-small`) i koło tokenizers w venvie narzędzi (ok. 3 MB). Z nich nadzorca uruchamia usługę
  `wektory` (jeden ciepły model na instalację, ok. 0,5 GB RAM), z której przypomnienia skarbca szukają po znaczeniu
  ([WIEDZA.md](WIEDZA.md) §7); bez niej przypomnienia działają po słowach jak wcześniej.
- Polecenia: `jarvo` (rozmowa w terminalu, jak `jarvo chat`), `jarvo panel` (w sieci Tailscale: `jarvo panel siec
  on|off|status|wyloguj` i `jarvo panel klucz`, [HQ.md §2g](HQ.md#2g-panel-w-sieci-tailscale)), `jarvo status`, `jarvo doctor`, `jarvo up`,
  `jarvo down` (serwis stoi do `jarvo up`), `jarvo logs`, `jarvo autostart on|off|status`, `jarvo chat` (profil `jarvo`,
  `--profil`, `--tryb pytaj|projekt|pelny`), `jarvo wiedza`, `jarvo rutyny`, `jarvo komputer`
  (Komputer Jarva), `jarvo android`, `jarvo telefon`
  (`on --phoneuse KATALOG`, `off`, `status`: telefon przez serwer MCP PHONEUSE dla Jarva, wszystkie narzędzia;
  docs/MOBILE.md), `jarvo version`, `jarvo help` oraz:
  - `jarvo update` (`--sprawdz`, `--ref REF`, `--json`): nowa wersja obok starej w `<program>/app/<sha12>`, instalator
    nowej wersji, `jarvo doctor`, powrót przy błędzie; nie używa HOST_VERSION (zawsze instalator nowej wersji);
    w `<program>/hermes` sprząta tylko starsze wersje kodu i ich pozostałości. Katalogi `installs` (środowiska
    i stan menedżera Hermesa), `cache` oraz `logs` zostają także przy aktualizacji zatrzymanego Jarva;
    na Windows `jarvo.cmd` przekazuje kod zakończenia aktualizacji także przy powrocie do wersji Python;
    flota widzi wersję przez stałe ścieżki `<program>/app/current` i `<program>/venvs/narzedzia` (dowiązanie, na
    Windows junction), przełączane razem z current.json i cofane przy powrocie, więc prompty i skille się nie zmieniają;
    zmienne JARVO_UPDATE_TIMEOUT (3600 s), JARVO_UPDATE_ROZGRZEWKA (120 s), JARVO_UPDATE_CHECK (3600 s, pomocnik);
  - `jarvo uninstall` (`--all` z danymi po pytaniu, `--yes` bez pytań, `--json`; bez `--all` dane zostają).
- Linux: polecenie `jarvo` działa w nowym terminalu dopiero po ponownym zalogowaniu (terminal w GNOME i KDE nie czyta
  `~/.profile`). Windows: Windows Terminal daje nowym kartom zmienne z chwili swojego startu, więc po instalacji
  zamknij wszystkie jego okna albo w otwartym oknie PowerShella wpisz
  `$env:Path = [Environment]::GetEnvironmentVariable('Path','User') + ';' + [Environment]::GetEnvironmentVariable('Path','Machine')`
  (podpowiada to też `jarvo doctor`); pełna ścieżka `<korzeń>\bin\jarvo.cmd` działa zawsze.

## Lekka instalacja (małe komputery, np. Raspberry Pi)

Pełna instalacja natywna zajmuje na Linuksie kilka GB, choć większość to części dla wideo, OCR, SEO i lektora. Lekka
instalacja (`JARVO_LEKKA=1`, od 2026-11-29) stawia tylko rdzeń, a resztę doinstaluje później jedno polecenie bez
ponownej instalacji. Wybór (profil i dodatki) zostaje w `<stan>/ustawienia.json`, więc ponowne wklejenie polecenia
instalacji i `jarvo update` go trzymają.

Instalacja (Debian 13 trixie arm64 na Raspberry Pi 4B; najpierw systemowy git, bo instalator go nie pobiera na Linuksie):

```
sudo apt install -y git curl
curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.sh | JARVO_LEKKA=1 bash
```

Zmienna stoi przed `bash`, nie przed `curl` (inaczej dostaje ją tylko curl). Dodatki od razu przy instalacji:
`… | JARVO_LEKKA=1 JARVO_DODATKI=ocr,lektor bash`. Plan bez pobierania: `… | JARVO_LEKKA=1 JARVO_DRY_RUN=1 bash`
(bootstrap pokazuje wtedy wiersz o lekkiej instalacji i polecenie instalatora; listę kroków instalator wypisuje przy
prawdziwym przebiegu, a `jarvo doctor` przed instalacją liczy miejsce dla wybranego profilu).

- **Rdzeń:** Hermes z venvem (brama, kanban, panel HQ, skarbiec wiedzy), Python 3.13 (polecenie `jarvo`,
  nadzorca), uv, git z systemu, Node.js (budowa frontu panelu), ripgrep i jq. Przeglądanie stron przez agentów
  (`browser_exec`) działa na Google Chrome z systemu (`rust/jarvo-logika-instalacji/src/chrome.rs`). Flota buduje się z wszystkimi agentami i wszystkimi ich skillami (Jarvo dla każdego to cała
  flota bez dodatków właściciela); dodatki dokładają tylko programy, venvy i modele. Mechanizm `zrodla_skilli`
  (`jarvo skrypt build --bez-zrodla`) zostaje, ale żaden dodatek dziś go nie używa.
- **W obu profilach od 2026-11-29:** źródła skilli floty w `~/.cache/jarvo/build` to rzadkie klony jednego commitu (tylko
  katalogi skilli z locka i licencje: 85 MB zamiast 1,4 GB, lekka 37 MB), klony spoza locka build usuwa; checkout
  Hermesa nie ma `.git`, `website` i `tests` (commit w `.hermes_build_sha`, jak w obrazie Hermesa; 0,58 GB zamiast
  0,9 GB); `jarvo update` usuwa stare `program/node-floty/<lock>` poza bieżącym i poprzednim.
- **Skarbiec wiedzy bez wektorów:** model e5-small działa tylko w venvie narzędzi (onnxruntime, tokenizers, ok. 0,8 GB),
  a wyszukiwanie skarbca bez usługi wektorów samo przechodzi na szukanie po słowach (SQLite FTS5, `wiedza.szukaj`), więc
  e5-small jest w dodatku `narzedzia`, nie w rdzeniu; `jarvo doctor` pokazuje to jako informację.
- **Dodatki** (sekcja `lekka` w `vendor/natywne.yaml`; każdy wpis `kiedy: instalacja` jest w rdzeniu albo w dodatku,
  pilnuje tego `jarvo skrypt natywne`): `jarvo dodatki` pokazuje listę z miejscem na dysku, `jarvo dodatki ocr lektor`
  doinstalowuje wybrane, `jarvo dodatki --wszystkie` wszystkie (także te, które dojdą w nowszych wersjach). Polecenie
  uruchamia instalator aktywnej wersji z opcjami tej instalacji (jak `jarvo update`): gotowe części zostają, nowe
  pobierają się z sumą, programy floty, środowisko procesów i flota dostają nowe narzędzia, serwis startuje od nowa.
  Miejsce poniżej to szacunek z manifestu dla linux-arm64 na pustym dysku (wspólne części liczone w każdym dodatku):

| Dodatek | Co daje | Części | Na dysku |
|---|---|---|---|
| `narzedzia` | wektory skarbca (szukanie po znaczeniu), rozpoznawanie mowy jarvo-stt (model Parakeet 0,67 GB pobiera się przy pierwszym użyciu), trafilatura i yt-dlp (Jarvo, Sherlock), mniejsze PDF i zdjęcia HEIC | Python 3.12, venv `narzedzia`, model `e5-small`, na Windows arm64 też `onnxruntime-windows-arm64` (19 MB) | ok. 1,0 GB |
| `lektor` | lektor jarvo-tts bez sieci (HQ, Wideograf, odpowiedzi głosowe) | Python 3.12, venv `narzedzia`, modele `matcha-pl`, `paradee` | ok. 1,2 GB |
| `ocr` | skill odczyt-ekranu (każdy agent), tekst z PDF w `jarvo skrypt konwertuj` | Python 3.12, venv `ocr`, modele `indra-ocr`, `tessdata-fast`, pixi i Tesseract | ok. 0,69 GB |
| `seo` | skrypty skilli SEO Weba (claude-seo) | Python 3.12, venv `claude-seo` | ok. 0,82 GB |
| `dokumenty` | pandoc, qpdf, exiftool (konwersje dokumentów, PDF, metadane: Jarvo, Sherlock, Konwerter HQ) | narzędzia `pandoc`, `qpdf`, `exiftool` | ok. 0,15 GB |
| `media` | wideo i render: Wideograf, Studio, edytor HQ, zrzuty i PDF stron Weba, HyperFrames, Lighthouse, inspo-mcp | ffmpeg, ffmpeg-playwright, fonty Inter, DejaVu i Noto, narzędzia npm floty; przeglądarka to Google Chrome z systemu (`rust/jarvo-logika-instalacji/src/chrome.rs`, nie pobieramy go) | ok. 1,3 GB |

**Google Chrome z systemu.** Komputer Jarva, przeglądarka agentów (`browser_exec` Hermesa, `browser.executable_path`)
i cała praca na pikselach (zrzuty, PDF, HyperFrames, Lighthouse, rendery 3D) biorą Google Chrome stable zainstalowany
w systemie (`rust/jarvo-logika-instalacji/src/chrome.rs`); Jarvo go nie pobiera. Gdy go nie ma, instalator na końcu, `jarvo doctor` i `jarvo komputer on` podają jedno zdanie
z poleceniem: Linux `wget -O /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb
&& sudo apt install -y /tmp/chrome.deb` (arm64: `_arm64.deb`), macOS i Windows https://www.google.com/chrome.
Dawne kopie Chrome for Testing (`narzedzia/chrome-headless-shell` 283 MB, `chrome-komputer` 413 MB) usuwa sprzątanie
`jarvo update`.

- **Gdy części brakuje:** `jarvo-stt` i `jarvo-tts` (bin-floty, POSIX na Pythonie 3.13 Jarva), Tesseract w programach
  floty, skille odczyt-ekranu (`jarvo skrypt ocr`) i konwersja-plikow (`jarvo skrypt konwertuj`) oraz pobierz_link Jarva (yt-dlp) kończą się
  komunikatem z poleceniem `jarvo dodatki <nazwa>`. `jarvo status` (wiersz `profil:`) i `jarvo doctor` („profil
  instalacji”, „wektory skarbca”) pokazują profil i brakujące dodatki jako informację, nie błąd.
- **Przejście na pełną:** `jarvo dodatki --wszystkie` albo polecenie instalacji z `JARVO_LEKKA=0`. Przełączenie pełnej
  na lekką niczego nie usuwa: części, które już są w `<stan>/narzedzia.json`, zostają dodatkami i dostają aktualizacje.
- Na Windowsie lekka instalacja nie ma programów floty bez venvu narzędzi (`jarvo-stt`, `jarvo-tts`, `python3`
  w bin-floty); profil był projektowany i sprawdzany dla Linuksa.

### Pomiar: co zajmuje miejsce (pełna instalacja na tym serwerze, linux-x64, 2026-11-29, `du -sh`)

| Część (na dysku) | Rozmiar | Skąd (manifest, krok) | Kto używa | Lekka |
|---|---|---|---|---|
| `program/hermes/<commit>` | 900 MB (.venv 403, .git 238, website, tests i apps 130); nowy checkout bez .git, website i tests: ok. 580 MB | `hermes` (pin), kroki „Hermes” i „Front panelu” | brama, kanban, panel HQ, wszyscy agenci | rdzeń |
| `program/app/<sha>` | 44 MB na wersję (tu 3 wersje: 133 MB) | bootstrap, `jarvo update` | polecenie jarvo, nadzorca, panel Rust (`bin/jarvo-panel`), flota | rdzeń |
| `program/web-dist` | 3 MB | krok „Front panelu” | panel HQ | rdzeń |
| `narzedzia/node` | 230 MB (w tym include 67) | `node` | budowa frontu panelu (npm), narzędzia npm floty, MCP z Node | rdzeń |
| `narzedzia/python313` | 112 MB | `python313` (bootstrap) | menedżer Hermesa, `manimgx`, instalator wersji Python przy powrocie | rdzeń |
| `narzedzia/uv` | 37 MB | `uv` (bootstrap) | instalator (Hermes, venvy) | rdzeń |
| `narzedzia/ripgrep`, `narzedzia/jq` | 6 MB, 2 MB | `ripgrep`, `jq` | search_files Hermesa, skille (Łowca, Mobile, Wideograf), HQ | rdzeń |
| `narzedzia/python312` | 111 MB | `python312` | Python venvów `narzedzia`, `ocr`, `claude-seo` | dodatek |
| `venvs/narzedzia-*` | 814 MB | venv `narzedzia` | jarvo-tts, jarvo-stt, wektory skarbca, trafilatura i yt-dlp (Jarvo, Sherlock), jarvo skrypt konwertuj (pikepdf), Camoufox | `narzedzia`, `lektor` |
| `venvs/claude-seo-*` | 736 MB | venv `claude-seo` | skille SEO Weba | `seo` |
| `venvs/ocr-*` | 302 MB | venv `ocr` | odczyt-ekranu (każdy agent), Konwerter | `ocr` |
| `node-floty/<skrót locka>` | 485 MB na lock (tu 7 locków: 2,8 GB; od 2026-11-29 `jarvo update` zostawia bieżący i poprzedni) | krok „Narzędzia npm floty” (infra/node) | HyperFrames (Wideograf), Lighthouse, axe, html-validate, linkinator (Web), inspo-mcp (MCP Weba), svgo, sharp, favicons (Web, Studio), three (warsztat 3D), playwright-core | `media` |
| `narzedzia/ffmpeg` | 517 MB | `ffmpeg` | Wideograf, edytor HQ, Studio, klatki filmu w OCR | `media` |
| `narzedzia/fonty-inter`, `fonty-dejavu`, `ffmpeg-playwright` | 60, 12, 5 MB | te wpisy | render HTML i wideo, nagrania Playwright | `media` |
| `narzedzia/pandoc`, `exiftool`, `qpdf` | 163, 35, 11 MB | te wpisy | konwersje dokumentów (Jarvo, konwersja-plikow), metadane (Sherlock, HQ), PDF (Konwerter) | `dokumenty` |
| `narzedzia/tesseract`, `narzedzia/pixi` | 160, 70 MB | krok „Tesseract”, `pixi` | zapasowy OCR (odczyt-ekranu, Mobile) | `ocr` |
| `models/matcha-pl`, `paradee` | 268, 9 MB | modele | jarvo-tts (polski i angielski lektor) | `lektor` |
| `models/e5-small` | 130 MB | model | usługa wektorów skarbca | `narzedzia` |
| `models/indra-ocr`, `tessdata-fast` | 37, 19 MB | modele | OCR | `ocr` |
| `models/fonty-noto-emoji`, `fonty-noto-sans` | 11, 2,5 MB | modele | render HTML i napisów | `media` |
| `models/parakeet-tdt-0.6b-v3`, `silero-vad` | 640, 2 MB | `kiedy: przy-uzyciu` | jarvo-stt (pierwsza głosówka) | poza instalacją w obu profilach |
| `narzedzia/camoufox`, `kdenlive`, `inkscape`, `platform-tools` | 1,3 GB, 205, 115, 15 MB | `kiedy: przy-uzyciu` | Studio, zapas antybot, telefon testowy | poza instalacją w obu profilach |
| `program/narzedzia-floty`, `program/python` | 588, 111 MB | instalacje floty w locie (impeccable, venv-mgaudio, Python z uv) | skille w trakcie pracy | poza instalatorem |
| `~/.cache/jarvo/build` | 1,4 GB pełnymi klonami (tu dwie wersje HyperFrames); rzadkie klony 85 MB, lekka 37 MB | krok „Flota” (źródła skilli, 32 repo) | build floty przy każdej aktualizacji | lekka bez źródeł `media` i `seo` |
| `~/.cache/jarvo/npm` | 577 MB | cache npm frontu panelu i npx | budowa frontu, npx | lekka usuwa po instalacji |
| `<root>/build` | 93 MB (lekka 74 MB, zmierzone buildem do katalogu próbnego) | krok „Flota” | profile agentów przed instalacją floty | rdzeń |

**Szacunek lekkiej instalacji na linux-arm64** (szacunek z pomiarów na linux-x64 2026-11-29, nie pomiar na Pi):

| Część | MB | Skąd liczba |
|---|---|---|
| narzędzia rdzenia (Python 3.13 112, Node.js 230, uv 37, ripgrep 6, jq 2) | 387 | `du` pełnej instalacji |
| Hermes bez .git, website i tests (z .venv 403) | 579 | 900 minus 238 (.git), 29 (website) i 54 (tests) z `du` |
| kod Jarva jednej wersji i front panelu | 48 | `du` (44 i 3) |
| `<root>/build` lekkiej floty | 74 | build lekki do katalogu próbnego |
| profile floty w `<dane>` | ok. 150 | stała FLOTA_MB (kopie profili z buildu i wtyczki) |
| źródła skilli (rzadkie, bez `media` i `seo`) | 37 | `du` cache próbnego |
| **razem** | **ok. 1275 (1,28 GB)** | po sprzątaniu (cache uv i npm usunięte) |

Szacunek instalatora z manifestu (`potrzebne_miejsce`, stałe z zapasem, `jarvo doctor` przed instalacją) to dla
lekkiej 3,3 GB po sprzątaniu i 5,5 GB w szczycie instalacji (pełna: 7,2 GB i 11,8 GB). Do tego dochodzą dane, które
rosną w pracy (sesje, skarbiec, logi), a `jarvo update` trzyma obok poprzednią wersję kodu i Hermesa, dopóki jej nie
sprzątnie. Pobranie dla linux-arm64: archiwa narzędzi rdzenia 176 MB z manifestu (pełna 591 MB, do tego koła venvów
469 MB, modele 495 MB, Tesseract i paczki npm floty), Hermes z narzędziami swojego menedżera ok. 1,5 GB, paczki frontu ok. 0,8 GB
i rzadkie klony źródeł skilli ok. 40 MB (szacunek).

---

**Instalacja jest natywna na wszystkich systemach** (Linux, macOS, Windows), bez Dockera i WSL
(`jarvo/bootstrap/install.sh`, `jarvo/bootstrap/install.ps1`). Pliki `install.sh` i `install.ps1` w katalogu
głównym przekierowują do bootstrapu.

## 1. Co jest dziś

| Element | Plik | Co robi |
|---|---|---|
| Instalator Linux/WSL/macOS | [`install.sh`](../install.sh) | zatrzymuje się na starej instalacji z Dockerem; na Linuksie i macOS uruchamia instalację natywną (`jarvo/bootstrap/install.sh`); w WSL podaje polecenie PowerShella dla instalacji natywnej na Windowsie |
| Instalator Windows | [`install.ps1`](../install.ps1) | przekierowanie na `jarvo/bootstrap/install.ps1` (instalacja natywna bez WSL) |
| Polecenie użytkownika | `jarvo` (`rust/jarvo-logika-instalacji/src/cli.rs`) | `up`, `down`, `status`, `logs`, `update`, `chat`, `panel`, `autostart`, `doctor`, `wiedza`, `rutyny`, `komputer`, `android`, `uninstall`, `version`, `help` |
| Instalacja natywna | `jarvo/bootstrap/install.sh`, `jarvo/bootstrap/install.ps1`, `rust/jarvo-logika-instalacji/src/instalator.rs` | instalacja na Linux, macOS i Windows bez Dockera |
| Autostart | `rust/jarvo-logika-instalacji/src/autostart.rs` | Linux: `systemd --user` (`jarvo.service`), macOS: LaunchAgent (`pl.jarvo.nadzorca`), Windows: Harmonogram zadań (`Jarvo-<SID>`) |
| Testy | [`.github/workflows/installer.yml`](../.github/workflows/installer.yml), [`.github/workflows/natywnie.yml`](../.github/workflows/natywnie.yml) | testy składni i próby na sucho `install.sh` oraz testy instalacji natywnej na Linux, macOS i Windows |

Polecenia instalacji natywnej: `curl -fsSL …/install.sh | bash` (Linux, macOS) oraz `irm …/install.ps1 | iex` (Windows).

Zależności floty (narzędzia, Python, venvy, modele, Node) instalator pobiera z manifestu `vendor/natywne.yaml` i
`vendor/natywne.lock.json` z przypiętą wersją i sumą SHA-256. Aktualizacje kodu, zależności i buildu floty wykonuje
`jarvo update`.

Panel działa pod adresem `/jarvo` ([HQ.md §2c](HQ.md#2c-powłoka-jarvo-osadzanie-zasoby)). `jarvo panel` i
`jarvo open` logują kluczem jednorazowym (15 min, jedno użycie, [HQ.md §5](HQ.md#5-motyw-fosfor-wygląd-całego-dashboardu)).
Polecenie `jarvo` działa bezpośrednio w systemie operacyjnym (Linux i macOS: `~/.local/bin/jarvo`, Windows:
`<root>\bin\jarvo.cmd` w PATH użytkownika).

## 2. Jak wygląda „jedna komenda”

Zasada: instalator sam instaluje wszystko, czego brakuje, zatrzymuje się tylko tam, gdzie system
wymaga człowieka (hasło `sudo`, restart Windowsa), i po powrocie **kontynuuje sam**.

```
Linux    curl -fsSL https://jarvo.pl/install.sh | bash
macOS    curl -fsSL https://jarvo.pl/install.sh | bash
Windows  irm https://jarvo.pl/install.ps1 | iex        (PowerShell, jako zwykły użytkownik)
```

(Repo jest publiczne. Dopóki strona nie jest wgrana (`scripts/deploy-site.sh`), działa pełny adres
`https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/install.sh` (i `.ps1`), podany w README.
`jarvo.pl/install.sh` i `jarvo.pl/install.ps1` to przekierowanie w `site/.htaccess` na
`https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/install.sh` (i `.ps1`), więc domena zawsze podaje
najnowszy instalator z `main` bez ponownego wgrywania strony; `curl -L`, `wget` i `irm` idą za przekierowaniem.
Na terminalu z żywym ekranem główny `install.sh` nic nie wypisuje (od razu widać robota), a bez niego mówi jednym zdaniem
w języku komputera, co uruchamia.
Instalator klonuje gałąź `main`, `JARVO_BRANCH=…` wybiera inną; przy prywatnej kopii repo pyta o klucz dostępu.)

### Linux (instalacja natywna)
1. Systemowy `git` musi być zainstalowany (w razie braku instalator podaje polecenie menedżera pakietów).
2. `jarvo/bootstrap/install.sh` pobiera `uv`, Pythona 3.13 i kod Jarva do katalogu instalacji (`$XDG_DATA_HOME/jarvo`
   lub `~/.local/share/jarvo`), potem uruchamia `jarvo instaluj`.
3. Nadzorca `jarvo serwis` uruchamia bramę i panel. Autostart: usługa `systemd --user` (`jarvo.service`,
   `jarvo autostart on|off|status`).

### macOS i Windows
Ten sam przebieg co na Linuksie, bez hasła administratora: macOS bierze `jarvo/bootstrap/install.sh` i zakłada LaunchAgent
(`pl.jarvo.nadzorca`), Windows bierze `jarvo/bootstrap/install.ps1` i zakłada zadanie w Harmonogramie (`Jarvo-<SID>`).

### Wspólne (każdy system)
- **Tryb bez pytań:** `JARVO_PROVIDER=openrouter JARVO_KEY=… JARVO_YES=1` dla skryptów i testów;
  domyślnie pytania jak dziś (dostawca modeli, klucz), czytane z `/dev/tty`, nie z potoku `curl | bash`.
- **Prywatna nakładka** (agenci biznesowi, [FLEET.md](FLEET.md#agenci-biznesowi)): `<root>/nakladka`, gdy istnieje
  (Linux `~/.local/share/jarvo/nakladka`, macOS `~/.jarvo/nakladka`, Windows `%LOCALAPPDATA%\Jarvo\nakladka`), albo
  katalog z `JARVO_NAKLADKA`; instalacja i `jarvo update` robią najpierw `git pull --ff-only` nakładki (błąd tylko w logu),
  `BUILD.json` ma pole `nakladka`, a `jarvo status` linię `nakładka: <ścieżka> <commit>` albo `nakładka: brak`.
- **Idempotencja:** ponowne wklejenie tego samego polecenia = aktualizacja, nigdy druga instalacja.
- **Moduł natywny `jarvo_rdzen`** (część Jarva w Ruście, [rust/README.md](../rust/README.md)): pakiet `jarvo` bez
  niego się nie importuje, a archiwum kodu z GitHuba go nie ma. `python scripts/rdzen.py zapewnij` kładzie go w
  `<app>/jarvo/` z wydania GitHuba `rdzen-<skrót12>` (skrót treści `rust/`) po sprawdzeniu sumy z `SUMY.txt`;
  bootstrap wywołuje to polecenie przed instalacją. Na komputerze z Rustem moduł może też powstać lokalnie.
- **Program `jarvo`**: jednoplikowy instalator zawiera zasoby floty, moduł wtyczek Hermesa i serwer panelu
  `jarvo-panel`. Po `instaluj` polecenie i nadzorca używają binarek z katalogu wersji; nadzorca uruchamia
  `jarvo-panel` na porcie panelu, a dashboard Hermesa trzyma za nim na prywatnym porcie. Do działania polecenia
  nie potrzeba Pythona w PATH. `doctor` podaje wersję SQLite programu i oddzielnie sprawdza interpreter oraz
  SQLite środowiska Hermesa. Przy przejściu przez `jarvo update` starsza instalacja uruchamia `jarvo/start.py`
  nowej wersji. Pobranie binarek wymaga wydania `rdzen-<skrót12>` i zgodnych sum. Przy błędzie pobierania
  dotychczasowa wersja pozostaje aktywna. Powrót: `jarvo update --ref <pełny SHA poprzedniej wersji>`.

## 3. Protokół testu ręcznego (macOS, Windows)

Na świeżym koncie użytkownika (albo maszynie wirtualnej):
1. Wklej polecenie ze strony. Zapisz, czy pojawiły się pytania lub błędy.
2. Po zakończeniu: panel otwarty sam? Logowanie działa? Czat z Jarvem odpowiada (z kluczem)?
3. Restart komputera → flota wstaje sama (`jarvo status`)?
4. Wklej polecenie drugi raz → aktualizacja bez pytań, dane i klucze zachowane?
5. `jarvo uninstall` → brak programu i autostartu (dane zostają do użycia `--all`).
6. Logi usługi (`jarvo logs`) dołącz do zgłoszenia.

## 4. Pliki

| Plik | Rola | Stan |
|---|---|---|
| `install.sh` | ochrona przed nadpisaniem starej instalacji z Dockerem, przekazanie Linuksa i macOS do `jarvo/bootstrap/install.sh`, komunikat PowerShella w WSL | ✅ |
| `install.ps1` | przekierowanie na `jarvo/bootstrap/install.ps1` (instalacja natywna) | ✅ |
| `jarvo/bootstrap/install.sh`, `jarvo/bootstrap/install.ps1` | pobranie kodu i uruchomienie `rust/jarvo-logika-instalacji/src/instalator.rs` | ✅ |
| `rust/jarvo-logika-instalacji/src/cli.rs`, `rust/jarvo-logika-instalacji/src/instalator.rs`, `rust/jarvo-logika-instalacji/src/autostart.rs` | polecenie użytkownika `jarvo`, kroki instalacji, autostart (`systemd --user`, LaunchAgent, Harmonogram zadań) | ✅ |
| `.github/workflows/installer.yml` | próba `install.sh` w bashu 3.2 na macOS (Linuksa sprawdza `tests/test_natywne_cli.py`) | ✅ |
| `.github/workflows/natywnie.yml` | instalacja natywna i testy na pięciu systemach | ✅ |
