# Wtyczka zgód Jarva (jarvo-zgody)

Tryby zgód jak w Claude Code dla natywnego Jarva. Bez kontenera terminal agenta działa z prawami właściciela, więc
zgody są główną ochroną. To kontrola, nie izolacja: polecenie terminala może przeczytać wszystko, co właściciel.
Plan i uzasadnienie: [docs/NATYWNIE.md, sekcja (d)](../docs/NATYWNIE.md#d-pozwolenia-jak-w-claude-code) i decyzja I08
(domyślny tryb „projekt”, tryb pełny tylko na jedną sesję).

Wtyczka Hermesa (`plugin/`: `__init__.py`, `windows.py`, `platnosci.py`, `klucze.py`, `obraz.py`, `plugin.yaml`) ma hak
`pre_tool_call`, polecenie `/tryb` i middleware `tool_execution` z `obraz.py`. Hak zwraca `approve` (prośba trafia do
bramki zgód Hermesa: raz, sesja, zawsze, odmowa; w CLI, TUI i w HQ przez `/v1/runs`), `block` albo nic. Middleware
oddaje wynik narzędzia MCP z obrazem (np. `shot` telefonu, który Hermes zamienia na tekst `MEDIA:<plik>`) jako obraz dla
modelu głównego (koperta `_multimodal`, JPEG o dłuższym boku do 1280 px, tekst wyniku bez zmian), gdy model przyjmuje obraz według
tej samej bramki co zrzut `computer_use` (wpisy modeli w `jarvo/flota.py`, `MODELE_Z_OBRAZEM`).

| Tryb | Co robi hak |
|---|---|
| **pytaj** | pyta o `write_file`, `patch` (także łatki V4A), `execute_code`, `process_manage` i `cronjob_manage` (działania zmieniające) oraz o terminal spoza listy poleceń tylko do odczytu |
| **projekt** | jak pytaj, ale bez pytania zapisy i proste polecenia plikowe (`mkdir`, `touch`, `cp`, `mv`, `rm`, `rmdir`, `sed -i`, `tee`, `>` i `>>`), gdy rzeczywista ścieżka leży w folderze projektu, w katalogu roboczym karty, w skarbcu (`JARVO_KNOWLEDGE_DIR`) albo w misjach (`JARVO_MISSIONS_DIR`, dziennik Jarva) |
| **auto** (domyślny, decyzje właściciela 14.11 i 27.11) | bez pytania polecenia terminala, zapisy, `execute_code`, procesy i rutyny, także w chronionych miejscach (niżej); z człowiekiem jedyna prośba to płatność albo zakup: `confirm` na telefonie, gdy cel wygląda na płatność albo usunięcie konta, oraz terminal i `execute_code` z płatnością, których strażnik smart Hermesa nie zatwierdził. Nic nie czeka na przycisk zgody (`approvals.timeout`, 300 s): polecenie, o które Hermes zapytałby człowieka po ocenie strażnika smart (`rm -r`, `find -delete`, `python -c`, `pkill -9`, SQL DROP…), wtyczka rozstrzyga od razu tym samym strażnikiem (APPROVE = zgoda w Hermesie dla wzorca w tej sesji, DENY albo brak oceny w 20 s = blokada z radą), a zapis `~/.ssh/config`, o który Hermes pyta zawsze, blokuje z radą. Masowe kasowanie, usunięcie pliku w danych Jarva i zapis `config.yaml` blokuje jak w każdym trybie. Na karcie i w rutynie zasady bez zmian (niżej) |
| **pełny** | tylko na sesję: `jarvo chat --tryb pelny` (czyli `--yolo`) albo `/yolo`; Hermes zatwierdza prośby sam; wtyczka nigdy nie włącza go sama, a w każdym profilu blokuje pod nim narzędzia ekranu i telefonu (`computer_use`, `komputer`, `mcp__phone__*`; ekran i telefon mają Jarvo i agent biznesowy z przydziałem) |

Zawsze, w każdym trybie:
- ścieżka względna danych Jarva (`workspaces/…`, `missions/…`, `knowledge/…`, `inbox/…`) w treści zadania
  (`kanban_create`, `kanban_comment`) = blokada z gotową pełną ścieżką i informacją, czy plik jest: wykonawca liczy
  ścieżkę względną od swojego katalogu pracy i pliku nie znajdzie (1.12, Wideograf zablokował zadanie);
- zapis `config.yaml` Hermesa (profilu i katalogu danych) = blokada;
- zapis w kodzie floty = blokada z radą, bez pytania (z człowiekiem, bez niego i pod YOLO): `skills`, `plugins`,
  `hooks`, `scripts`, `SOUL.md` i `mcp.json` każdego profilu i hosta, `<JARVO_ROOT>/program` i `build`, kod Hermesa
  (`HERMES_SRC`), Jarva (`JARVO_REPO`) i tej wtyczki. Rada dla agenta: zmianę floty (nowy albo zmieniony skill,
  wtyczka, config agenta) przynosi repo JARVO przez `jarvo update` (skan skilli, wdrożenie), więc agent mówi
  właścicielowi jednym zdaniem, co warto zmienić, i nikomu jej nie zleca; w instalacji z inżynierem floty (plik zleceń
  `<misje>/DLA-CLAUDE.md` istnieje) rada brzmi: zlecenie dla Claude Code w tym pliku. Zapis w zainstalowanym profilu
  znika przy aktualizacji i omija skan. 14.11 Jarvo wgrał tak ręcznie skill do
  `jarvo-web`, a właściciel osiem razy klikał „Always”;
- w trybach pytaj i projekt zgoda na `AGENTS.md`, `CLAUDE.md`, `SOUL.md` i chronione miejsca: `.git`, `.vscode`, `.idea`,
  `.claude`, `.hermes`, `.gitconfig`, `.bashrc`, `.zshrc`, `.npmrc`, `.mcp.json` (i inne pliki startowe powłoki), reszta
  danych Jarva (`HERMES_HOME`, `JARVO_ROOT`: sekrety, stan zgód, pamięć, bazy; poza `jarvo/workspaces`, skarbcem, misjami
  i katalogami roboczymi Hermesa w każdym profilu: `cache` (brudnopis `cache/scratch`), `home`, `workspace`, `plans`,
  `sandboxes`, `audio_cache`, `image_cache`); w trybie auto przechodzą (decyzja 27.11), a niszczenie tych miejsc łapie
  strażnik kasowania. Hermes nie pozwala wtyczce ukryć przycisku „Always”, a klucz reguły obejmuje ten sam plik albo to
  samo polecenie, więc treść takiej prośby kończy się zdaniem „Stała zgoda tu nie działa: …”. W trybie pełnym o te
  miejsca nie da się zapytać, więc są blokowane;
- w trybach pytaj i projekt o polecenia, które Hermes sam uzna za niebezpieczne, pyta tylko Hermes (bez drugiego
  pytania); w auto rozstrzyga je od razu wtyczka (wyżej). Bramkę plików instrukcji Hermesa, która pyta zawsze (także
  pod YOLO) i czekała w panelu 300 s, flota wyłącza (`security.protected_instruction_files: false` w configu każdego
  profilu); pliki instrukcji ocenia wtyczka. Wyjątek: masowe kasowanie blokuje strażnik kasowania (niżej), zanim
  Hermes o nie zapyta;
- `kill`, `pkill` i `killall` pracownika karty kanbana albo Hermesa = blokada z radą `kanban_block` / `kanban_complete`
  ([strażnik pracowników kart](#strażnik-pracowników-kart));
- decyzja przypisana właścicielowi bez jego cytatu i czasu (tekst narzędzi kanbana, zapis w misjach i skarbcu) =
  blokada z radą ([decyzja właściciela tylko z cytatem](#decyzja-właściciela-tylko-z-cytatem));
- `pulpit` w sesji, w której model nie dostał terminala: tylko `zobacz`, `okna` i `czekaj`, reszta = blokada, bo makro,
  konsola albo menedżer plików uruchamia polecenia systemu tak samo jak terminal;
- rutyna założona w rozmowie (`cronjob_manage`, [plugin/przypomnienia.py](plugin/przypomnienia.py)) dostaje narzędzia tej
  rozmowy, cel `local`, nadrobienie spóźnionego startu i `origin` z sesją, do której panel wpisze wynik; gdy polecenie
  mówi o narzędziu, którego rutyna nie dostanie, wynik wywołania ma od razu `uwaga` z tym, czego brakuje;
- telefon (serwer MCP `phone` z PHONEUSE po `jarvo telefon on`, [docs/MOBILE.md](../docs/MOBILE.md)):
  `mcp__phone__act` i `mcp__phone__batch` z `confirm: true` (na wierzchu, w `args` albo w kroku `batch`) omijają
  bramkę `needs_confirm` telefonu, więc z człowiekiem to prośba z treścią akcji (zgoda = „tak” dla tej jednej akcji;
  „zawsze” niczego nie zapamiętuje), na karcie kanbana z linią `ZGODA WŁAŚCICIELA` w treści karty przepuszczenie, a bez
  człowieka i w trybie pełnym blokada (na karcie bez tej linii z poradą `kanban_block(kind="needs_input")`). Pozostałe
  narzędzia telefonu wtyczka zostawia Hermesowi. Pod YOLO
  każdy profil ma zablokowany telefon tak jak `computer_use` i `komputer` (od 14.11; wcześniej tylko `jarvo`).
- płatność i zakup narzędziem bez własnej bramki (każda wtyczka MCP poza `phone` i każde inne narzędzie, którego ta
  lista nie obejmuje) to jedna prośba z kwotą i odbiorcą, a bez człowieka i pod YOLO blokada z radą
  ([plugin/platnosci.py](plugin/platnosci.py)). Rozpoznanie bez modelu bierze nazwę, czynność, argumenty (kwota
  z odbiorcą, numer karty, adres API, wywołanie w wywołaniu) i opis narzędzia, po polsku i po angielsku; odczyty, listy,
  wyceny, faktury i anulowania przechodzą bez pytania. Prośba pokazuje największą kwotę i to, czego ona nie obejmuje.
  „Zawsze” niczego nie zapamiętuje, a tryb `platnosci-na-polecenie` tu nie działa, bo obce narzędzie nie pokazuje
  Jarvowi kasy;
- zakup i usunięcie konta w kodzie przeglądarki (`browser_exec`) to tak samo jedna prośba, a na karcie, w rutynie,
  u podagenta i pod YOLO blokada z radą. Zatrzymuje numer karty w polu karty oraz kliknięcie, Enter na wskazanym elemencie
  i wysłanie formularza obok słów płatności albo usunięcia konta, po polsku i po angielsku. Sam adres strony i odczyt cen
  przechodzą, a `platnosci-na-polecenie` tej prośby nie zdejmuje;
- prywatny numer właściciela (sumy SHA-256 ostatnich 9 cyfr w `<dane>/jarvo/konfig/prywatne-numery.json`) w tekście
  narzędzi i telefonu = blokada także pod YOLO; w rozmowie z właścicielem Jarvo wpisuje numer, który właściciel
  podał, a poza rozmową wpisują go tylko agenci z `prywatny_numer: true`
  we `fleet.yaml` (build zapisuje ich listę w `plugins/jarvo-zgody/prywatny-numer.json`; publiczna flota nie ma
  takiego agenta, dodaje go nakładka prywatna, [docs/FLEET.md](../docs/FLEET.md#agenci-biznesowi)).

Folder projektu to katalog startu czatu: `JARVO_FOLDER_PROJEKTU` albo `TERMINAL_CWD` (u pracownika karty: katalog
karty). Katalog domowy i korzeń dysku nie są folderem projektu: wtedy tryb projekt pyta o każdy zapis. Ścieżki Git Bash
`/c/...` znaczą `C:\...`, a `$HOME` i `~` w poleceniu mają na Windows postać `/c/Users/...` jak w Git Bash (także
w `sh -c "…"` i `eval`); na Windows i macOS porównanie jest bez wielkości liter; dowiązania, junction i `..` liczą się
po rozwiązaniu.

Bez człowieka (karta kanbana, rutyna, `-q`, podagent `delegate_task`, webhook i każda sesja, w której nikt nie
odpowie na prośbę) hak nigdy nie zwraca `approve`. Przechodzą zapisy w katalogu karty (`HERMES_KANBAN_WORKSPACE`),
w skarbcu (`JARVO_KNOWLEDGE_DIR`), w misjach (`JARVO_MISSIONS_DIR`) i to, co tryb przepuszcza bez pytania w folderze
projektu. Reszta zapisów to blokada z poradą (na karcie: `kanban_block(kind="needs_input")`), tak samo `execute_code`
i zmiany rutyn. Polecenia, których celów nie da się ustalić, zostają polityce Hermesa (`approvals.cron_mode`,
`single_query_mode`), poza kasowaniem rekurencyjnym albo wymuszonym (strażnik kasowania). Błąd wtyczki też kończy się
blokadą.

Wybór trybu: `/tryb` w sesji, potem `JARVO_TRYB_ZGOD` (`auto`, `projekt`, `pytaj`, `pelny`; ustawia `jarvo chat --tryb`),
potem plik profilu `<HERMES_HOME>/plugin-data/jarvo-zgody/stan.json` (zapisuje go `/tryb auto`, `/tryb pytaj` i `/tryb projekt`),
na końcu „auto”. Gdy plik profilu jest, ale nie da się go odczytać, działa ostatni znany tryb, a bez niego `pytaj`.
Trybu nie trzymamy w `approvals.mode`, bo wdrożenie nadpisuje `approvals`. Odpowiedź „zawsze”
zapisuje w `command_allowlist` wąski klucz `plugin_rule:jarvo-zgody:<narzędzie>:<odcisk folderu>:<skrót treści>`.

Testy: `tests/test_zgody*.py` (atrapa kontekstu wtyczki, bez Hermesa). Budowa i instalacja wtyczki we flocie
(`scripts/build.py`, instalator, `jarvo chat --tryb`) to etap E4.

## Strażnik kluczy

4.12 (właściciel: „ma być top tier security… jak ktoś weźmie telefon, to ma nie rozjebać serwera”). Wynik każdego
narzędzia idzie do dostawcy modelu, więc agent klucze UŻYWA, ale ich nie CZYTA. Strażnik działa przed wszystkim innym,
w każdym trybie i profilu, z człowiekiem, bez niego i pod YOLO, i zwraca `block` z radą jednym zdaniem: użyj klucza
bez wypisywania (`set -a; . plik.env; set +a; program` w tym samym poleceniu albo narzędzie, które samo bierze swój
klucz: ssh, git, gh, adb, `wgraj.py`), a właścicielowi podaj nazwę zmiennej, nie wartość; przy odczycie hurtowym
rada to wykluczenie (`--exclude=.env`, `--exclude-dir`, `file_glob`, rg pomija pliki ukryte). Log:
`jarvo-zgody: zablokowany odczyt klucza (narzędzie, program, rodzaj miejsca)`, bez argumentów.

Jedna lista miejsc poufnych: `zgody/plugin/klucze.py` (`KATALOGI_DOMU`, `NAZWY`, `SEJF`); nazwy dla panelu kopiuje
`_PLIK_POSWIADCZEN` w `hq/plugin/ochrona.py`, a `tests/test_zgody_klucze.py` sprawdza, że panel rozpoznaje każdy
przykład poufny. Poufne: `~/.ssh` (poza `config`, `known_hosts*`, `*.pub`), `~/.config/gh`, `~/.secrets`, `~/deploy3`,
`~/.vnc`, `~/.agy-konta`, `~/.local/share/keyrings`, `~/.gnupg`, sejf `<dane>/jarvo/konfig` (poza plikami ustawień
`*.json`, `*.yaml`, `*.md` bez słowa klucza w nazwie), w każdym miejscu `.env`, `.env.*` (poza `.env.example` i innymi
szablonami), `*.env`, `.envrc`, `auth.json`, `*.token`, `*-token`, `body_token`, `adbkey*`, `*.pem`, `*.key`, `*.jks`,
`*.keystore`, `*.p12`, `*.pfx`, `*.sekret`, `*.klucz`, `credentials*`, `.netrc`, `.git-credentials`, `.pypirc`,
`id_rsa`/`id_ed25519`…, `state.db` sesji, `Cookies`, `Login Data`, `Web Data` i `Local State` profilu przeglądarki.
Ścieżki po realpath (dowiązania, `..`, `~`, `$HOME`, względne od cwd).

| Zablokowane | Wolno |
|---|---|
| `read_file`, `patch` (poza V4A `*** Add File`), `search_files` z treścią w miejscu poufnym albo w drzewie z plikiem poufnym, który widzi rg; `send_message` z `MEDIA:` i `file://` w narzędziach przeglądarki | `search_files` po nazwach (`target=files`, `files_only`, `count`) i z `file_glob`, który pliki poufne wyklucza |
| wypisanie: `cat`, `head`, `tail`, `less`, `nl`, `tac`, `strings`, `xxd`, `od`, `base64`, `grep`/`rg`/`ag`, `sed`, `awk`, `cut`, `sort`, `diff`, `jq`, `sqlite3`, `openssl`, `dd if=`, `< plik`, `$(cat plik)` w argumencie | `grep -c`/`-q`/`-l`/`-L` (liczba albo nazwa pliku, nie wartość), `cut -d= -f1 plik.env` (same nazwy zmiennych), `test -f`, `ls`, `stat`, `chmod`, `wc` |
| kopia i wysyłka: `cp`/`mv`/`install` poza sejf, `scp`, `rsync`, `tar`, `zip`, `gzip`, `curl -d @`/`--data-binary @`/`-F pole=@`/`-T`, `wget --post-file`, `socat FILE:`, `nc < plik`, `git add`/`show`/`diff`/`log` pliku (także `HEAD:.env`), `git credential fill`, `gh auth token`, `secret-tool lookup` | zapis do sejfu (`write_file`, `>`, `>>`, heredoc, `cp nowy.env <dane>/jarvo/konfig/`), lokalna kopia drzewa projektu z `.env` (`cp -r`, `rsync` na tym komputerze), `gh auth login --with-token < plik` i podobne logowanie z wejścia |
| kod: `open()`, `read_text()`, `shutil.copy`, `dotenv_values` w `python -c`, heredocu i `execute_code`, `readFileSync` i podobne w `node -e`/`perl -e`/`ruby -e`, kod w linii poleceń z plikiem poufnym w argumentach | `load_dotenv`, `source plik.env`, `. plik.env`, `set -a`, `--env-file`, `export $(grep -v '^#' .env \| xargs)`, `X=$(cat token) program`, `source <(…)`, `ssh -i`, `ssh-add`, skrypty, które same czytają klucze |
| owijki i hurt: `sudo`, `env`, `nice`, `timeout`, `xargs` z jawnym plikiem, `bash -c`, `eval`, `$(…)`; glob (`~/.ssh/*`, `konfig/*.env`), `grep -r`, `find … -exec cat`, `cp -r`, `rsync`, `tar` po drzewie z miejscem poufnym bez `--exclude` | `~/.ssh/config`, `~/.ssh/*.pub`, `known_hosts`, `.env.example` |

**cmd i PowerShell**: `type`, `findstr`, `copy`, `xcopy`, `robocopy`, `certutil`, `Get-Content`, `Select-String`,
`Copy-Item`, `Compress-Archive`, metody .NET (`[IO.File]::ReadAllText`) i `iwr -InFile` mają te same granice co `cat` i
`cp`, także w zakodowanym poleceniu, po zmianie katalogu, ze zmienną i w pętli. Plik z potoku (`gci | gc`) albo
z nieznanej zmiennej liczy się jako poufny, gdy ten sam kod wskazuje miejsce poufne. Poufne są też `GitHub CLI`, `gcloud`
i Menedżer poświadczeń w `AppData`.

**Maskowanie wyników** (`klucze.py`; haki `transform_tool_result`, `transform_terminal_output` i middleware
`tool_execution`, który maskuje, zanim inne wtyczki dopiszą coś do wyniku): proces Hermesa wczytuje wartości z sejfu,
plików `.env` i `auth.json` danych Jarva i profili, tokenów w domu (`~/.phoneuse`, `~/.secrets`, `~/deploy3`,
`~/.config/gh`, `.git-credentials`, `.netrc`) i zmiennych z kluczami w swoim otoczeniu (co najmniej 12 znaków, bez
`true`, ścieżek, adresów bez hasła i nazw modeli), odświeża je po zmianie mtime albo rozmiaru i zamienia każde
wystąpienie, także w base64 (trzy przesunięcia), URL-encoded i z ucieczkami JSON, na `[klucz ukryty: NAZWA]`. Potem
wzorce: `redact_sensitive_text` Hermesa (teksty do 64 KB; dłuższe terminal i pliki Hermes redaguje sam), kopia
`SEKRETY` z `infra/komputer/zasady.py`, `Bearer`/`Basic` z tokenem, hasło w adresie, klucz PEM. Tekst JSON zostaje
poprawnym JSON-em, obrazy (`data:…;base64`, części `image_url`) i bajty bez zmian, a listy i słowniki są maskowane na
każdej głębokości. Gdy sejfu nie da się odczytać, działają wartości wczytane wcześniej i wzorce; napis, którego
maskowanie zawiodło, znika w całości (`[ukryte: maskowanie nie powiodło się]`), a reszta wyniku zostaje. Pomiar 4.12 na serwerze
floty: 200 KB i 150 wartości ok. 12 ms (tekst) i 14 ms (JSON terminala); test pilnuje progu 40 ms.

**Pomiar fałszywych blokad** (4.12, na sucho, dzienniki kart `kanban/logs` i `process-results`, bez `state.db`):
ostatnie 7 dni 809 poleceń (707 z kart, w dziennikach kart tylko pierwszy człon polecenia, 102 procesy w tle),
zablokowane 0. Cała historia: 10 924 polecenia, zablokowane 2 (obie blokady słuszne: `grep -rn` nazwy zmiennej po
katalogu profilu z `.env`, po nowemu `grep -c NAZWA plik.env`; `grep -rn` po całych danych Jarva razem z profilem
przeglądarki, po nowemu `--exclude-dir=komputer` albo rg). Wcześniejsze blokady `TOKEN=$(gh auth token …)` i lokalnego
`rsync -a` projektu z `.env` zniknęły po poprawce reguł (token do zmiennej i lokalna kopia drzewa to użycie).

**Czego ten strażnik nie zamyka** (wejście do następnego etapu, klatki Landlock): program albo skrypt, który sam
czyta plik i go wypisuje (`python3 skrypt.py`, `make`, skrypt zapisany chwilę wcześniej), ratuje tylko maskowanie po
wartości, a klucza SSH, ciasteczek i plików binarnych maskowanie po wartości nie zna; ścieżki, których nie widać
w poleceniu (zmienna z nieznaną wartością, `ls ~/.ssh | xargs cat`, `find | xargs`, ścieżka składana w kodzie
dynamicznie, dowiązanie twarde `ln .env x` i odczyt `x` w następnym poleceniu); wartości po `source` w powłoce
(`echo $KLUCZ`, `env`) spoza źródeł sejfu; kodowania inne niż base64, URL i JSON (hex, odwrócenie, podział na kawałki);
wyrocznia `grep -q`/`grep -c` zgadująca wartość znak po znaku; `git add -A` z nieignorowanym `.env`; narzędzia MCP
spoza listy, które czytają pliki. Pełną granicę daje dopiero izolacja procesu terminala (Landlock).

## Strażnik kasowania

Agent nigdy nie skasuje hurtem ani nie zniszczy danych właściciela. Strażnik działa przed resztą oceny, w każdym trybie:
z człowiekiem (pytaj, projekt), bez człowieka (karta, rutyna, `-q`, podagent) i pod YOLO. Zwraca `block`, nie
`approve`, więc nie omija go ani zgoda „zawsze”, ani `command_allowlist`, ani strażnik `approvals.mode: smart`.
Blokada trafia do logu (`jarvo-zgody: zablokowane kasowanie (…)`) i mówi agentowi, co zrobić zamiast: skasować
konkretne pliki po jawnej ścieżce, a całość zostawić właścicielowi (na karcie `kanban_block(kind="needs_input")`).

| Chronione | Czego nie wolno |
|---|---|
| katalog domowy, `~/dev`, `~/strony`, `~/jarvo-testy`, każde repozytorium git (katalog z `.git`; poza katalogami tymczasowymi i katalogami kart), skarbiec, misje, katalogi robocze kart | skasować miejsca w całości, jego zawartości (`rm -rf ~/dev/*`, `rsync --delete` do niego) ani katalogu nad nim; skasować `.git` repozytorium |
| `~/.ssh`, `~/.config`, `~/.phoneuse` | skasować cokolwiek w środku, także pojedynczy plik, ani opróżnić pliku |
| dane i kod Jarva (`~/.local/share/jarvo`, `HERMES_HOME`, `JARVO_ROOT`, kod Hermesa; poza skarbcem, misjami, katalogami kart i HOME terminala) | skasować drzewo w środku ani nadpisać pliku; usunąć pojedynczy plik (`rm`, `unlink`, `os.remove`) poza tymi miejscami i katalogami roboczymi profili (`cache`, `home`, `workspace`, `plans`, `sandboxes`, `audio_cache`, `image_cache`): 27.11 specjalista chciał tak usunąć bazę w profilu i czekał 300 s na zgodę |
| pliki startowe powłoki (`.bashrc`, `.gitconfig`…), pliki w `.git`, `config.yaml` Hermesa; pliki instrukcji (`AGENTS.md`, `SOUL.md`…) | usunąć (startowe) albo opróżnić (`> plik`, `truncate`, `dd of=`, `cp /dev/null`, `tee`, `write_file` z pustą treścią, `patch` usuwający całą treść, V4A `*** Delete File`) |

Rozpoznawane formy: `rm -r`/`-R`/`--recursive` i `-f` w każdej kolejności (także po celach), pod `sudo`, `env`,
`nice`, `timeout`, `command`, `xargs` i ze ścieżką programu (`/bin/rm`, `\rm`); `find … -delete` i `-exec rm` (bez
zawężenia nazwą, czasem albo rozmiarem; `-name '*'` to brak zawężenia); `shutil.rmtree`, `os.removedirs`,
`os.system` i `subprocess` w `python -c`, heredocu, here-stringu i `execute_code`; `fs.rmSync`, `rimraf`, `rmtree`
w `node`/`perl`/`ruby -e`; `bash -c`, `eval`, `$(…)`; `rsync --delete*`; `git clean -f`, `git reset --hard`,
`git push --force`/`-f`/`--mirror`/`+gałąź` w chronionym repozytorium (także `git -C`); `truncate`, `dd of=`, `mkfs`,
`wipefs`; wejście procesu w tle (`process_manage`). Kasowanie rekurencyjne albo wymuszone, którego celów nie da się
ustalić (zmienna, `$(…)`, pętla, `xargs`), też jest blokowane, z powodem w komunikacie. Zapisy z kodu w `bash -c`, `eval`
i heredocu powłoki mają te same granice co zapis wprost.

Ścieżki liczą się od katalogu, w którym program naprawdę rusza: `env -C`, `sudo -D`, `uv run --directory`, `poetry -C`,
a w Pythonie `os.chdir` i `cwd=`. Gdy tego katalogu nie widać, kasowanie względnej ścieżki jest blokowane.

Kod cmd i PowerShella ([plugin/windows.py](plugin/windows.py)) strażnik czyta zasadami tych powłok, na każdym systemie:
`Remove-Item` i skróty (`ri`, `rm`, `del`…), także z parametrem skróconym albo po dwukropku (`-Path:…`), `del` i `rd`
z opcjami osobno i sklejonymi (`rd/s/q`), kod z `cmd /c`, `powershell -Command`, `-EncodedCommand` i `iex`, bloki
`{ … }`, `try`, `ForEach-Object`, `if`, `for`, `call`, `start`, zmianę katalogu i nazwy z przecinkiem. `ri -l` w bashu to
dokumentacja Ruby, a `-WhatIf` niczego nie kasuje.

Wolno: sprzątać katalog karty i katalogi tymczasowe (także klony repozytoriów w nich), kasować wyniki budowania
w projekcie (`node_modules`, `dist`, `.svelte-kit`, `__pycache__`), podkatalogi i pojedyncze pliki w drzewie roboczym,
używać zawężonego `find` (np. `find . -name '*.pyc' -delete`), dopisywać (`>>`), kasować samo dowiązanie (`rm link`).
Repozytorium zagnieżdżone w kasowanym katalogu strażnik szuka w całym drzewie, do 6 s na wywołanie; katalogu
niesprawdzonego do końca nie przepuszcza i radzi kasować po podkatalogu.

## Strażnik pracowników kart

16.11 wtyczka odmówiła rozmowie `kanban_block` na karcie w pracy, więc Jarvo zabił jej pracownika poleceniem `kill`.
Dyspozytor kanbana uznaje zabitego pracownika za awarię („protocol violation”) i uruchamia kartę od nowa: trzy razy
z rzędu. Teraz, w każdym trybie (z człowiekiem, na karcie, w rutynie i pod YOLO), blokada bez pytania dla `kill`,
`pkill` i `killall`, które trafiają w:

- pracownika karty kanbana: linia poleceń `… chat -q "work kanban task <karta>"` (tak uruchamia go Hermes) albo
  `HERMES_KANBAN_TASK` w otoczeniu procesu Hermesa (Linux: `/proc`, macOS: `ps`); na Windows widać tylko nazwy
  i rodziców, więc chronione są `jarvo.exe`, `hermes.exe`, Python uruchomiony przez nie i przodkowie agenta;
- proces Hermesa, w którym działa wtyczka (rozmowa, brama, sam pracownik karty);
- wszystkie procesy (`kill -1`) albo grupę procesów z pracownikiem (`kill -- -PGID`);
- cel albo wzorzec, w którym widać `kanban`, `hermes`, numer karty (`t_` + 8 znaków) albo `$PPID` (`kill $(pgrep -f
  'work kanban task')`, `pgrep -f kanban | xargs kill`, `pkill -f hermes_cli`).

`pkill` i `killall` sprawdzamy na żywej tablicy procesów jak one same (nazwa albo z `-f` cała linia, `-x`, `-i`,
`-v`, `-P`, `-g`; `killall -r`, `-I`). Formy jak u strażnika kasowania: owijki (`sudo`, `nice`, `env`), `bash -c`,
`$(…)`, `xargs`, `python -c` i `execute_code` z `os.kill`/`os.killpg`, wejście procesu w tle. `taskkill` i `Stop-Process`
(`spps`, `kill` w PowerShellu) mają te same granice, także z nazwą po dwukropku, w filtrze i z numerem z `tasklist` albo
`Get-Process` (potok, pętla, zmienna).

Rada w blokadzie: na karcie `kanban_block(kind="needs_input", reason="…")` albo `kanban_complete(summary="…")`;
w rozmowie `kanban_block(task_id="<karta>", reason="…")`, po którym pracownika zamyka sam dyspozytor
(`reap_terminal_workers`). Dlatego rozmowa może zrobić `kanban_block` na karcie `running` (zatrzymanie;
komentarz z rozmowy nie dociera do pracownika karty tego samego profilu). Kartę w toku zamyka wyłącznie jej
pracownik. Własne procesy (nagrywanie, serwer, `kill %1`, `kill -0`) wolno zatrzymać jak dotąd.

## Decyzja właściciela tylko z cytatem

16.11 Jarvo napisał w komentarzu karty „Decyzja Jarva: zaznaczyć NDA”, a 27 minut później w raporcie misji „decyzja
właściciela z 23:15”, choć właściciel nic wtedy nie napisał. Teraz, w każdym trybie, blokada z radą, gdy tekst
przypisuje decyzję właścicielowi („decyzja / zgoda / polecenie / wybór właściciela” albo „użytkownika”, „właściciel
zdecydował / zgodził się / zatwierdził / wybrał / kazał / polecił / zlecił / potwierdził / pozwolił”, „owner decided”)
bez jego słów w cudzysłowie („…”) i godziny albo daty w tym samym akapicie (do 300 znaków od przypisania):

- tekst narzędzi kanbana: `kanban_comment` (body), `kanban_block` i `kanban_request_changes` (reason),
  `kanban_complete` (summary, result), `kanban_request_review` (summary), `kanban_create` (title, body),
  `kanban_heartbeat` (note);
- nowe linie `write_file` i `patch` w misjach (`MISSION.md`, plik zleceń inżyniera floty, raporty) i w skarbcu; linia, która już
  była w pliku, nie blokuje poprawki obok niej.

Przechodzi: `decyzja właściciela (16.11 23:15): „tak, zaznacz NDA”`, linia `ZGODA WŁAŚCICIELA` z cytatem i datą,
„decyzja Jarva: …”, prośba o decyzję, pytanie i przeczenie („potrzebna decyzja właściciela”, „czekam na decyzję
właściciela”, „czy właściciel zatwierdził”, „bez zgody właściciela”). Rada w blokadzie: cytat z czasem albo „decyzja
Jarva: …”, a gdy potrzebne jest „tak” właściciela, pytanie (na karcie `kanban_block(kind="needs_input")`).

## Strażnik nagrywania ekranu

Surowe nagrywanie ekranu (`ffmpeg`/`avconv` z `-f x11grab`, `gdigrab`, `avfoundation`, `kmsgrab`, `fbdev`, a także
`ddagrab`, `ximagesrc`, `wf-recorder`, `recordmydesktop`, `byzanz-record`, `simplescreenrecorder`, `vokoscreen`, `kazam`)
w terminalu, procesie w tle i `execute_code` to `block` w każdym trybie, z człowiekiem, bez niego i pod YOLO.
Komunikat kieruje do `nagraj.py` ze skilla `praca-na-ekranie` (`start "<krok>"`, `stop`, `film`): krótkie odcinki
udanych kroków, koniec nagrywania przy pierwszej odmowie Komputera albo bez ruchu na ekranie. Powód: 16.11 Jarvo
nagrywał pulpit surowym `ffmpeg -f x11grab` przez ~20 min, w kółko tę samą nieudaną weryfikację, choć sam pracował już
na telefonie. Blokada trafia do logu (`jarvo-zgody: zablokowane surowe nagrywanie ekranu (…)`).
