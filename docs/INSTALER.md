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
  instalacji bez pytań), `JARVO_MIGRACJA=nie` (bez propozycji przeniesienia: próby obok starej floty),
  `JARVO_NO_AUTOSTART=1`, `JARVO_WEB_LOKALNIE=1` (front panelu od nowa), `JARVO_BEZ_PATH=1` (polecenie `jarvo` tylko
  w `<root>/bin`), `JARVO_LEKKA=1` (lekka instalacja: sam rdzeń, niżej „Lekka instalacja”), `JARVO_DODATKI` (dodatki
  lekkiej instalacji od razu, np. `ocr,lektor`), `JARVO_DRY_RUN=1` (sam plan; w install.ps1 razem z `JARVO_FAKE_ARCH`).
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
  `--profil`, `--tryb pytaj|projekt|pelny`), `jarvo wiedza`, `jarvo rutyny`, `jarvo telegram`, `jarvo komputer`
  (Komputer Jarva; `jarvo komputer rece` = ręce na Twoim ekranie, domyślnie wyłączone), `jarvo android`, `jarvo telefon`
  (`on --phoneuse KATALOG`, `off`, `status`: telefon przez serwer MCP PHONEUSE dla Jarva, wszystkie narzędzia;
  docs/MOBILE.md), `jarvo version`, `jarvo help` oraz:
  - `jarvo update` (`--sprawdz`, `--ref REF`, `--json`): nowa wersja obok starej w `<program>/app/<sha12>`, instalator
    nowej wersji, `jarvo doctor`, powrót przy błędzie; nie używa HOST_VERSION (zawsze instalator nowej wersji);
    flota widzi wersję przez stałe ścieżki `<program>/app/current` i `<program>/venvs/narzedzia` (dowiązanie, na
    Windows junction), przełączane razem z current.json i cofane przy powrocie, więc prompty i skille się nie zmieniają;
    zmienne JARVO_UPDATE_TIMEOUT (3600 s), JARVO_UPDATE_ROZGRZEWKA (120 s), JARVO_UPDATE_CHECK (3600 s, pomocnik);
  - `jarvo uninstall` (`--all` z danymi i z kopią migracji `<root>/migracja` po pytaniu, `--yes` bez pytań, `--json`; bez `--all` dane i kopia migracji zostają);
  - `jarvo migruj`: przeniesienie danych ze starej instalacji z Dockerem i WSL (docs/NATYWNIE.md, sekcja f).
- Linux: polecenie `jarvo` działa w nowym terminalu dopiero po ponownym zalogowaniu (terminal w GNOME i KDE nie czyta
  `~/.profile`). Windows: Windows Terminal daje nowym kartom zmienne z chwili swojego startu, więc po instalacji
  zamknij wszystkie jego okna albo w otwartym oknie PowerShella wpisz
  `$env:Path = [Environment]::GetEnvironmentVariable('Path','User') + ';' + [Environment]::GetEnvironmentVariable('Path','Machine')`
  (podpowiada to też `jarvo doctor`); pełna ścieżka `<korzeń>in\jarvo.cmd` działa zawsze.
- **Stara instalacja z Dockerem albo WSL** (jarvo/migracja.py `wykryj`, tylko odczyt, bez startu WSL i Dockera): to samo
  polecenie instaluje wersję natywną bez startu, autostartu i polecenia `jarvo`, potem przenosi dane (`jarvo migruj
  --bez-startu`: rozbrojenie starej floty, kopia z sumą, próba bez sekretów, import, flota; pytanie o zgodę przed każdą
  zmianą, `JARVO_YES=1` = zgoda), a dopiero wtedy zapisuje polecenie `jarvo`, autostart i uruchamia serwis. Nigdy dwie
  floty naraz (jeden token Telegrama to jedna brama). Bez zgody instalator kończy się kodem 3: stara flota pracuje dalej,
  wersja natywna stoi, a ponowne polecenie instalacji rusza przeniesienie od pierwszego niezrobionego etapu. Na Windowsie
  stara instalacja zajmuje `%LOCALAPPDATA%\Jarvo` (dysk WSL w `wsl\`), więc bootstrap stawia natywną obok, w
  `%LOCALAPPDATA%\Jarvo-natywnie` (uprawnienia starego katalogu bez zmian), a migracja podmienia stare `jarvo.cmd` na
  polecenie tej instalacji. Po zakończonej migracji (`<stan>/migracja.json`) stara instalacja niczego już nie blokuje;
  usuwa ją dopiero `jarvo migruj --sprzatanie` po okresie przejściowym.
- Stara droga z Dockerem (sekcje niżej: `install.sh`, `install.ps1`, `bin/jarvo` w katalogu głównym repo) zostaje do
  usunięcia w następnym kroku etapu E13; serwer (VPS) dalej działa na obrazie (RUNBOOK.md).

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

- **Rdzeń:** Hermes z venvem (brama, Telegram, kanban, panel HQ, skarbiec wiedzy), Python 3.13 (polecenie `jarvo`,
  nadzorca), uv, git z systemu, Node.js (budowa frontu panelu), ripgrep i jq. Przeglądanie stron przez agentów
  (`browser_exec`) działa na Google Chrome z systemu (`jarvo/chrome.py`). Flota buduje się z wszystkimi agentami i wszystkimi ich skillami (Jarvo dla każdego to cała
  flota bez dodatków właściciela); dodatki dokładają tylko programy, venvy i modele. Mechanizm `zrodla_skilli`
  (`build.py --bez-zrodla`) zostaje, ale żaden dodatek dziś go nie używa.
- **W obu profilach od 2026-11-29:** źródła skilli floty w `~/.cache/jarvo/build` to rzadkie klony jednego commitu (tylko
  katalogi skilli z locka i licencje: 85 MB zamiast 1,4 GB, lekka 37 MB), klony spoza locka build usuwa; checkout
  Hermesa nie ma `.git`, `website` i `tests` (commit w `.hermes_build_sha`, jak w obrazie Hermesa; 0,58 GB zamiast
  0,9 GB); `jarvo update` usuwa stare `program/node-floty/<lock>` poza bieżącym i poprzednim.
- **Skarbiec wiedzy bez wektorów:** model e5-small działa tylko w venvie narzędzi (onnxruntime, tokenizers, ok. 0,8 GB),
  a wyszukiwanie skarbca bez usługi wektorów samo przechodzi na szukanie po słowach (SQLite FTS5, `wiedza.szukaj`), więc
  e5-small jest w dodatku `narzedzia`, nie w rdzeniu; `jarvo doctor` pokazuje to jako informację.
- **Dodatki** (sekcja `lekka` w `vendor/natywne.yaml`; każdy wpis `kiedy: instalacja` jest w rdzeniu albo w dodatku,
  pilnuje tego `scripts/natywne.py`): `jarvo dodatki` pokazuje listę z miejscem na dysku, `jarvo dodatki ocr lektor`
  doinstalowuje wybrane, `jarvo dodatki --wszystkie` wszystkie (także te, które dojdą w nowszych wersjach). Polecenie
  uruchamia instalator aktywnej wersji z opcjami tej instalacji (jak `jarvo update`): gotowe części zostają, nowe
  pobierają się z sumą, programy floty, środowisko procesów i flota dostają nowe narzędzia, serwis startuje od nowa.
  Miejsce poniżej to szacunek z manifestu dla linux-arm64 na pustym dysku (wspólne części liczone w każdym dodatku):

| Dodatek | Co daje | Części | Na dysku |
|---|---|---|---|
| `narzedzia` | wektory skarbca (szukanie po znaczeniu), rozpoznawanie mowy jarvo-stt (głosówki Telegrama; model Parakeet 0,67 GB pobiera się przy pierwszym użyciu), trafilatura i yt-dlp (Jarvo, Sherlock), mniejsze PDF i zdjęcia HEIC | Python 3.12, venv `narzedzia`, model `e5-small` | ok. 1,0 GB |
| `lektor` | lektor jarvo-tts bez sieci (HQ, Wideograf, odpowiedzi głosowe) | Python 3.12, venv `narzedzia`, modele `matcha-pl`, `paradee` | ok. 1,2 GB |
| `ocr` | skill odczyt-ekranu (każdy agent), Konwerter (strony PDF) | Python 3.12, venv `ocr`, modele `indra-ocr`, `tessdata-fast`, pixi i Tesseract | ok. 0,69 GB |
| `seo` | skrypty skilli SEO Weba (claude-seo) | Python 3.12, venv `claude-seo` | ok. 0,82 GB |
| `dokumenty` | pandoc, qpdf, exiftool (konwersje dokumentów, PDF, metadane: Jarvo, Sherlock, Konwerter HQ) | narzędzia `pandoc`, `qpdf`, `exiftool` | ok. 0,15 GB |
| `media` | wideo i render: Wideograf, Studio, edytor HQ, zrzuty i PDF stron Weba, HyperFrames, Lighthouse, inspo-mcp | ffmpeg, ffmpeg-playwright, fonty Inter, DejaVu i Noto, narzędzia npm floty; przeglądarka to Google Chrome z systemu (`jarvo/chrome.py`, nie pobieramy go) | ok. 1,3 GB |

**Google Chrome z systemu.** Komputer Jarva, przeglądarka agentów (`browser_exec` Hermesa, `browser.executable_path`)
i cała praca na pikselach (zrzuty, PDF, HyperFrames, Lighthouse, rendery 3D) biorą Google Chrome stable zainstalowany
w systemie (`jarvo/chrome.py`); Jarvo go nie pobiera. Gdy go nie ma, instalator na końcu, `jarvo doctor` i `jarvo komputer on` podają jedno zdanie
z poleceniem: Linux `wget -O /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb
&& sudo apt install -y /tmp/chrome.deb` (arm64: `_arm64.deb`), macOS i Windows https://www.google.com/chrome.
Dawne kopie Chrome for Testing (`narzedzia/chrome-headless-shell` 283 MB, `chrome-komputer` 413 MB) usuwa sprzątanie
`jarvo update`.

- **Gdy części brakuje:** `jarvo-stt` i `jarvo-tts` (bin-floty, POSIX na Pythonie 3.13 Jarva), Tesseract w programach
  floty, skille odczyt-ekranu (`ocr.py`) i konwersja-plikow (`konwertuj.py`) oraz pobierz_link Jarva (yt-dlp) kończą się
  komunikatem z poleceniem `jarvo dodatki <nazwa>`. `jarvo status` (wiersz `profil:`) i `jarvo doctor` („profil
  instalacji”, „wektory skarbca”) pokazują profil i brakujące dodatki jako informację, nie błąd.
- **Przejście na pełną:** `jarvo dodatki --wszystkie` albo polecenie instalacji z `JARVO_LEKKA=0`. Przełączenie pełnej
  na lekką niczego nie usuwa: części, które już są w `<stan>/narzedzia.json`, zostają dodatkami i dostają aktualizacje.
- Na Windowsie lekka instalacja nie ma programów floty bez venvu narzędzi (`jarvo-stt`, `jarvo-tts`, `python3`
  w bin-floty); profil był projektowany i sprawdzany dla Linuksa.

### Pomiar: co zajmuje miejsce (pełna instalacja na tym serwerze, linux-x64, 2026-11-29, `du -sh`)

| Część (na dysku) | Rozmiar | Skąd (manifest, krok) | Kto używa | Lekka |
|---|---|---|---|---|
| `program/hermes/<commit>` | 900 MB (.venv 403, .git 238, website, tests i apps 130); nowy checkout bez .git, website i tests: ok. 580 MB | `hermes` (pin), kroki „Hermes” i „Front panelu” | brama, Telegram, kanban, panel HQ, wszyscy agenci | rdzeń |
| `program/app/<sha>` | 44 MB na wersję (tu 3 wersje: 133 MB) | bootstrap, `jarvo update` | polecenie jarvo, nadzorca, flota | rdzeń |
| `program/web-dist` | 3 MB | krok „Front panelu” | panel HQ | rdzeń |
| `narzedzia/node` | 230 MB (w tym include 67) | `node` | budowa frontu panelu (npm), narzędzia npm floty, MCP z Node | rdzeń |
| `narzedzia/python313` | 112 MB | `python313` (bootstrap) | polecenie jarvo, nadzorca, Hermes (.venv), `manimgx` | rdzeń |
| `narzedzia/uv` | 37 MB | `uv` (bootstrap) | instalator (Hermes, venvy) | rdzeń |
| `narzedzia/ripgrep`, `narzedzia/jq` | 6 MB, 2 MB | `ripgrep`, `jq` | search_files Hermesa, skille (Łowca, Mobile, Wideograf), HQ | rdzeń |
| `narzedzia/python312` | 111 MB | `python312` | Python venvów `narzedzia`, `ocr`, `claude-seo` | dodatek |
| `venvs/narzedzia-*` | 814 MB | venv `narzedzia` | jarvo-tts, jarvo-stt, wektory skarbca, trafilatura i yt-dlp (Jarvo, Sherlock), konwertuj.py (pikepdf), Camoufox | `narzedzia`, `lektor` |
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

**Sekcje 1–8 to historia drogi z Dockerem i WSL** (instalator z katalogu głównego repo, do etapu E13). Na Windowsie
`install.ps1` z katalogu głównego tylko przekierowuje już na `jarvo/bootstrap/install.ps1` (stare linki dają wersję
natywną); `install.sh` i `bin/jarvo` służą jeszcze serwerowi (VPS, [RUNBOOK.md](RUNBOOK.md)) i starym instalacjom.

## 1. Co jest dziś

| Element | Plik | Co robi |
|---|---|---|
| Instalator Linux/WSL/macOS | [`install.sh`](../install.sh) | **Od etapu E13** na macOS uruchamia instalację natywną (`jarvo/bootstrap/install.sh`, stara z Dockerem przenoszona za zgodą), w WSL kończy się poleceniem PowerShella (instalacja natywna na Windowsie); gałęzie Homebrew, Colima i `jarvo.cmd` usunięte. Dawniej: Linux i WSL: sprawdza sprzęt, doinstalowuje `git curl python3 openssl` i Docker Engine, grupa `docker`, klon do `~/jarvo`, polecenie `jarvo`, `jarvo up`, autostart pomocnika, dashboard w przeglądarce; ponowne wklejenie = aktualizacja. macOS (12+): Homebrew (z narzędziami Xcode), `bash git python openssl@3`, Docker w Colimie (działający Docker Desktop/OrbStack zostaje), dane w wolumenach, LaunchAgent. Prywatne repo: klucz dostępu (`JARVO_TOKEN` albo pytanie tylko wtedy, gdy GitHub odmówi dostępu; chwilowy błąd gita, np. równoległy `git fetch` pomocnika aktualizacji starej instalacji, instalator ponawia do 3 razy bez pytania), zapisany tylko w `.git/config` repo (0600). `sudo` dopiero wtedy, gdy coś naprawdę go wymaga |
| Instalator Windows | [`install.ps1`](../install.ps1) | od etapu E13 przekierowanie na `jarvo/bootstrap/install.ps1` (instalacja natywna bez WSL); dawniej: WSL2, własna dystrybucja `Jarvo` i Docker Engine w niej |
| Polecenie użytkownika | [`bin/jarvo`](../bin/jarvo) | `up`, `down`, `status`, `logs`, `update` (`git pull` + ten sam `install.sh`, więc nowe wymagania hosta też dochodzą), `chat`, `open`, `haslo` (login i hasło do HQ: tylko na ekran, nie do `install.log`), `pliki` (macOS: `docker cp` z wolumenu do `~/Jarvo`), `autostart on\|off\|status`, `android on\|off\|status` (telefon testowy Twórcy aplikacji, [MOBILE.md](MOBILE.md) §5), `komputer on\|off\|status\|pauza\|wznow\|dziennik\|wyczysc\|odswiez` (Komputer Jarva, [KOMPUTER.md](KOMPUTER.md)), `uninstall [--yes] [--all]`, `version`; sam sięga po grupę `docker` przez `sg`, gdy sesja jeszcze jej nie ma |
| Postawienie floty | [`scripts/local-up.sh`](../scripts/local-up.sh) | pyta o dostawcę modeli i klucz (albo bierze z `JARVO_PROVIDER`/`JARVO_KEY`/`JARVO_YES=1`), tworzy `~/jarvo-local` (`compose/`, `secrets/`, `build/`, `data/`), buduje obraz (albo `JARVO_NO_BUILD=1`), woła `deploy.sh`, startuje pomocnika aktualizacji; `--prepare` tylko przygotowuje katalog |
| Autostart | [`infra/autostart/jarvo-updater.service`](../infra/autostart/jarvo-updater.service), [`infra/autostart/pl.jarvo.updater.plist`](../infra/autostart/pl.jarvo.updater.plist) | Linux: usługa `systemd --user` pomocnika aktualizacji (`jarvo autostart on` renderuje i włącza linger). macOS: LaunchAgent `pl.jarvo.updater` uruchamia przy logowaniu `jarvo updater`, który najpierw stawia Dockera (`colima start` albo Docker Desktop). Kontenery wstają same (`restart: unless-stopped`) |
| Wdrożenie | [`scripts/deploy.sh`](../scripts/deploy.sh) | compose build/up, build dystrybucji i instalacja profili w kontenerze, healthchecki |
| Gotowy obraz | [`scripts/obraz.sh`](../scripts/obraz.sh), [`.github/workflows/obraz.yml`](../.github/workflows/obraz.yml) | GitHub Actions buduje `jarvo-hermes` dla amd64 i arm64 i publikuje w GHCR jako `src-<klucz>` (klucz = skrót `infra/Dockerfile`, `infra/node`, `infra/python`, `infra/bin`, `branding`); `deploy.sh` najpierw pobiera obraz dla klucza swojej wersji repo, a buduje na miejscu tylko, gdy go nie ma (`JARVO_BUILD_IMAGE=1`: zawsze buduj). Wersja Hermesa przypięta w `infra/Dockerfile` (tag + digest), więc klucz obejmuje i ją; własny `HERMES_IMAGE` w `compose/.env` albo dodatki obrazu w `JARVO_EXTRAS` (`rembg media docling manim office`) = budowa na miejscu |
| Serwer (VPS) | [`scripts/bootstrap-vps.sh`](../scripts/bootstrap-vps.sh) | jednorazowe przygotowanie Ubuntu/Debian (Docker, użytkownik, UFW, Tailscale) |
| Testy | [`tests/test_installer.py`](../tests/test_installer.py), [`scripts/install-test.sh`](../scripts/install-test.sh), [`.github/workflows/installer.yml`](../.github/workflows/installer.yml) | pytest: składnia, shellcheck, próby na sucho na udawanych dystrybucjach, macOS i Windowsie, sprzęt, `jarvo`, `local-up.sh --prepare`; instalacja od zera w świeżym kontenerze Ubuntu/Debian z własnym Dockerem (piaskownica i CI z obrazem z GHCR); CI na prawdziwym macOS i Windowsie |

Polecenia ze strony: `curl -fsSL …/install.sh | bash` oraz `irm …/install.ps1 | iex`.

**Gdy czegoś brakuje:** instalator doinstalowuje to sam na każdym systemie: Linux i WSL (etap 1), macOS (etap 3),
Windows (etap 4: WSL, Linux i Docker). Człowiek potrzebny jest tylko do hasła / zgody administratora i restartu
Windowsa po włączeniu WSL.

Obraz `jarvo-hermes:local` instalator pobiera gotowy z GHCR (etap 2, amd64 i arm64, ok. 2,5 GB, ~2–3 minuty;
na ekranie licznik pobranych warstw, zerwane pobieranie ponawia raz). Gdy obrazu tej wersji jeszcze nie ma, a `infra/`
albo `branding/` zmieniły się w ostatniej godzinie (CI właśnie go buduje), `scripts/obraz.sh` czeka na niego do
20 minut (`JARVO_IMAGE_WAIT`, 0 = nie czekaj); dopiero potem buduje na miejscu (kilka–kilkanaście minut, 8 GB RAM).
Obraz arm64 (Apple Silicon, Windows na ARM) buduje i uruchamia CI na natywnym runnerze arm64.

**Aktualizacje i nowe zależności.** Każda nowa zależność floty trafia do obrazu (`infra/Dockerfile`,
`infra/node`, `infra/python`): CI buduje nowy obraz, a `deploy.sh` u każdego go pobiera, więc użytkownik
nie robi nic. Zmiana tego, co musi być na komputerze (program hosta, wersja Dockera, autostart), idzie do
`install.sh` / `install.ps1` z podbiciem `HOST_VERSION` w `install.sh`: `jarvo update` uruchamia nowy
instalator, a `deploy.sh` przypomina „uruchom jarvo update”, gdy `compose/.host-version` jest starsza. Na Windowsie
`jarvo update` w Linuksie odświeża wszystko poza samym Windowsem, z wyjątkiem polecenia `jarvo` w PowerShellu
(`install.sh` zakłada je z WSL, `HOST_VERSION` 5); zmiana w `install.ps1` (WSL, autostart) wymaga
ponownego `irm https://jarvo.pl/install.ps1 | iex` (drugie uruchomienie = aktualizacja).

**`HOST_VERSION` 4:** adres dashboardu to `/jarvo` (zakładka Jarvo, [HQ.md §2c](HQ.md#2c-powłoka-jarvo-osadzanie-zasoby)).
Na komputerze nic nowego do zainstalowania: `jarvo open` i `jarvo haslo` podają nowy adres już po samym `git pull`
(polecenie `jarvo` to dowiązanie do repo), a `install.sh` zmienia tylko końcowy komunikat. Po aktualizacji `deploy.sh`
raz poprosi o `jarvo update` (zapisana wersja instalatora jest starsza); ono niczego nie doinstalowuje, tylko zapisuje
`compose/.host-version` 4. Na Windowsie strona otwierana na końcu `install.ps1` to `/jarvo` przy następnym uruchomieniu
instalatora. Stare zakładki przeglądarki z adresem Bazy działają dalej (przekierowanie w dashboardzie).

**Wejście bez hasła (2026-10-22):** na końcu instalacji przeglądarka otwiera się od razu zalogowana: `install.sh`
woła `jarvo open`, `install.ps1` bierze adres z `jarvo link` (w Linuksie WSL). Adres niesie klucz jednorazowy
(15 min, jedno użycie, [HQ.md §5](HQ.md#5-motyw-fosfor-wygląd-całego-dashboardu)); bez działającej floty otwiera się zwykła
strona logowania. `jarvo open` loguje tak samo przy każdym kolejnym otwarciu, hasło dalej pokazuje `jarvo haslo`.
Bez nowego `HOST_VERSION`: kod jest w repo i w obrazie, więc wystarczy `jarvo update`; na Windowsie nowe
`install.ps1` (otwarcie z kluczem) działa przy następnym uruchomieniu instalatora.

**`jarvo` w PowerShellu (2026-10-22):** wcześniej na Windowsie `jarvo` było tylko w Linuksie (WSL), a PowerShell
odpowiadał „The term 'jarvo' is not recognized”. `install.ps1` zakłada teraz `jarvo.cmd` w PATH użytkownika (§3
Windows, pkt 6). Bez nowego `HOST_VERSION` (zmiana tylko na Windowsie): istniejąca instalacja dostaje polecenie po
ponownym `irm https://jarvo.pl/install.ps1 | iex` (to zarazem aktualizacja całej floty); do tego czasu działa
`wsl -d Jarvo -- jarvo update`.

**`HOST_VERSION` 5 (2026-10-23): `jarvo` w PowerShellu także z `jarvo update`.** Kto zaktualizował Jarvo tylko z Linuksu
(`wsl -d Ubuntu -- jarvo update`), dalej nie miał `jarvo` w PowerShellu, bo zakładał je tylko `install.ps1`. Teraz
`install.sh` na WSL (krok `windows_cli`, przed uruchomieniem floty) zapisuje ten sam `%LOCALAPPDATA%\Jarvo\bin\jarvo.cmd`
dla swojej dystrybucji (`WSL_DISTRO_NAME`) i swojego użytkownika, a PATH użytkownika dopisuje przez `powershell.exe`
(rejestr bez rozwijania, raz). Ścieżkę Windows podaje `cmd.exe` (`%LOCALAPPDATA%`), `wslpath` tłumaczy ją dla Linuksa.
Bez połączenia z Windowsem (interop WSL wyłączony) jest tylko ostrzeżenie z poleceniem `wsl -d <dystrybucja> -- jarvo …`;
instalacja idzie dalej. Wystarczy raz `wsl -d <dystrybucja> -- jarvo update`, potem nowe okno PowerShella.

**Port zwalniany z opóźnieniem (2026-10-24).** Docker Desktop na Windowsie (integracja WSL) i Macu odtwarza kontener
szybciej, niż zwalnia jego port: `jarvo update` kończył się „ports are not available: exposing port TCP 127.0.0.1:9120 …
/forwards/expose returned unexpected status: 500” i flota stała. `deploy.sh` ponawia teraz start usług do 4 razy
(po 5, 10 i 20 s), gdy Docker zgłasza zajęty port; po czwartej porażce kończy się radą (`wsl --shutdown`, 10 s,
`jarvo up` albo restart Docker Desktop; inny program na porcie: zamknąć go). Inne błędy startu przerywają od razu.

## 2. Diagnoza: co przeszkadza na każdym systemie

| | Linux | macOS | Windows |
|---|---|---|---|
| Docker | trzeba mieć; instalator nie instaluje | trzeba mieć Docker Desktop (klikanie, licencja w firmach >250 osób) | trzeba mieć Docker Desktop + WSL2 |
| git, python3, openssl | zwykle są; brak = koniec | brak `git` bez Xcode CLT (`xcode-select --install` otwiera okno) | w WSL Ubuntu są |
| bash | ok | 3.2 z 2007 r.; instalator już radzi sobie przez Homebrew | w WSL ok |
| `sudo chown 10000` (dane kontenera) | ok (pyta o hasło) | działa, ale mapowanie uid w VM zależy od runtime'u (Docker Desktop mapuje, Colima nie zawsze) | ok w WSL |
| Restart komputera | nie | nie | **tak**, po włączeniu WSL (nie do ominięcia) |
| Autostart floty po restarcie | brak | brak | brak (WSL nie wstaje sam) |
| Aktualizacja | `install.sh` ponownie albo przycisk w dashboardzie | jw. | jw. |
| Odinstalowanie | brak | brak | brak |

Wniosek: **najtrudniejszy jest Windows** (restart w środku instalacji, WSL, autostart),
**macOS** ma jeden twardy próg (Homebrew i VM Dockera wymagają hasła administratora i pierwszego
uruchomienia), **Linux** jest prosty.

## 3. Projekt: jak wygląda „jedna komenda” docelowo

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
Instalator klonuje gałąź `main`, `JARVO_BRANCH=…` wybiera inną; przy prywatnej kopii repo pyta o klucz dostępu.)

### Linux (zrobione, §4a)
1. Menedżer pakietów (`apt`, `dnf`/`yum`, `pacman`, `zypper`) doinstalowuje `git curl python3 openssl`.
2. Docker Engine z oficjalnego skryptu (`get.docker.com`, przy chwilowym błędzie sieci pobieranie ponawia do 3 razy; Arch i openSUSE z pakietów; AlmaLinux i Oracle Linux
   z repo Dockera dla CentOS, bo skrypt ich nie zna; Amazon Linux: komunikat, co zainstalować), `apt-get` czeka do
   10 minut na blokadę dpkg (świeży Ubuntu robi aktualizacje w tle), `docker compose` v2 (Docker z dystrybucji:
   `docker-compose-v2` albo `docker-compose`) i wtyczka `docker buildx` (Docker z pakietów dystrybucji, np. `docker.io`, bywa bez niej, a `docker compose build`
   obrazu Komputera bez niej nie ruszy), użytkownik do grupy `docker`; do ponownego zalogowania polecenie `jarvo` samo uruchamia się przez
   `sg docker`, więc instalacja nie czeka na wylogowanie.
3. `jarvo up` (`local-up.sh`) jak dotąd. Autostart: kontenery wstają same z Dockerem
   (`restart: unless-stopped`), a pomocnik aktualizacji jako usługa `systemd --user`
   `jarvo-updater` z `loginctl enable-linger` (`jarvo autostart on|off|status`).

### macOS (zbudowane, §4b)
1. Homebrew, gdy brak (oficjalny skrypt w trybie `NONINTERACTIVE=1`, pobranie ponawiane do 3 razy; sam instaluje narzędzia Xcode bez okna;
   jedno hasło `sudo`), potem `brew install bash git python openssl@3` i `brew shellenv` w `~/.zprofile` oraz
   w `~/.bash_profile`, gdy już jest (inaczej w `~/.profile`: nowy `.bash_profile` ukryłby czyjś `.profile`).
   macOS starszy niż 12 kończy się komunikatem (Homebrew i Colima go nie wspierają); instalacja jako root odmawia.
   Mac z Intelem i macOS 12–14 dostają ostrzeżenie: od 09.2026 Homebrew ma gotowe paczki tylko dla Apple Silicon
   z macOS 15+ (Tier 1), reszta kompiluje się na miejscu (dłużej; na Intelu krócej z Docker Desktop albo OrbStack).
2. Runtime Dockera: **jeśli `docker info` już działa** (Docker Desktop, OrbStack, Colima), używamy go; jest
   OrbStack albo Docker Desktop, ale wyłączony → `open -a OrbStack` / `open -a Docker`. Inaczej **Colima**
   (`brew install colima docker docker-compose docker-buildx`; polecenie `docker` z Docker Desktop zostaje,
   a gdy jego dowiązania blokują Homebrew, `brew link --overwrite`;
   `colima start --cpu N --memory M --disk 60 --vm-type vz --mount-type virtiofs`; macOS 12: `qemu`):
   darmowa, bez klikania, bez licencji. Rozmiar VM z maszyny: procesory połowa (2–6), RAM 8 GB przy ≥16 GB,
   6 GB przy ≥12 GB, inaczej 5 GB. Wtyczki `docker compose` i `docker buildx` z Homebrew dopisane do
   `~/.docker/config.json` (`cliPluginsExtraDirs`); działający Docker bez którejś z nich dostaje ją z Homebrew.
   Po odinstalowanym Docker Desktop znika z tego pliku `credsStore: desktop` (bez jego programu `docker pull` pada).
   Instalator zapisuje znacznik `~/jarvo-local/.colima`, gdy to on zainstalował Colimę: `jarvo uninstall --all`
   usuwa wtedy jej maszynę wirtualną (pamięć i dysk do 60 GB), chyba że są w niej inne kontenery lub wolumeny.
3. Dane floty w **nazwanych wolumenach Dockera** (`jarvo-hermes-data`, `jarvo-valkey-data`, `jarvo-build`) zamiast
   katalogów `~/jarvo-local/data` (decyzja I1): znika problem uid 10000 między macOS a VM. Ten sam
   `docker-compose.yml` (`${JARVO_VOL_HERMES:-…}`); wybór przy pierwszym `jarvo up` (`JARVO_VOLUMES=1`, na macOS
   domyślnie). Wyniki agentów: dashboard albo `jarvo pliki` (`docker cp` do `~/Jarvo`).
4. Autostart: LaunchAgent `~/Library/LaunchAgents/pl.jarvo.updater.plist` (`jarvo autostart on|off|status`):
   przy logowaniu `jarvo updater` stawia Dockera (Colima / OrbStack / Docker Desktop) i pomocnika aktualizacji;
   kontenery wstają z Dockerem same. Pomocnik działa jako zadanie w tle (`ProcessType Background`,
   `LowPriorityIO`): niższy priorytet procesora i dysku niż programy, których używasz. PATH agenta ma Homebrew,
   katalog polecenia `docker` (OrbStack, Docker Desktop) i `~/.orbstack/bin`.
5. bash: macOS ma basha 3.2. `bin/jarvo` przechodzi na basha z Homebrew (raz; stary bash pod `/usr/local/bin`
   nie zapętla exec) i stawia jego katalog w PATH, gdy pierwszy `bash` w PATH jest stary, więc `local-up.sh`,
   `deploy.sh` i pomocnik aktualizacji też dostają 4+. `deploy.sh` działa także pod 3.2 (puste tablice przy
   `set -u`; sprawdzone w kontenerze `bash:3.2`, a testy `deploy.sh` przyjmują `JARVO_TEST_BASH`).
6. Pierwsze `jarvo up` nadaje plikom z kluczami grupę kontenera (`sudo`): instalator sprawdza hasło tuż przed nim,
   a nie w połowie budowy (macOS pamięta je kilka minut); bez `sudo` `local-up.sh` mówi, co poprawić ręcznie.

### Windows (zbudowane, §4c)
1. `install.ps1` jako zwykły użytkownik: Windows 10 2004+ (kompilacja 19041) albo 11, x64 lub ARM64, RAM i dysk.
   Brak WSL → `wsl --install --no-distribution` (jedno okno UAC; starszy Windows 10: DISM), przy 8–15 GB RAM
   `~/.wslconfig` z `memory=RAM−3GB` (domyślna połowa to za mało), wpis `RunOnce` z kopią instalatora
   w `%LOCALAPPDATA%\Jarvo` (z BOM dla PowerShella 5.1; klucz dostępu zaszyfrowany DPAPI), restart, a po
   zalogowaniu **instalator rusza sam**. WSL dalej nie działa po restarcie → `wsl --update`, potem jasny komunikat.
2. Własna dystrybucja `Jarvo` zamiast Ubuntu ze Store: oficjalny obraz Canonical
   (`cloud-images.ubuntu.com/wsl/releases/24.04/current`, suma z `SHA256SUMS`), `wsl --import`, użytkownik `jarvo`
   z sudo bez hasła (Windows i tak wchodzi do WSL jako root, a hasła Linuksa ludzie zapominają), `/etc/wsl.conf`
   z `systemd=true` i `default=jarvo`. Wyłączona wirtualizacja (`0x80370102`) → komunikat, co włączyć w BIOS.
   Inne dystrybucje użytkownika zostają nietknięte. Poprzednią instalację instalator najpierw rozpoznaje po `Jarvo.vbs` w Autostarcie
   (`wsl.exe -d <dystrybucja>`), bez pytania samej dystrybucji: po `wsl --update` Ubuntu z flotą potrafi wstawać
   kilka minut, a wcześniej nieodpowiadająca dystrybucja była pomijana i powstawała druga instalacja w `Jarvo`, która
   padała na zajętym porcie 9119. Dopiero bez autostartu pyta dystrybucje (każdą najwyżej 3 minuty). Po „WSL: jest” instalator mówi, co robi, i nie wisi bez końca:
   `wsl --update` ma limit 3 minut (potem idzie dalej), sprawdzanie każdej innej dystrybucji 1 minutę (zawieszona
   jest pomijana). Przy 20–30 GB wolnego miejsca tylko informacja, że wystarczy: Jarvo zajmie ok. 15 GB
   (obraz z magazynem containerd 9,8 GB, Komputer Jarva 1,6 GB, Linux), a 30 GB to zapas na projekty i filmy.
   Aktualizacja (jest już `%LOCALAPPDATA%\Jarvo\wsl\ext4.vhdx` albo `Jarvo.vbs` w Autostarcie): Linux i obraz są
   już na dysku, więc próg to 5 GB (nowa wersja obrazu), poniżej 10 GB tylko ostrzeżenie; wcześniej aktualizacja
   przy 17 GB wolnego kończyła się „Za mało miejsca”.
3. **Docker Engine wewnątrz WSL** zamiast Docker Desktop (decyzja I2): `install.sh` jak na Linuksie,
   zero klikania, zero licencji. Jarvo zainstalowane już w innej dystrybucji (np. Ubuntu z Docker Desktop):
   aktualizacja tam, z tymczasowym sudo bez hasła (`/etc/sudoers.d/zz-jarvo-install`, usuwane na końcu).
4. Zmienne (`JARVO_TOKEN`, `JARVO_PROVIDER`, `JARVO_KEY`, `JARVO_YES`, `JARVO_BRANCH`, `JARVO_FORCE`) przechodzą
   do Linuksa przez `WSLENV`, nie przez wiersz poleceń. Dashboard pod `http://localhost:9119` (WSL przekazuje porty).
5. Autostart: `Jarvo.vbs` w folderze Autostart uruchamia ukryty `wsl.exe -d Jarvo -u root -e sleep infinity`,
   który trzyma dystrybucję przy życiu; systemd w niej stawia Dockera, kontenery i pomocnika aktualizacji.
6. Polecenie `jarvo` w PowerShellu i cmd (zakładane przed instalacją w Linuksie, więc jest też po jej błędzie;
   to samo robi `install.sh` na WSL przy każdym `jarvo update`):
   `%LOCALAPPDATA%\Jarvo\bin\jarvo.cmd` (dopisany do PATH użytkownika
   i od razu do bieżącego okna) przekazuje wszystko do `jarvo` w Linuksie:
   `wsl.exe -d <dystrybucja> -u <użytkownik> --cd ~ -e bash -c "…; exec jarvo \"$@\"" jarvo %*`. Więc `jarvo update`,
   `jarvo open`, `jarvo status`, `jarvo haslo` działają wprost z PowerShella, bez `wsl -d Jarvo`. PATH czytany
   z rejestru bez rozwijania (`%USERPROFILE%` w cudzych wpisach zostaje), drugi raz nie dopisuje.
7. `JARVO_UNINSTALL=1` usuwa dystrybucję `Jarvo`, autostart, `%LOCALAPPDATA%\Jarvo` i wpis w PATH; `JARVO_DRY_RUN=1`
   pokazuje kroki.
8. PowerShell 5.1: plik bez BOM (BOM psuje `irm | iex`), w kodzie tylko ASCII (PowerShell czyta „ ” jak cudzysłów),
   programy (`wsl.exe`, `curl.exe`) z `ErrorActionPreference=Continue` (stderr nie przerywa), błąd przy `irm | iex`
   nie zamyka okna, a ustawienia sesji wracają po instalacji.

### Wspólne (każdy system)
- **Tryb bez pytań:** `JARVO_PROVIDER=openrouter JARVO_KEY=… JARVO_YES=1` dla skryptów i testów;
  domyślnie pytania jak dziś (dostawca modeli, klucz), czytane z `/dev/tty`, nie z potoku `curl | bash`.
- **Polecenie `jarvo`** (`~/jarvo/bin/jarvo` na PATH): `up`, `down`, `status`, `logs`, `update`, `chat`,
  `pliki`, `uninstall` (kontenery, obraz, `~/jarvo-local`, autostart; repo i klucze pyta osobno).
- **Prywatna nakładka** (agenci biznesowi, [FLEET.md](FLEET.md#agenci-biznesowi)): `<root>/nakladka`, gdy istnieje
  (Linux `~/.local/share/jarvo/nakladka`, macOS `~/.jarvo/nakladka`, Windows `%LOCALAPPDATA%\Jarvo\nakladka`), albo
  katalog z `JARVO_NAKLADKA`; instalacja i `jarvo update` robią najpierw `git pull --ff-only` nakładki (błąd tylko w logu),
  `BUILD.json` ma pole `nakladka`, a `jarvo status` linię `nakładka: <ścieżka> <commit>` albo `nakładka: brak`.
- **Idempotencja:** ponowne wklejenie tego samego polecenia = aktualizacja, nigdy druga instalacja.
- **Test dymny na końcu:** healthchecki z `deploy.sh`, otwarcie dashboardu w przeglądarce
  (`xdg-open` / `open` / `Start-Process`), hasło wypisane raz i zapisane w `~/jarvo-local/compose/.env`.
- **Onboarding po instalacji** (pomysł z [PLAN.md](PLAN.md#6-roadmapa), „Pomysły do zbadania”): pierwsze wejście do dashboardu
  prowadzi przez klucz modelu i wywiad `onboarding-interview`.
- **Obraz gotowy do pobrania** (decyzja I3): GitHub Actions buduje `jarvo-hermes` dla `amd64` i `arm64`
  i publikuje w GHCR; instalator pobiera obraz zamiast budować (kilkanaście minut → 2–3 minuty,
  bez 8 GB RAM potrzebnych do budowy). Lokalna budowa zostaje jako `JARVO_BUILD_IMAGE=1`.
- **Moduł natywny `jarvo_rdzen`** (część Jarva w Ruście, [rust/README.md](../rust/README.md)): pakiet `jarvo` bez
  niego się nie importuje, a archiwum kodu z GitHuba go nie ma. `python scripts/rdzen.py zapewnij` kładzie go w
  `<app>/jarvo/` z wydania GitHuba `rdzen-<skrót12>` (skrót treści `rust/`) po sprawdzeniu sumy z `SUMY.txt`;
  wołają to bootstrap natywny przed instalatorem, `jarvo update` na nowej wersji przed jej instalatorem (błąd =
  stara wersja działa dalej), `jarvo/start.py`, gdy modułu brak (przejście ze starej wersji), i `scripts/deploy.sh`
  serwera z Dockerem (moduł dla Linuksa kontenera w repo na hoście). Bez wydania i z Rustem na komputerze moduł
  buduje się na miejscu.

## 4. Etapy

| Etap | Zakres | Test | Nakład |
|---|---|---|---|
| 1. Linux ✅ | auto-instalacja pakietów i Docker Engine, `sg docker`, tryb bez pytań, `jarvo` CLI, autostart systemd, `uninstall` | automatyczny: `scripts/install-test.sh` (świeży `ubuntu:24.04` z własnym `dockerd`, w piaskownicy Claude Code) i `tests/test_installer.py`; do zrobienia ręcznie: świeży VPS z systemd (autostart, linger) | zrobione 2026-09-30 |
| 2. Obraz w GHCR ✅ | workflow `obraz.yml` (amd64 i arm64 na natywnych runnerach, tag `src-<klucz>` z plików obrazu), `deploy.sh` pobiera przez `scripts/obraz.sh`, buduje tylko bez obrazu; Hermes przypięty w `infra/Dockerfile` | CI buduje; `install.sh` pobiera | zrobione 2026-10-09 |
| 3. macOS 🟡 | Homebrew (z narzędziami Xcode), Colima albo istniejący runtime, wolumeny zamiast katalogów, LaunchAgent, klucz dostępu, `jarvo update` przez instalator | `tests/test_installer.py` (próby na sucho na udawanym macOS: Apple Silicon, 8 GB i macOS 12 → qemu, macOS 11 odmowa, działający Docker zostaje); do zrobienia: **ręczny na prawdziwym Macu** (Intel i M-series), bo runnery GitHuba na macOS nie mają zagnieżdżonej wirtualizacji | kod 2026-10-09; czeka na Maca |
| 4. Windows 🟡 | `install.ps1`: WSL bez dystrybucji, RunOnce po restarcie, własna dystrybucja `Jarvo` z obrazu Ubuntu, Docker Engine w WSL, autostart, aktualizacja istniejącej instalacji, odinstalowanie | `tests/test_install_ps1.py` (PowerShell 7 z `make dev-pwsh`: składnia, PSScriptAnalyzer, próby na sucho na udawanym Windowsie, `irm \| iex`); do zrobienia: **ręczny na prawdziwym Windowsie 11** (świeży i z istniejącą instalacją w Ubuntu) | kod 2026-10-09; czeka na Windowsa |
| 5. Wykończenie | strona `jarvo.pl/install`, onboarding w dashboardzie, `RUNBOOK.md` i `README.md` z jedną sekcją „Instalacja” dla trzech systemów | protokół testu ręcznego (checklista w tym pliku, §6) | 1–2 dni |

Razem: **około dwóch tygodni pracy**, z czego Linux i obraz w GHCR da się zrobić i przetestować
w całości z tej sesji, a macOS i Windows wymagają Twoich maszyn do testów (ja przygotuję skrypty
i checklistę, Ty wklejasz polecenie i przysyłasz log).

### 4a. Etap 1 (Linux): co zbudowano i jak sprawdzono

Zbudowane 2026-09-30 (pliki w §1):
- `install.sh` od nowa: całość w `main()` (bash wykonuje dopiero po pobraniu w całości), wykrywanie systemu,
  procesora i dystrybucji, sprawdzenie RAM (minimum 4 GB, polecane 8; `MemTotal` zaokrąglony, bo „4 GB” to ok. 3,8 GB) i dysku
  (minimum 20 GB, polecane 30; `JARVO_FORCE=1` wymusza; przy aktualizacji istniejącej floty tylko ostrzeżenie), doinstalowanie brakujących programów, Docker Engine + start demona (systemd,
  `service`, w ostateczności `dockerd` w tle; WSL bez systemd dostaje `iptables-legacy`), grupa `docker`,
  wolne porty 9119, 9120 i 9122, Docker bez roota (rootless, userns-remap) odrzucony od razu z wyjaśnieniem, klon albo aktualizacja repo (`fetch` + `checkout` + `merge --ff-only`; lokalne zmiany
  zatrzymują), `/usr/local/bin/jarvo` (albo `~/.local/bin`), log `~/jarvo-local/install.log` bez kluczy i bez hasła do HQ (hasło tylko na ekran i w `jarvo haslo`),
  proxy z środowiska przekazywane pod `sudo`; wejście przepięte na terminal (`curl | bash` daje potok, więc hasło
  `sudo` i odpowiedzi muszą iść z `/dev/tty`), hasło `sudo` raz na początku (`sudo -v`), Docker działający już
  jako użytkownik (Docker Desktop w WSL) nie wymaga ani `sudo`, ani grupy. Zmienne: `JARVO_PROVIDER`, `JARVO_KEY`, `JARVO_YES=1`,
  `JARVO_SETUP_ONLY=1`, `JARVO_NO_AUTOSTART=1`, `JARVO_FORCE=1`, `JARVO_DRY_RUN=1`, `JARVO_DIR`, `JARVO_LOCAL`,
  `JARVO_REPO`, `JARVO_BRANCH`.
- `bin/jarvo` (lista poleceń w §1); `uninstall` usuwa kontenery, obraz, usługę i polecenie (także dowiązanie
  w katalogu Homebrew, na Apple Silicon `/opt/homebrew/bin/jarvo`), o dane, klucze i repo pyta osobno (`--all`
  usuwa też je i maszynę wirtualną Colimy postawionej przez instalator; samo `--yes` ich nie rusza).
- `scripts/local-up.sh`: dostawca i klucz z env, `--prepare`, `JARVO_NO_BUILD=1`, `JARVO_RESUME_CRON=1` (rutyny Jarva), bez `sudo` u roota,
  restart usługi `jarvo-updater` zamiast procesu w tle, gdy usługa jest włączona.
- macOS bez regresji: te same sprawdzenia co wcześniej (git, Docker, bash 4+), `bin/jarvo` sam przechodzi
  na basha z Homebrew.

Sprawdzone:
- `tests/test_installer.py`: składnia, shellcheck bez ostrzeżeń, próby na sucho na udawanych
  dystrybucjach (Ubuntu, Fedora, Arch, nieznana), obecny Docker pomijany, za mało RAM, `JARVO_SETUP_ONLY`,
  klucz nigdy w wyjściu, `jarvo help/version/autostart print`, katalog z `.jarvo-local`,
  `local-up.sh --prepare` bez pytań (env, sekrety 640/gid 10000, dane uid 10000).
- `scripts/install-test.sh ubuntu:24.04` w piaskownicy: świeży kontener bez gita, curla, Pythona, Dockera;
  użytkownik bez roota z sudo; `cat install.sh | bash` → pakiety, Docker Engine z `get.docker.com`, grupa
  `docker`, repo, `jarvo`; obrazy wczytane `docker load` (compose nie widzi proxy piaskownicy); `jarvo up`
  bez pytań przez `sg docker`; dashboard odpowiada; ponowne `install.sh` = aktualizacja; `jarvo status`,
  `down`, `uninstall --yes` (dane zostają), `uninstall --all`.

Czego etap 1 nie obejmuje (świadomie): autostart bez systemd (WSL bez `systemd=true`, kontenery testowe),
instalacja Dockera na macOS (etap 3), WSL i restart Windowsa (etap 4), obraz z rejestru (etap 2).

### 4b. Etapy 2–3 (obraz, macOS, klucz, aktualizacja): co zbudowano i jak sprawdzono

Zbudowane 2026-10-09:
- **Gotowy obraz** (§1): `obraz.yml` buduje `jarvo-hermes` na natywnych runnerach amd64 i arm64 i łączy je w jeden
  tag `src-<klucz>`; `deploy.sh` pobiera go przez `scripts/obraz.sh pobierz`, a przy prywatnym pakiecie loguje się
  do GHCR kluczem z instalatora. Hermes przypięty w `infra/Dockerfile` (tag + digest), żeby CI i budowa na miejscu
  dawały ten sam obraz.
- **macOS** (§3): `install.sh` z gałęzią macOS (Homebrew, Colima, rozmiar VM, wtyczka compose), `local-up.sh` z trybem
  wolumenów (`JARVO_VOLUMES`), `deploy.sh` nadaje wolumenom właściciela 10000 jednorazowym kontenerem,
  `bin/jarvo` z LaunchAgentem, `pliki` przez `docker cp`, `uninstall --all` usuwa też wolumeny.
- **Prywatne repo** (dziś repo jest publiczne; zostaje dla prywatnych kopii): `JARVO_TOKEN` (albo pytanie z terminala, ukryte, gdy anonimowy klon się nie uda); klucz trafia
  tylko do nagłówka git w `.git/config` repo (0600) i do `docker login ghcr.io`, nigdy do logu ani na ekran.
- **Aktualizacja:** `jarvo update` = `git fetch origin <gałąź>` + `git merge --ff-only FETCH_HEAD` (bez `git pull`, który zależy od configu gałęzi) + `exec bash install.sh` (nowa wersja instalatora, bez
  banera i bez otwierania przeglądarki); `sudo` tylko, gdy trzeba coś doinstalować. `install.sh` zapisuje
  `HOST_VERSION` w `compose/.host-version`; starsza wersja → `deploy.sh` prosi o `jarvo update`.
  `JARVO_REPO` w `compose/.env` musi wskazywać repo, z którego idzie wdrożenie (kontener czyta z niego build
  i `install-fleet.sh`): przy instalacji lokalnej `deploy.sh` sam poprawia starą ścieżkę (np. `~/TARS` sprzed zmiany
  nazwy, wtedy panel zostawał na starej wtyczce sprzed aplikacji Jarvo), na serwerze zatrzymuje się z komunikatem.

Sprawdzone: `tests/test_installer.py` (Homebrew przed Colimą, `sudo -v` przed Homebrew, mała maszyna i macOS 12 → qemu
i 5 GB, macOS 11 → odmowa, działający Docker zostaje, klucz nigdy w wyjściu i użyty do gita, `local-up.sh --prepare`
w trybie wolumenów, `docker compose config` dla katalogów i wolumenów), shellcheck, pełny pytest.
Czego nie sprawdzono: instalacji na prawdziwym Macu (protokół §6).

### 4c. Etap 4 (Windows): co zbudowano i jak sprawdzono

Zbudowane 2026-10-09 (zastąpione 2026-10-25 instalacją natywną; narzędzia lintu PowerShella i testy tej wersji
usunięte w etapie E13): `install.ps1` od nowa (§3 Windows), instalatory na jarvo.pl (`scripts/deploy-site.sh`, typ
`text/plain; charset=utf-8` i `no-cache` w `site/.htaccess`).

Sprawdzone (PowerShell 7 na Linuksie, Windows udawany zmiennymi `JARVO_FAKE_*`): składnia, PSScriptAnalyzer bez
uwag, świeży Windows (WSL z UAC, `.wslconfig` przy 8 GB, RunOnce, restart), gotowy WSL (pobranie i import
dystrybucji amd64 / arm64, konfiguracja, `install.sh` jako `jarvo`, autostart, dashboard), istniejąca instalacja
w Ubuntu (aktualizacja z tymczasowym sudo), własna dystrybucja już jest, odmowy (stary Windows, mało RAM, mało
dysku, procesor x86), klucz nigdy na ekranie, odinstalowanie, `irm | iex` nie zamyka sesji.
Czego nie sprawdzono: prawdziwego `wsl.exe`, UAC, restartu i Windows PowerShell 5.1 (protokół §6).

## 5. Czy to jest ciężkie? (uczciwa ocena)

- **Linux: łatwe.** Wszystko jest skryptowalne, Docker Engine instaluje się jednym poleceniem.
- **macOS: średnie.** Nie ma Dockera bez maszyny wirtualnej. Colima załatwia to bez klikania, ale
  Homebrew i VM wymagają hasła administratora (raz). Ryzyka: mapowanie uid (rozwiązane wolumenem),
  Apple Silicon nigdy nie testowany (obrazy bazowe są arm64, więc raczej zadziała), Gatekeeper przy
  pierwszym `colima`. Najwięcej czasu zajmą testy na prawdziwym Macu, nie kod.
- **Windows: najtrudniejsze.** Twarde ograniczenia: restart po włączeniu WSL (systemowy, nie do ominięcia)
  i to, że WSL nie startuje sam po restarcie (Harmonogram zadań). Do tego dwie różne powłoki
  (PowerShell + bash), UAC i antywirusy, które lubią blokować `wsl --install`. Ścieżka bez Docker Desktop
  usuwa najgorszy krok (ręczne włączanie integracji WSL w ustawieniach Dockera).
- **Czego jedna komenda nie usunie nigdzie:** hasła administratora (Docker musi mieć uprawnienia),
  restartu na Windowsie, wpisania klucza do modelu (albo logowania do ChatGPT w dashboardzie).
  Wszystko inne da się zautomatyzować.

Wymagania sprzętowe pozostają: 8 GB RAM (kontener ma limit 5 GB), 30 GB dysku (obraz floty 2,5 GB do pobrania,
7,3 GB po rozpakowaniu, a z magazynem obrazów containerd, domyślnym od Dockera 29, 9,8 GB; Komputer Jarva 1,6 GB; dane),
procesor x86_64 albo arm64. Na słabszej maszynie instalator ma to powiedzieć na starcie, nie po
20 minutach. Sufit CPU kontenerów (`HERMES_CPUS`, `ANDROID_CPUS`) `deploy.sh` obniża do liczby procesorów,
które widzi Docker (laptop z 2 rdzeniami, mały VPS, Colima z 2 CPU), bo większego Docker nie uruchomi.
Sufit pamięci dobiera `scripts/limity.py` (przy każdym wdrożeniu i po `jarvo komputer|android on|off`): suma limitów
włączonych kontenerów (Hermes 5 GB, Komputer 2 GB, telefon testowy 2–4 GB) mieści się w pamięci Dockera minus zapas
na system i małe usługi; inaczej przy pełnej pracy brak pamięci kładzie całą maszynę wirtualną (dockerd i flotę),
a nie jeden kontener. Mac z 8 GB (Colima 5 GB) z Komputerem: Hermes 2,6 GB i Komputer 1 GB; Mac z 16 GB (Colima
8 GB): 4,7 GB i 1,9 GB. Dobrane wartości są w `compose/.env` i `compose/.limity-auto`; po zmianie pamięci Dockera
albo wyłączeniu Komputera liczą się od nowa. Limit wpisany ręcznie (inny niż domyślny) zostaje, z ostrzeżeniem.

## 6. Protokół testu ręcznego (macOS, Windows)

Na świeżym koncie użytkownika (albo maszynie wirtualnej), bez Dockera:
1. Wklej polecenie ze strony. Zapisz, ile razy pytało o hasło i o co jeszcze pytało.
2. Po zakończeniu: dashboard otwarty sam? Logowanie działa? Czat z Jarvem odpowiada (z kluczem)?
3. Restart komputera → flota wstaje sama (`jarvo status`)?
4. Wklej polecenie drugi raz → aktualizacja bez pytań, dane i klucze zachowane?
5. `jarvo uninstall` → brak kontenerów, obrazu i autostartu.
6. Log instalacji (`~/jarvo-local/install.log`) do repo jako załącznik zgłoszenia.

## 7. Decyzje do podjęcia

| # | Pytanie | Rekomendacja |
|---|---|---|
| I1 | Dane na macOS: katalog `~/jarvo-local/data` (jak dziś) czy wolumen Dockera? | **Wolumen** (bez problemów z uid), wyniki przez dashboard i `jarvo pliki` |
| I2 | Windows: Docker Desktop czy Docker Engine w WSL? | **Engine w WSL**; istniejący Docker Desktop wykrywany i używany |
| I3 | Obraz: budować lokalnie czy pobierać z GHCR? | **GHCR** (etap 2); repo jest publiczne, więc pakiet `jarvo-hermes` w GHCR też ma być publiczny (bez tego instalator buduje obraz na miejscu, kilkanaście minut) |
| I4 | Autostart po restarcie domyślnie włączony? | **Tak** (flota to usługa, jak na VPS); `jarvo autostart off` wyłącza |
| I5 | Nazwa polecenia w terminalu | `jarvo` |
| I6 | Kolejność | Linux → GHCR → macOS → Windows (od najpewniejszego do najtrudniejszego; Windows testujemy na Twoim komputerze) |

## 8. Pliki

| Plik | Rola | Stan |
|---|---|---|
| `install.sh` | bootstrap: system, pakiety, Docker (Engine / Colima / istniejący), klucz dostępu, klon, `jarvo up`, autostart, dashboard, `HOST_VERSION` | ✅ Linux/WSL; ✅ macOS (czeka na próbę na Macu) |
| `install.ps1` | od 2026-10-25 przekierowanie na `jarvo/bootstrap/install.ps1` (instalacja natywna; stara z WSL przenoszona za zgodą) | ✅ |
| `scripts/local-up.sh` | postawienie floty; tryb bez pytań, `--prepare`, `JARVO_NO_BUILD`, wolumeny (`JARVO_VOLUMES`, macOS domyślnie) | ✅ |
| `bin/jarvo` | polecenie użytkownika (`up`, `down`, `status`, `logs`, `update`, `chat`, `open`, `pliki`, `autostart`, `uninstall`, `version`); macOS: Colima, LaunchAgent, wolumeny | ✅ |
| `infra/autostart/` | `jarvo-updater.service` (systemd user), `pl.jarvo.updater.plist` (LaunchAgent macOS) | ✅ |
| `scripts/install-test.sh` | instalacja od zera w świeżym kontenerze Ubuntu/Debian z własnym Dockerem: piaskownica (obrazy z zewnętrznego Dockera) albo CI / zwykła maszyna (`JARVO_TEST_PULL=1`: `jarvo up` pobiera obraz z GHCR) | ✅ |
| `tests/test_installer.py` | składnia, shellcheck, próby na sucho (Linux i macOS), klucz dostępu, `jarvo`, `local-up.sh --prepare`, wolumeny, przypięty Hermes | ✅ |
| `.github/workflows/obraz.yml`, `scripts/obraz.sh` | obraz amd64+arm64 do GHCR, pobieranie zamiast budowy | ✅ |
| `.github/workflows/installer.yml` | przy każdej zmianie instalatora i obrazu floty (`infra/Dockerfile`, `infra/node`, `infra/python`, `infra/bin`): Linux od zera w świeżym Ubuntu z obrazem z GHCR (`install-test.sh`, `JARVO_TEST_PULL=1`), macOS (bash 3.2, próba na sucho: `install.sh` przekazuje do instalacji natywnej; `jarvo` starej instalacji i plik LaunchAgent sprawdzony `plutil`) | ✅ |
