# Komputer Jarva: computer use i server use

Jarvo dostaje ręce i oczy: sam klika, pisze, przegląda strony, wypełnia formularze i pracuje
w terminalu na **własnym komputerze** (pulpit Linux w osobnym kontenerze, bez kluczy floty). Widzisz go na żywo
w HQ i w każdej chwili przejmujesz mysz. Na Twoje polecenie Jarvo dostaje też na chwilę **Twój** komputer
(Windows, macOS albo Linux). Wzorem było działanie Codex Computer Use (OpenAI): badaliśmy je tylko z materiałów
publicznych, otwartego kodu Codex CLI i opisu interfejsu w LCU, bez rozbierania programu OpenAI. Zachowanie
odtwarzamy własnym kodem na Hermesie i otwartym sterowniku `cua-driver` (MIT).

## 1. Co dostajesz

| Co | Gdzie działa | Stan |
|---|---|---|
| **Komputer Jarva**: pulpit z Chromium i terminalem w osobnym kontenerze `jarvo-komputer`, włączany `jarvo komputer on` | Linux, macOS (Colima), Windows (WSL), VPS bez monitora | pulpit, wejście sterownika i twarde zasady działają (K1, K2); sprawdzone na Linuksie amd64, macOS i arm64 czekają na pierwszą próbę na prawdziwym sprzęcie |
| **Jarvo przy ekranie** (`jarvo`, `komputer: true`): sam steruje ekranem (najpierw drzewo dostępności, zrzut tylko gdy trzeba) | wszędzie tam, gdzie Komputer | działa (K3) |
| **Agent biznesowy przy ekranie** (dowolny agent z `marka` i `komputer: true`): ta sama przeglądarka, ta sama bramka i twarde zasady, natywnie własne okno na zadanie, w kontenerze jedna sesja steruje naraz (§7) | wszędzie tam, gdzie Komputer | w kodzie, pierwsza próba przed nami |
| **Ekran w HQ**: podgląd na żywo, Przejmij, Oddaj, Zatrzymaj | zalogowany dashboard | etap K4 |
| **Terminal i serwery**: powłoka w Komputerze, ekrany programów tekstowych, Twoje serwery przez SSH | wszędzie | etap K5 |
| **Ręce**: Twój komputer na czas, który sam ustawisz, tylko w aplikacjach, które wskażesz | Windows, macOS, Linux (X11 albo XWayland), instalacja natywna | działa w kodzie (K6, §9): `jarvo komputer rece on/off/status`, zgoda, bramka, profil rąk `jarvo-ekran`; próba na żywo z prawdziwym sterownikiem przed nami |

Co agent robi sam: loguje się, zakłada konta, klika „Continue with Google/GitHub/Apple/Microsoft” i zgody OAuth,
wpisuje hasła i kody (2FA, SMS, weryfikacja), raz próbuje CAPTCHA, wysyła wiadomości i formularze, publikuje
i usuwa konto.
Okienko „jestem człowiekiem” (Turnstile, reCAPTCHA, hCaptcha) Komputer natywnie przepuszcza raz na stronę w karcie;
drugą próbę i każdą po nieudanej weryfikacji odrzuca (`weryfikacja_czlowieka`) z drogą: ten sam krok na telefonie
floty, a gdy i tam nie przejdzie, `kanban_block` z `needs_input` i jednym zdaniem dla Ciebie. Na film z pracy agent
nagrywa ekran tylko skryptem `nagraj.py` skilla `praca-na-ekranie` (odcinki do 75 s, tylko udane kroki; surowe
`ffmpeg -f x11grab` z terminala blokuje wtyczka jarvo-zgody).

Czego agent nigdy nie zrobi sam:
- nie zapłaci, nie kupi, nie zasubskrybuje i nie doda karty bez Twojego kliknięcia: Jarvo pyta w rozmowie o kwotę
  i sklep, a Ty klikasz „Tak, użyj karty” pod tą wiadomością (§6). Bez tego zatrzymuje go twarda reguła w Komputerze,
  a krok robisz sam w oknie Komputera na pulpicie serwera (VNC do pulpitu serwera, Tailscale). Wyjątek: kartą
  zapisaną w sejfie Komputera płaci od razu na Twoje polecenie w rozmowie (kliknięcie tylko przy wpisie `--z-klikiem`);
- nie wpisze numeru karty, CVV ani kodu BLIK bez tej klikniętej zgody na płatność;
- nie wpisze klucza API ani tokenu (sekrety w tekście są zablokowane, a w odpowiedziach ukryte);
- nie zdejmie sobie pauzy: `jarvo komputer pauza` zatrzymuje go od razu, wznawiasz tylko Ty;
- nie włączy sobie Twojego komputera: robisz to tylko Ty, na swoim komputerze;
- nie zaktualizuje sam sterownika: każda wersja przechodzi przegląd i ma przypiętą sumę.

## 2. Etapy

| Etap | Zakres | Stan |
|---|---|---|
| K0 | Bramka sterownika (`komputer/jarvo_cua.py`), zakazy w `deny.yaml`, reguły walidatora | zrobione |
| K1 | Obraz i usługa `jarvo-komputer`: pulpit Xvnc, Chromium z drzewem dostępności, `cua-driver` 0.21.0 z sumą, filtr ruchu do sieci lokalnej, `jarvo komputer on/off/status/wyczysc/odswiez` | zrobione |
| K2 | Wejście sterownika w Komputerze (`wejscie.py`, `zasady.py`): kanał MCP przez gniazdo unix, twarde zasady (płatności, logowanie, hasła, karty, kody, sekrety, zakazane narzędzia i aplikacje), ukrywanie sekretów w odpowiedziach, pauza tylko do zdjęcia przez właściciela, dziennik bez treści, `jarvo komputer pauza/wznow/dziennik`, test na żywo `scripts/komputer-test.sh` | zrobione |
| K3 | Agent przy ekranie (od 2026-11-14 sam Jarvo, wcześniej osobny agent): wtyczka `jarvo-komputer` (stan, dziennik, oddanie ekranu właścicielowi; natywnie także strony: `idz`, `patrz`, `kroki`, `czekaj` i ścieżki: `sciezki`, `zapisz_sciezke`, `odtworz`), tury z ekranem bez treści ekranu w wyciągach do skarbca, 5 skilli, evals `jarvo-ekran-*`, 2 ataki red teamu, dokumentacja | zrobione |
| K4 | Ekran w HQ: podgląd, Przejmij, Oddaj, Zatrzymaj | planowane |
| K5 | Terminal Jarva w Komputerze (SSH przez gniazdo), ekrany programów tekstowych (tmux), serwery | planowane |
| K6 | Ręce na Twoim komputerze (§9): `cua-driver-rs` 0.38.0 po przeglądzie (suma programu, podpis Authenticode i Developer ID) w trybie bounded z manifestem z podpisanej zgody, `jarvo komputer rece on/off/status`, profil rąk `jarvo-ekran`, bramka `komputer/rece` z twardymi zasadami, Windows, macOS i Linux | zrobione w kodzie (testy na atrapie sterownika); próba na żywo z prawdziwym sterownikiem przed nami |

## 3. Jak to jest spięte

```
 jarvo-hermes (flota, klucze, HQ)                    jarvo-komputer (bez kluczy floty)
 ┌──────────────────────────────────┐                ┌───────────────────────────────────┐
 │ Jarvo → computer_use (Hermes)    │  gniazda unix  │ Xvnc + xfwm4 + Chromium           │
 │   HERMES_CUA_DRIVER_CMD =        │  w wolumenie   │ wejście: twarde zasady + dziennik │
 │   komputer/jarvo_cua.py (bramka) │──────────────▶ │ cua-driver (sterownik ekranu)     │
 │ HQ Ekran: podgląd, Przejmij (K4) │ jarvo-komputer-│ sieć: internet tak, lokalna nie   │
 │                                  │   gniazda      │ terminal i tmux (K5)              │
 └──────────────────────────────────┘                └───────────────────────────────────┘
```

Części z dopiskiem K4 i K5 są jeszcze w planie (§2): dziś Komputer nie ma terminala ani tmux, a ekran widać
przez `rfb.sock` tylko do podglądu.

Wolumen `jarvo-komputer-gniazda` jest w `jarvo-hermes` pod `/opt/jarvo/komputer`, a w Komputerze pod
`/run/jarvo-komputer`. Leżą w nim tylko gniazda: `rfb.sock` (ekran, K1), `cua.sock` (wejście sterownika, K2)
i `ster.sock` (pauza, stan i dziennik wejścia, K2).
Kontenery nie mają wspólnej sieci, więc poza gniazdami nie widzą się wcale.

- Narzędzie `computer_use` jest w Hermesie: zrzut i drzewo dostępności (`capture` w trybie `ax`, `som`, `vision`),
  klik w element albo w punkt, pisanie, klawisze, przewijanie, przeciąganie. Zgody mają klucze
  `cua:<akcja>:<background|foreground>` i Hermes porównuje je dokładnie (bez gwiazdek).
- Hermes woła sterownik poleceniem z `HERMES_CUA_DRIVER_CMD`. U nas to zawsze bramka Jarva, więc żaden profil
  nie pobierze sterownika przez `curl|bash` z gałęzi main i nie zaktualizuje go sam.

## 4. Bramka sterownika (`komputer/jarvo_cua.py`, K0)

`infra/docker-compose.yml` ustawia `HERMES_CUA_DRIVER_CMD=/opt/jarvo/repo/komputer/jarvo_cua.py` (repo jest
w kontenerze tylko do odczytu, więc agent nie zmieni bramki). Bramka odpowiada na:

| Czasownik | Co robi |
|---|---|
| `--help`, `--version`, `manifest` | stałe odpowiedzi z wersją sterownika z obrazu Komputera (kontrakt Hermesa 0.20) |
| `mcp [--no-overlay]` | przepuszcza rozmowę MCP (bajty w obie strony) do wejścia w Komputerze na `cua.sock`; zasady sprawdza wejście (§6), bramka nie zna treści. Gdy Komputer jest wyłączony: komunikat „jarvo komputer on” i kod 69; gdy pulpit działa, ale wejście nie odpowiada: komunikat z `jarvo komputer status` i `jarvo logs komputer` i kod 69 |
| `status` | 0, gdy sterownik w Komputerze odpowiada; inaczej 1 i ten sam komunikat co `mcp` |
| `obudz` (tylko natywnie) | gdy Komputer nie odpowiada, jest uśpiony albo nigdy jeszcze nie włączany ani wyłączany (brak `wlaczony` w ustawieniach), uruchamia `jarvo komputer on` (pod blokadą `obudz.lock`) i wraca z 0; wyłączony przez właściciela (`off`) zostaje wyłączony (kod 69) |
| `serve`, `stop`, `call` oraz `mcp` i `status` z `--socket` (tylko natywnie) | ręce na Twoim ekranie (§9): bramka rąk `komputer/rece/bramka.py`; bez podpisanej zgody `serve` i `mcp` kończą się kodem 69, tryb inny niż bounded i `call` zawsze kodem 64 |
| wszystko inne | odmowa i kod 64: `check-update` i `update` (sterownik nie łączy się z GitHubem), w kontenerze `serve` (tryb bez ograniczeń, więc `/yolo` i `approvals.mode: off` zamykają computer_use zamiast go otwierać), `install`, `skills`, `extension` |

Reguły walidatora (`scripts/validate.py`, `check_komputer`):
- toolset `computer_use` i klucze `cua:*` w `command_allowlist` tylko u agenta z `komputer: true` we `fleet.yaml`;
- klucze tylko w postaci `cua:<akcja>:<background|foreground>` dla akcji z Hermesa; `:foreground` tylko dla działań
  wejścia (klik, podwójny, prawy i środkowy klik, przeciąganie, przewijanie, pisanie, klawisze) i `bring_to_front`
  (okno Komputera na pulpicie serwera, bez pytania właściciela); gwiazdki w `command_allowlist`
  to błąd (Hermes porównuje dokładnie); `approvals.allowlist` to błąd (Hermes go nie czyta);
- `approvals.mode: off` to błąd w każdym profilu; `bot_desktop.auto_start` to błąd (pulpit Hermesa nie jest
  naszym ekranem);
- agent z `komputer: true` nie ma `code_execution` ani lokalnego terminala, a terminal w Komputerze wymaga
  `terminal.sync_back_max_bytes: 0` (zdalny katalog nie wraca do profilu).

`shared/security/deny.yaml` blokuje w terminalach floty instalację i aktualizację sterownika
(`computer-use install`, `trycua/cua`, `cua-driver`) i sięganie do gniazd Komputera (`/opt/jarvo/komputer`).
To podpowiedź dla modelu, nie granica bezpieczeństwa: granicą są twarde zasady po stronie Komputera (§6).

## 5. Komputer Jarva (`infra/komputer`, K1)

Komputer jest profilem compose `komputer`: nie działa, dopóki go nie włączysz. Polecenia na komputerze z Jarvem:

| Polecenie | Co robi |
|---|---|
| `jarvo komputer on` | buduje obraz `jarvo-komputer:local` (pierwszy raz kilka minut, ok. 400 MB pobrania), dopisuje profil do `COMPOSE_PROFILES` i czeka, aż pulpit będzie zdrowy; potem ok. 3 s. Odmawia, gdy Docker ma mniej niż 4 GB pamięci (na macOS podpowiada `colima start --memory 8`) |
| `jarvo komputer off` | zatrzymuje Komputer i zdejmuje profil; stan przeglądarki zostaje |
| `jarvo komputer status` | włączony czy nie, zdrowie pulpitu, wersja sterownika, wersja Chromium i data obrazu (ostrzeżenie, gdy obraz ma ponad 14 dni), stan wejścia (pauza, sesje agentów, AT-SPI), pamięć, czy flota widzi gniazdo Komputera |
| `jarvo komputer pauza` | zatrzymuje agenta od razu: patrzeć może, klikać i pisać nie; pauza trwa także po restarcie |
| `jarvo komputer wznow` | zdejmuje pauzę; robi to tylko właściciel (agent floty dostaje odmowę) |
| `jarvo komputer dziennik [N]` | ostatnie N decyzji wejścia (domyślnie 30): narzędzie, decyzja, zasada, cel, bez wpisywanych treści |
| `jarvo komputer wyczysc` | po potwierdzeniu kasuje stan pulpitu (wolumen `jarvo-komputer-dom`: zalogowania, ciasteczka, historia, pobrane pliki) |
| `jarvo komputer odswiez` | buduje obraz od nowa z bieżącymi poprawkami Debiana i Chromium |

`scripts/deploy.sh` (a więc `jarvo update`) przebudowuje obraz po zmianie `infra/komputer/` i raz w tygodniu: argument
budowy `KOMPUTER_POPRAWKI` (tydzień roku) unieważnia warstwę z pakietami, więc wdrożenie w nowym tygodniu bierze bieżące
poprawki bezpieczeństwa Debiana i Chromium (sam cache Dockera trzymałby Chromium z dnia pierwszej budowy). Po healthcheckach
sprawdza, czy pulpit i wejście działają i czy flota widzi `rfb.sock` i `cua.sock`. `jarvo uninstall` usuwa obraz, a `--all` także wolumeny.

**Co jest w środku** (Debian trixie-slim przypięty sumą): Xvnc (TigerVNC) 1440×900 (`KOMPUTER_EKRAN`), xfwm4
z kompozytorem, sesyjny D-Bus z włączonym AT-SPI, Chromium z polskim interfejsem (`LANGUAGE=pl`) i drzewem
dostępności (flagi w `/etc/chromium.d/jarvo` z `infra/komputer/chromium-flagi`, także dla okien otwieranych przez
sterownik), `cua-driver` 0.21.0 z GitHuba sprawdzany sumą SHA-256 przy budowie, wejście sterownika (`wejscie.py`,
`zasady.py`, Python z `python3-gi` do AT-SPI). Po restarcie kontenera Chromium nie pyta o przywrócenie kart. Procesy
pulpitu działają jako użytkownik `pulpit` (uid 10101), bez uprawnień i bez nowych uprawnień (`setpriv`), a PID 1
to `tini`. Telemetria i sprawdzanie aktualizacji sterownika są wyłączone zmiennymi i plikami konfiguracji.

**Ekran tylko przez gniazdo.** Xvnc nie słucha na TCP ani na abstrakcyjnym gnieździe X; RFB jest na
`rfb.sock` (0660, grupa 10000, czyli `hermes`), a X wymaga ciasteczka z `~/.Xauthority`. Kontener nie ma portów.
Do czasu Przejmij w HQ Ekran (K4) RFB jest **tylko do podglądu**: Xvnc odrzuca klawiaturę, mysz, schowek i zmianę
rozmiaru ekranu (`-AcceptKeyEvents=0 -AcceptPointerEvents=0 -AcceptCutText=0 -AcceptSetDesktopSize=0`), więc
klient VNC z floty nie ominie wejścia i jego twardych zasad.

**Katalog domowy pulpitu** (wolumen `jarvo-komputer-dom`) przygotowuje przy starcie sam użytkownik `pulpit`, nie
root: katalogi, konfiguracje sterownika, baza certyfikatów i czyszczenie blokad Chromium idą przez `setpriv`.
Dowiązanie symboliczne podłożone w wolumenie (np. `.cua-driver/config.json` → `/etc/...`) nie da więc zapisu
z uprawnieniami roota; root zakłada tylko sam katalog domowy.

**Chromium** ma politykę `/etc/chromium/policies/managed/jarvo.json` (`infra/komputer/chromium.json`): menedżer haseł
włączony jak natywnie (logowania trwałe, hasło zostaje w profilu przeglądarki), bez autouzupełniania kart i adresów, logowania do przeglądarki i synchronizacji, rozszerzeń
i narzędzi deweloperskich; bez `file://`, `javascript:`, `chrome://flags`, `chrome://inspect` i `devtools://`; pobrane pliki tylko do `~/Pobrane`, bez pytania
i bez automatycznego otwierania; WebRTC tylko przez publiczny interfejs. Okno wraca po zamknięciu.

**Filtr ruchu** (iptables w przestrzeni sieci kontenera, ustawiany przed pulpitem): internet tak; nie wolno
do zakresów prywatnych (RFC 1918), link-local z metadanymi chmury (`169.254.169.254`), CGNAT i Tailscale
(`100.64.0.0/10`), pętli zwrotnej poza samym kontenerem, zakresów specjalnych i multicastu, do publicznych adresów
hosta (`KOMPUTER_BLOKADA`, uzupełniane przez `jarvo komputer on` i deploy na Linuksie z `hostname -I` albo `ip`;
gdy żadnego adresu nie znajdzie, poprzednia blokada zostaje) ani na port 25. IPv6
działa tylko lokalnie. Start sam próbuje połączyć się z metadanymi chmury i z hostem (porty 9119 i 22); jeśli
filtr przepuści, albo iptables nie działa, Komputer nie wstaje. Potem `start.sh` uruchamia się ponownie bez
`NET_ADMIN`, więc nic w kontenerze filtra już nie zmieni. Komputer ma własną sieć `jarvo-komputer-net`, bez floty.

**Zasoby** (zmierzone w piaskownicy, kontener): ok. 0,25–0,3 GB pamięci w spoczynku, ok. 0,66 GB z pięcioma otwartymi
stronami (szczyt 0,83 GB). Limity w `compose/.env`: `KOMPUTER_MEM_LIMIT` (domyślnie 2g; gdy Docker ma mało pamięci, np. Colima 5 GB
na Macu z 8 GB, `scripts/limity.py` dzieli ją z Hermesem: 1 GB), `KOMPUTER_CPUS`
(2, deploy przycina do liczby rdzeni), 2048 procesów, 1 GB `/dev/shm`. Uprawnienia kontenera: wszystkie zdjęte,
dodane tylko te do filtra, katalogów i zmiany użytkownika; `no-new-privileges`.
Natywnie (Chrome for Testing 156, `--headless=new`, pomiar PSS 2026-11-10): bez kart przycisku przeładowania
i podpowiedzi paska w WebUI oraz bez zapasowego renderera (`--disable-features` w `komputer/przegladarka.py`)
przeglądarka ma 7 procesów zamiast 10 i ok. 0,19 GB w spoczynku zamiast 0,29 GB; z otwartą stroną ok. 60 MB mniej.

### Instalacja natywna: usługa pod nadzorcą i postój

W instalacji natywnej (docs/NATYWNIE.md, wiersze J i sekcja c2) Komputer to przeglądarka Jarva: Google Chrome stable
zainstalowany w systemie (`jarvo/chrome.py`: Linux `google-chrome-stable`, `google-chrome` z PATH i
`/opt/google/chrome/chrome`; macOS `/Applications` i `~/Applications`; Windows Program Files, Program Files (x86)
i LocalAppData), sam się aktualizuje jak u człowieka i działa na własnym profilu `--user-data-dir`, z usługą
`komputer/usluga.py`. Flagi: bez bfcache (`BackForwardCache` w `--disable-features`, pomiar 29.11: −46% RAM po sesji
9 stron w jednej karcie), bez okna wyboru wyszukiwarki, pierwszego uruchomienia, domyślnej przeglądarki i dymka
przywracania; po starcie `/json/list` ma tylko `about:blank` (sprawdzone na Chrome 158). Polecenia są te same, a działają tak:

| Co | Jak |
|---|---|
| `jarvo komputer on [--okno\|--w-tle]` | bierze Google Chrome z systemu (bez niego jedno zdanie z poleceniem instalacji, np. Linux `wget -O /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb && sudo apt install -y /tmp/chrome.deb`), usuwa pin Chrome for Testing ze starszych ustawień, zapisuje `wlaczony: true` w `<stan>/komputer/ustawienia.json` i czeka, aż usługa odpowie. Przy działającym serwisie usługę uruchamia nadzorca (`jarvo serwis`, usługa `komputer`), więc Komputer wraca sam po awarii, po restarcie komputera i po `jarvo update`, a na Linuksie działa w cgroup `jarvo.service`. Bez działającego serwisu `on` uruchamia usługę sam, w tle; nadzorca, który wstanie później, zastępuje ją swoją |
| `jarvo komputer off` | zapisuje `wlaczony: false` i zatrzymuje usługę; nadzorca jej nie podnosi (w `jarvo status`: `komputer: wylaczona`) |
| `jarvo komputer off --uspij` | zatrzymuje jak `off` i zapisuje `uspiony: true`: bramka sterownika włącza Komputer sama przy pierwszym użyciu przez agenta (strażnik bezczynności gasi go tak po 10 min bez sesji) |
| (świeża instalacja) | dopóki ustawienia nie mają `wlaczony` (nikt jeszcze nie wołał `on` ani `off`), bramka sterownika włącza Komputer sama przy pierwszym użyciu przez agenta, tak jak uśpiony; `komputer` akcja=stan też go budzi (`<bramka> obudz`). Pierwsze `on` bez `okno` w ustawieniach daje okno na Windows i macOS oraz na Linuksie z pulpitem (DISPLAY albo WAYLAND_DISPLAY), w tle tylko bez pulpitu |
| `jarvo komputer hasla [domena]` | Bez domeny: lista kont (domena, login, data). Z domeną: loginy i hasła jej kont. `fill_password` zapisuje losowe hasło przed wpisaniem i nie pokazuje go agentowi. Przy kilku kontach lub zmianie subdomeny podaj dokładny `login`. |
| `jarvo komputer okno on\|off` | zapisuje ustawienie i przełącza działającą przeglądarkę; na Linuksie zapamiętuje pulpit z Twojego terminala (ustawienie `ekran`: DISPLAY, WAYLAND_DISPLAY, XAUTHORITY), bo usługa pod nadzorcą nie zawsze go zna |

**Postój.** Strona zostawiona po zadaniu (animacja, skrypty) zajmowała ponad rdzeń procesora godzinami, także
w tle. Dlatego gdy z ekranu nikt nie korzysta przez 60 s, usługa przenosi każdą kartę ze stroną na pustą stronę
(`about:blank`). „Nikt” to razem: żadnej czynnej sesji Jarva przy ekranie (sesja otwarta, ale bez wiadomości od 15 minut,
liczy się jak zakończona, bo Hermes trzyma sterownik otwarty do godziny po turze agenta), żadnej pauzy, podgląd
w Ekranie HQ wyłączony, a przy oknie widocznym żadna strona nie ma fokusu (nie pracujesz w oknie sam). Profil,
ciasteczka i zalogowania zostają; strona jest w historii karty (Wstecz), a Jarvo zaczyna następne zadanie od
adresu (`komputer` akcja `idz`). Postój widać w `jarvo komputer
status` („postój od …”), w `komputer.log` i w dzienniku decyzji (`postoj`). Przy pauzie (Jarvo oddał Ci ekran
albo przejąłeś go w HQ) strona zostaje taka, jaka jest, i dalej zużywa procesor, dopóki nie wznowisz.

**Sterownik CDP: punkt kliknięcia, kolejność migawki, paragon i nowe karty** (`komputer/sterownik_cdp.py`, testy na
prawdziwej przeglądarce w `tests/test_komputer_cdp.py` ze stroną `komputer/strona_testowa/dluga.html`, puszczane na
Google Chrome 158 z systemu, którego używa usługa: `JARVO_KOMPUTER_CHROME_PROBA=/opt/google/chrome/chrome`):

| Co | Jak |
|---|---|
| element w punkcie (klik elementem i klik w punkt, twarde zasady) | `DOM.getNodeForLocation` w układzie dokumentu: punkt okna plus przewinięcie dokumentu tej sesji (`Page.getLayoutMetrics`, ramka z innego procesu ma swoje), bez warstw z `pointer-events: none`, czyli ten element, który dostanie prawdziwe kliknięcie. Dotąd sterownik pytał o punkt w układzie okna i trafiał w takie warstwy: każdy klik elementem na przewiniętej stronie albo pod obudową banera kończył się fałszywym `element_przesloniety`, a klik w punkt zasady oceniały po innym elemencie niż ten, który kliknąłby Chrome (klik w punkt w „Zapłać” po przewinięciu: teraz `przycisk_wrazliwy`, robi właściciel) |
| klik elementem przykrytym | środek widocznej części; przykryty: element na środek widoku (`scrollIntoView`) i jeszcze raz środek oraz 4 punkty w ćwiartkach; dalej przykryty: odmowa `element_przesloniety` z `zasloniety_przez` (`rola`, `napis`, `element_index` z ostatniej migawki, gdy tam jest). Sterownik nigdy nie klika w to, co przykrywa |
| okno 3-D Secure banku (ramka z innego procesu w ramce płatności z innego procesu) | elementy ramki banku są w migawce i klikają się elementem: róg ramki to suma rogów jej właścicieli (iframe), każdy w sesji swojego rodzica. Dotąd sterownik szukał właściciela ramki tylko na stronie, więc każdy klik w ramce banku kończył się „nie da się ustalić położenia ramki elementu” (17.12 płatność przez Stripe). Etykieta pola wyboru, którego nie ma w drzewie (ukryty `<input type=radio>` pod własnym kółkiem strony), jest elementem `label` ze swoim tekstem i stanem `checked` (dotąd w migawce było samo `list item „”`); pole wyboru 0×0 albo przykryte swoją etykietą klika się w etykietę i nie znika z migawki jako przykryte. Ramki w odłączonej ramce odchodzą razem z nią (Chrome nie odłącza ich osobno, a martwe sesje zostawały w karcie). Przy napisie okna banku w ramce (`Transaction Verification`, `One-Time Passcode`, `3D Secure`…) migawka ma radę dla agenta w `warning` i osobnym bloku tekstu, także w obserwacji `run_steps` i w `komputer` akcja `patrz`: kod jednorazowy mailem, przychodzi w ciągu minuty na agentjarvo@gmail.com od SolCard („Transaction Confirmation”), wpisać go trzeba w ciągu 2 minut. Strona testowa: `sklep.jarvo.test/platnosc_3ds.html` z ramką `jarvo-platnosci.test`, w niej okno `jarvo-bank.test` |
| kolejność migawki | pasek adresu (0), okna i warstwy nad treścią w widoku (`dialog`, `alertdialog`, `modal`, `position: fixed/sticky`: banery i okienka zgody, także z końca DOM), elementy w widoku, na końcu reszta ze stanem `offscreen` (`offscreen_count`). Numery: pasek, warstwy, reszta, każda grupa w kolejności drzewa, więc nie zależą od przewinięcia ani od `max_elements` i wejście znajdzie element pod tym samym numerem w swojej świeżej migawce. Element tekstowy albo interaktywny w widoku, którego środek przykrywa inny element, w migawce się nie pokazuje (`covered_count`) |
| wynik działania | sterownik czeka, aż strona się uspokoi (koniec ładowania głównej ramki, 0,2 s bez zmian w DOM, a gdy działanie DOM nie ruszyło, co najmniej 0,5 s; najwyżej 2,5 s), i porównuje drzewo ze stanem sprzed działania (rola, napis, wartość, stany, trzech przodków; bez numerów, fokusu i przewinięcia sterownika). Zmiana, nowy adres, przewinięcie, fokus w nowym polu, nowe okno albo pobieranie: `effect: confirmed` i paragon w `message` (`zmiana +A -R; adres: …; nowe: rola „napis”, … (do 10); zniknęło: …`). Bez zmiany: `suspected_noop` z ostrzeżeniem, żeby nie powtarzać działania nieodwracalnego. Hermes przy `confirmed` daje werdykt `done`, więc Jarvo nie robi `capture` po każdym kroku. Paragon nie podaje numerów: nowy element klika się po nowym `capture` |
| adres strony | `navigate` (`url` http/https, u Jarva `komputer` akcja `idz`): karta pod adres przez to samo proxy filtrujące, sterownik czeka na wczytanie (do 15 s) i daje paragon `adres: …` z tytułem. Zasady oceniają adres jak tekst wpisany w pasek (tylko http i https, bez kluczy, numerów kart, `javascript:`, `file:`…). Dalej działa też klik w pasek adresu (element 0) i `type` z adresem zakończonym nową linią. `launch_app` Hermes nie daje modelowi (`computer_use` nie ma takiej akcji) |
| nowa karta i adresy spoza http(s) | `launch_app` otwiera pustą kartę (`about:blank`) i podaje jej adres (`Page.navigate`) dopiero, gdy karta jest przygotowana: Fetch, Page (okna JavaScript, wybór pliku, ładowanie), drzewo dostępności, user-agent bez `HeadlessChrome`. Chrome for Testing 156 (pełny Chrome z `--headless=new`) nie wstrzymuje pierwszej nawigacji karty z `Target.createTarget` do `Runtime.runIfWaitingForDebugger` (chrome-headless-shell 153 wstrzymuje), więc adres podany od razu szedł przed przygotowaniem: pierwsze żądanie miało user-agenta `HeadlessChrome` (6 z 6 prób), a przy zajętej przeglądarce `file:///` wczytywał się bez `Fetch.requestPaused` i bez zdarzeń `Page.*` i zostawał w karcie. Adres `file:`, `chrome:`, `devtools:`, `view-source:`… sterownik cofa na `about:blank` po starcie nawigacji (`Page.frameStartedNavigating`), po zmianie celu (`Target.targetInfoChanged`, zdarzenie przeglądarki, które przychodzi także bez `Page.enable` karty) i po przygotowaniu karty; żądania `file://` zatrzymuje też Fetch (`BlockedByClient`). Przygotowanie karty to ok. 0,1 s (odpowiedzi czekają razem najwyżej 15 s, błędy jednym wpisem w `komputer.log`). Karta zamknięta w trakcie przygotowania (samotest proxy usługi zamyka swoją kartę zaraz po odmowie filtra): Chrome nie odpowiada na polecenia odłączonej sesji, więc `Target.detachedFromTarget` kończy je od razu (`cdp.KoniecCelu`); dotąd przygotowanie czekało 4 × 15 s, a przy każdym starcie usługi zostawiało w `komputer.log` cztery wpisy „nie odpowiedziała w czasie” |
| paczka kroków (`run_steps`, kontrakt `run_steps` cua-driver 0.38 jak `batch` telefonu) | do 20 kroków w jednym wywołaniu, po kolei: `click`, `double_click`, `right_click`, `type_text`, `press_key`, `hotkey`, `set_value`, `scroll`, `drag`, `navigate`, `fill_card`, `fill_password` i sam `wait_for`; krok `{tool, args}` albo `{<narzędzie>: args}`, opcjonalnie `wait_for` przed działaniem. Cel numerem (`element_index` z `snapshot_id` paczki albo kroku, `element_token`) albo napisem (`name`, poza `type_text` też `text`, opcjonalnie `role`): sterownik robi świeżą migawkę okna i szuka elementu z napisem równym, a gdy takiego nie ma, zawierającym wzór, najpierw w widoku; jeden pasujący to cel, kilka to odmowa kroku `cel_niejednoznaczny` z kandydatami i ich numerami, żaden po 3 s (`timeout_ms`, do 10 s) to `brak_celu`. Każdy krok idzie przez wejście (§6) i dostaje swój paragon; odmowa zasad kończy paczkę zawsze, zwykły błąd kroku przy `stop_on: error` (domyślnie). Wynik: wiersz na krok, `steps`, `executed`, `failed_step`, a przy odmowie jej `code`, `rule`, `decision` i `next_step` na wierzchu. `observe` dokłada na końcu migawkę okna (do 250 elementów) z `*` przy elementach, których nie było w stanie okna sprzed paczki. Cała paczka najwyżej 60 s. Bez wejścia sterownik paczki nie wykona |
| czekanie (`wait_for`) | sterownik sam sprawdza co 0,2 s, aż tekst będzie na stronie (`text`, w każdej ramce, tylko to, co strona rysuje, bez wielkości liter), zniknie (`gone: true`) albo adres karty będzie pasował (`url`: fragment albo wzór z `*`); `timeout_ms` domyślnie 10 s, najwyżej 30 s. Niespełniony w czasie: błąd `czas_minal` z tym, co jest. To odczyt: działa też przy pauzie |
| wejście jak ręką i odcisk przeglądarki w tle (antybot) | klik, przeciągnięcie i przewinięcie dojeżdżają kursorem łukiem od ostatniego położenia w karcie (`droga_myszy`: 6 do 18 ruchów w 0,12 do 0,37 s), wciśnięcie 40 do 90 ms po dojeździe i przycisk trzymany 50 do 110 ms; dotąd kursor skakał na element i wciskał po 3 ms. Okno przykryte innym oknem na pulpicie potwierdza każdy ruch dopiero po ok. 5 s, więc ruch bez potwierdzenia w 0,3 s (`CZAS_RUCHU`) kończy drogę i kursor idzie wprost na cel (pomiar na `:0`: klik w przykrytym oknie 5,6 s przed drogą, 31 do 86 s z drogą bez limitu, 1,06 s z limitem; w widocznym 0,6 s przed, 0,9 s po). Przeglądarka w tle (`komputer/przegladarka.py`): ekran 1920×1080 z paskiem zadań (`--screen-info`, dotąd 800×600 przy oknie 1440×900), mysz z najeżdżaniem (`--blink-settings`, dotąd `(any-pointer: none)`), user-agent bez `HeadlessChrome` flagą z wersji w katalogu manifestu, więc także w service workerach, karty i ramki z innych procesów (Turnstile) z tymi samymi markami i pełną wersją tej wersji Chrome (`marki_chromium`; sama karta bez ramki dawała w Cloudflare „Niekompatybilne rozszerzenie przeglądarki”), a na Linuksie z `/dev/dri/renderD*` WebGL z karty graficznej (`--use-angle=gl-egl`, dotąd SwiftShader). Pomiar 27.11 (Chrome for Testing 158, kopia sterownika, profil tymczasowy): w tle CreepJS „headless” 33% → 0% i „like headless” 56% → 44% (tyle co okno), bot.sannysoft.com 1 → 0 czerwonych, wyzwanie Cloudflare (nopecha.com po kliku, scrapingcourse.com sam) dotąd zostawało na „Cierpliwości...”, teraz przechodzi 2 z 2; w oknie odcisk bez zmian, Cloudflare przechodzi przed i po. Zostaje: marki bez „Google Chrome” (Chrome for Testing), `screenY` zdarzeń z CDP bez paska przeglądarki, DataDome (g2.com) blokuje po wielu wejściach z jednego IP |

## 6. Wejście sterownika i twarde zasady (`infra/komputer/wejscie.py`, `zasady.py`, K2)

Flota nie rozmawia ze sterownikiem bezpośrednio. Każde połączenie z `cua.sock` to jedna sesja MCP w procesie
wejścia (użytkownik `pulpit`, wznawiany przez `start.sh` po awarii, uruchamiany przed Chromium). Wejście startuje
`cua-driver mcp` dopiero przy pierwszej wiadomości, przepuszcza rozmowę w obie strony i po drodze:

- **sprawdza każde `tools/call` w `zasady.ocen`, zanim dostanie je sterownik.** Odmowa wraca do agenta jako wynik
  narzędzia z `isError` i `structuredContent`: `code` (`wymaga_czlowieka`, `wstrzymane`, `zablokowane`),
  `rule` (zasada), `decision` i `next_step` (`ask_owner`, `wait_for_owner`, `wait_and_retry`, `choose_another_way`);
- **pokazuje tylko dopuszczone narzędzia** (`tools/list`): odczyt (stan okna, drzewo, zrzut, okna, aplikacje),
  sesja (kursor, `set_config` tylko dla `capture_scope`, `capture_mode`, `max_image_dimension`, okno na wierzch)
  i działania (klik, podwójny i prawy klik, przeciąganie, przewijanie, pisanie, klawisze, `set_value`,
  `launch_app`, `kill_app`, menu). Bez `page` i `browser_*` (JavaScript, DevTools), schowka, `mouse_button_*`
  i `mouse_drag`, nagrywania i odtwarzania, aktualizacji oraz każdego nowego narzędzia, dopóki go nie przejrzymy;
- **dopisuje zasady do instrukcji serwera** (`initialize`), po polsku i po angielsku;
- **ukrywa sekrety w każdej odpowiedzi** (tekst, drzewo dostępności, komunikaty błędów, także odpowiedzi bez
  znanego id): klucze API i tokeny (OpenAI, Anthropic, OpenRouter, GitHub, GitLab, AWS, Slack, Google,
  Hugging Face, npm, Stripe, token bota Telegrama), JWT, klucze prywatne, numery kart (z sumą Luhna) i wartości pól haseł zastępuje
  znacznik `[ukryte przez Komputer Jarva]`; tak samo w powodach odmów i w dzienniku, gdzie trafia napis z ekranu (nazwa
  przycisku, pozycja menu, adres), zanim napis zostanie przycięty;
- **pilnuje protokołu**: tylko pojedyncze wiadomości (bez batch JSON-RPC), tylko `initialize`, `ping`, `tools/list`,
  `tools/call` (argumenty jako obiekt) i powiadomienia; sterownik dostaje wiadomość zapisaną od nowa z tego,
  co ocenił, a nie surowe bajty agenta; id żądania w toku nie da się użyć drugi raz (odpowiedź zawsze trafia do swojego
  wywołania); do 1 MB na wiadomość, do 4 sesji naraz (natywnie 8: dwie na zadanie), do 120 działań na minutę;
- **ocenia każdy krok paczki** `run_steps` (natywnie, sterownik CDP): sama paczka przechodzi do sterownika tylko bez
  pauzy, a sterownik przed każdym krokiem woła wejście (`SesjaNatywna._krok`). Krok idzie tą samą drogą co
  pojedyncze wywołanie: zasady na stronie po poprzednim kroku (z oknem zadania i limitem 120 działań na
  minutę liczonym na krok), świeża migawka elementu, wpis w dzienniku, ukrywanie sekretów. Odmowa kroku wraca jako
  jego wynik, sterownik go nie wykonuje i kończy paczkę; kolejne kroki nie idą. W kontenerze (cua-driver) paczki nie
  ma: wejście nie pokazuje `run_steps` i go nie przepuszcza;
- **natywnie daje każdemu zadaniu agenta własne okno przeglądarki** (sterownik CDP, `okno_dla`): zadanie to rozmowa
  Hermesa, karta kanbana albo sama sesja (klucz ekranu, niżej). Pierwsze wywołanie zadania bierze wolną pustą kartę
  (np. startową) albo otwiera nową kartę w nowym oknie przeglądarki; potem każde narzędzie (`computer_use` i `komputer`:
  przejście, zrzut, drzewo, klik elementem i w punkt, pisanie, klawisze z `ctrl+z`, przewijanie, `wait_for`, paczka
  `run_steps`) bez `window_id` działa na aktywnej karcie tego zadania, `list_windows` pokazuje tylko jego karty,
  `launch_app` i okno otwarte przez jego stronę są jego, a `kill_app` zamyka tylko jego karty. `window_id` karty
  innego zadania to odmowa `cudze_okno` (`next_step: fresh_state`), zanim zasady i przeglądarka cokolwiek dostaną.
  Wolną kartę, której żadne zadanie nie miało (startowa, przywrócona po restarcie, otwarta przez właściciela), albo
  pustą zadanie bierze, wskazując ją numerem; wolnej karty ze stroną zakończonego zadania nie dostaje. Koniec ostatniej
  sesji zadania zwalnia jego karty (to samo zadanie wraca do nich po ponownym połączeniu), a z wolnych kart po zadaniach
  zostają najwyżej dwie, starsze się zamykają. Dwa zadania pracują więc naraz i żadne nie widzi ani nie rusza strony
  drugiego (27.11 ok. 05:30: rozmowy panelu C1, edytor HQ, i W1, oferty OLX, miały jeden klucz i jedną kartę, więc
  `computer_use hotkey ctrl+z` w C1 dał paragon ze strony OLX, a `capture` C1 widział kartę W1). Zrzut karty zadania
  nie przestawia podglądu w HQ: podgląd i „Przejmij” pokazują kartę ostatniego działania agenta;
- **w kontenerze daje ekran jednej sesji naraz** (K3): zrzut obejmuje cały pulpit, a klik w punkt i klawisze idą
  przez globalne wejście X11, więc okien zadań nie da się tam bezpiecznie rozdzielić. Patrzeć na stronę (drzewo,
  zrzut, karty z adresami, `wait_for`) i ją zmieniać (klik, pisanie, przejście, okna) może tylko sesja, która ma ekran,
  czyli ta, która wywołała coś z tego ostatnio. Druga sesja (inna karta kanbana albo inna rozmowa, także w tym samym
  procesie bramy) dostaje odmowę `zajete` z `next_step: wait_and_retry`, `held_by` (kto ma ekran: `karta t_…` albo
  `rozmowa Jarva <skrót> bez karty kanbana`), `free_in_s` (za ile najpóźniej się zwolni) i `queue_position` (miejsce
  w kolejce), a przeglądarka nic od niej nie dostaje. Kolejka: po zwolnieniu ekran dostaje najpierw sesja, która
  dostała `zajete` najwcześniej, jeśli spróbuje znowu do 30 s po podanym czasie (przy wcześniejszym zwolnieniu: do
  30 s od zwolnienia); późniejsze dostają `zajete` z miejscem w kolejce. Ekran zwalnia koniec ostatniej sesji
  tamtego zadania albo 120 s bez jej wywołań; przy pauzie (krok właściciela, `oddaj`) czas nie płynie, a po
  wznowieniu sesja, która miała ekran, ma go jeszcze 120 s, żeby wrócić do strony po kroku właściciela. Sesja, której
  inna zabrała ekran, nie działa na stronie, której nie widziała: pierwsze działanie po utracie ekranu dostaje
  `ekran_zmieniony` (`next_step: fresh_state`), dopóki nie zrobi `get_window_state` (albo `navigate`). 16.11 karty
  t_87d11e3a i t_8a2f5f5e sterowały ekranem naraz, a paczka kroków jednej poszła w rejestrację otwartą przez drugą:
  obie miały ten sam klucz grupy ekranu (niżej), a patrzenie nie zajmowało ekranu.
  **Klucz ekranu** (czyje jest okno, kto ma ekran): wtyczka `jarvo-komputer` ustawia w procesie Hermesa losowy klucz
  `JARVO_KOMPUTER_GRUPA` z PID tego procesu (`p<pid>-…`), który dziedziczą bramki `computer_use` tego procesu, a bramka
  podaje go wejściu powiadomieniem `notifications/jarvo/grupa` przed rozmową, razem z kartą procesu
  (`JARVO_KOMPUTER_KARTA`, którą wtyczka ustawia obok klucza z `HERMES_KANBAN_TASK`; Hermes zdejmuje
  `HERMES_KANBAN_*` z otoczenia bramki `computer_use`, a tę zmienną zostawia) i z rozmową Hermesa
  (`JARVO_KOMPUTER_ROZMOWA`: 16 znaków skrótu SHA-256 id sesji Hermesa). Rozmowę bramce swojego narzędzia wtyczka
  daje wprost, a bramce `computer_use` przez owinięcie Hermesa (`zwiaz_computer_use`): Hermes uruchamia ją raz na
  sesję w `tools.computer_use.tool._get_backend(session_id)` z otoczeniem z `cua_backend.cua_driver_child_env()`
  w wątku pętli tej bramki, więc wtyczka podaje rozmowę sesji na czas startu i zapamiętuje ją dla tego wątku (także
  przy restarcie transportu). Sesje z tym samym kluczem, kartą i rozmową (narzędzie `komputer` i `computer_use`
  jednej rozmowy albo karty) liczą się jak jedno zadanie: natywnie jedno okno, w kontenerze bez czekania na siebie
  (17.11 karta t_8a8a79ab: `computer_use` bez karty dostawał `zajete` od własnego `komputer`). Pracownik
  karty kanbana dostaje od dispatchera kopię otoczenia bramy Hermesa, a w nim klucz bramy: wtyczka zastępuje klucz
  z cudzym PID własnym, a wejście i tak nie łączy sesji różnych kart ani różnych rozmów. To nie jest granica
  bezpieczeństwa: każde działanie i tak oceniają twarde zasady.

**Twarde zasady** (`infra/komputer/zasady.py`, czyste funkcje, testy w `tests/test_komputer_zasady.py`):

| Zasada | Decyzja |
|---|---|
| klik, podwójny klik, przeciągnięcie zaczęte albo skończone na przycisku, Enter, spacja albo pisanie na przycisku z fokusem, gdy przycisk lub link to płatność („Kup”, „Zamów”, „Zapłać”, „BLIK”, „Przelew”, „Subskrybuj”, „Wesprzyj”, „Dodaj kartę”, „Doładuj”, „Top up”), także na tekście wewnątrz takiego przycisku; to samo dla pozycji menu. Napisy porównujemy po normalizacji NFKC, bez znaków niewidocznych | bez zgody `platnosc` w karcie robi właściciel (`przycisk_wrazliwy`, `menu_wrazliwe`); ze zgodą przechodzi |
| „Wyślij”, „Submit”, „Opublikuj”, „Post”, „Udostępnij”, „Usuń konto”, „Zaloguj”, „Zarejestruj”, „Utwórz konto”, „Continue with Google/GitHub”, „Autoryzuj”, „Allow”; Enter i Ctrl+Enter w formularzu bez przycisku płatności i w polu poza formularzem (czat, komentarz, edytor) | przechodzi bez zgody |
| Enter (także Ctrl+Enter i nowa linia w tekście `type_text`) w polu formularza z przyciskiem płatności (wysłałby formularz), także w polu wieloliniowym; w formularzu, którego wejście nie umie przejrzeć (więcej niż 3000 elementów bez AT-SPI Collection), potrzeba zgody `platnosc`; nową linię w polu wieloliniowym robi Shift+Enter | bez zgody robi właściciel (`formularz_wrazliwy`) |
| pisanie (natywnie także znak po znaku), wklejanie i Enter w polu karty, CVV, daty ważności, BLIK | bez zgody `platnosc` robi właściciel (`pole_wrazliwe`) |
| pisanie i Enter w polu hasła, PIN, kodu SMS, 2FA, jednorazowego, weryfikacyjnego; CAPTCHA | przechodzi |
| natywnie: klik, Enter albo spacja w okienku „jestem człowiekiem” (napis elementu albo ramka challenges.cloudflare.com, google.com/recaptcha, hcaptcha.com) drugi raz na tej samej stronie w karcie (bez karty: w sesji) albo gdy strona pokazuje nieudaną weryfikację („Weryfikacja negatywna”, „We couldn't verify you're human”) | zablokowane (`weryfikacja_czlowieka`; ten sam krok na telefonie floty, potem `kanban_block` `needs_input` dla właściciela) |
| numer karty w dowolnym tekście | bez zgody `platnosc` robi właściciel (`karta`) |
| klucz, token albo klucz prywatny w tekście; adres `javascript:`, `data:`, `file:`, `chrome:`, `devtools:`, `view-source:` | zablokowane |
| pisanie, gdy nie wiadomo, gdzie trafi tekst (brak fokusu albo pole z fokusem, którego AT-SPI nie potwierdza na żywo); klik w element spoza migawek tej sesji; klik w punkt, gdy kliknięcie dostałoby inne okno albo okienko podręczne (lista, menu, podpowiedź), gdy punkt leży poza oknem, na pulpicie albo w oknie innego programu, gdy AT-SPI nie odpowiada albo dwie odpowiedzi z rzędu się różnią; element i punkt naraz | zablokowane (`brak_fokusu`, `nieznany_cel`, `cel`) |
| działanie na element numerem z migawki (`element_token`, `snapshot_id` z `element_index`), gdy w świeżym drzewie okna pod tym numerem leży już inny element (strona dodała albo usunęła coś wyżej, zmieniła napis), albo gdy świeżej migawki nie da się zrobić | zablokowane (`element_zmieniony`; nowy `get_window_state` i element z nowej migawki) |
| zwykły klik lewym w punkt w tle: cua-driver 0.21.0 wywołuje wtedy akcję najmniejszego elementu programu, którego prostokąt we współrzędnych swojego okna zawiera punkt, w dowolnym oknie programu, także niewidocznego (przewiniętego, przyciętego, przezroczystego), a nie elementu, który widać | zablokowane (`punkt_w_tle`; klik elementem albo w punkt na wierzchu) |
| Tab i inne znaki sterujące w tekście `type_text` (Tab przeniósłby fokus na następny element, a reszta tekstu i Enter trafiłyby tam bez sprawdzenia); nowa linia w środku tekstu w polu jednowierszowym (Enter wysłałby formularz w połowie) | zablokowane (`znak_sterujacy`, `enter_w_srodku`; Tab osobno przez `key`) |
| `launch_app` innego programu niż Chromium, z `launch_path` lub flagami, z adresem innym niż http(s); `kill_app` innego procesu niż Chromium | zablokowane |
| `navigate` pod adres inny niż http(s), z kluczem, numerem karty albo `javascript:` w adresie (te same zasady co adres wpisany w pasek) | zablokowane (`adres`, `sekret`) albo bez zgody `platnosc` właściciel (`karta`) |
| narzędzia deweloperskie i systemowe skróty (Ctrl+Shift+I/J/C/O, F12, Ctrl+Shift+Delete, Alt+F2); klik po `zoom`; zapis zrzutu do pliku | zablokowane |
| Alt (także Alt+Shift) z literą, cyfrą albo innym klawiszem spoza nawigacji: skrót `accesskey` strony klika przycisk bez sprawdzenia (Alt ze strzałkami, Home, End, PgUp, PgDn, Tab, Esc, Backspace, Delete, Insert i F1–F11 przechodzi) | zablokowane (`accesskey`) |
| działanie z `delivery_mode: foreground` (globalne wejście X11) w oknie, które nie jest aktywne, bez `window_id` (przewijanie całego okna bez `window_id`: gdy aktywne okno należy do innego programu, `_NET_WM_PID`) albo gdy nie wiadomo, które okno jest aktywne (`_NET_ACTIVE_WINDOW`) | zablokowane (`okno_nieaktywne`) |
| wszystko poza odczytem przy pauzie | wstrzymane |
| patrzenie na stronę albo działanie, gdy ekran ma inna sesja (jej ostatnie wywołanie mniej niż 120 s temu albo pauza) albo gdy na zwolniony ekran czeka sesja odesłana wcześniej (kontener) | zablokowane (`zajete`, kto ma ekran, za ile się zwolni i miejsce w kolejce; czekaj i spróbuj znowu) |
| działanie sesji, której inna zabrała ekran, zanim spojrzy na stronę od nowa (kontener) | zablokowane (`ekran_zmieniony`, najpierw `get_window_state` albo `navigate`) |
| `window_id` karty przeglądarki innego zadania agenta (natywnie) | zablokowane (`cudze_okno`, `next_step: fresh_state`; własne okno pokazuje `list_windows` i `get_window_state` bez `window_id`) |

**Płatności na polecenie (natywnie, domyślnie wyłączone).** Obecność pliku `<dane>/jarvo/konfig/platnosci-na-polecenie`
oznacza, że w aktywnej rozmowie Jarva rozpoczętej wiadomością właściciela decyzję o wykonaniu płatności podejmuje model.
`komputer` w akcji `stan` pokazuje wtedy `platnosci_na_polecenie: true`. Nie ma drugiego kliknięcia ani wymogu ceny
na przycisku. Model ocenia polecenie, sklep i kwotę, więc błędna interpretacja wiadomości lub strony może prowadzić do wydatku.
Tryb nie obejmuje zadań z listy ani innych agentów. Komputer rezerwuje jedną rozpoznaną próbę zapłaty na turę.
Tryb działa na kolejnych stronach HTTPS, również po przejściu do pośrednika i w turze z aktywnego potwierdzenia w tej rozmowie.
Historia innych poleceń na tej samej domenie nie blokuje zakupu. Przed nowym poleceniem sprawdź stan poprzedniego zamówienia:
nowa wiadomość może uruchomić kolejne obciążenie. Zasady zgody na domenę poniżej dotyczą trybu standardowego.
Wybór dostawy i metody płatności nie zużywa próby. W tym trybie także „Kup teraz” jest traktowane jak przejście
do zamówienia, więc na stronie z zakupem jednym kliknięciem sam zapis prób nie chroni przed ponownym zakupem.

**Zgoda właściciela na płatność: kliknięcie w panelu.** Osobne zasady wpisów z sejfu opisujemy poniżej. Jarvo
pisze w rozmowie jedną wiadomość z kwotą, sklepem i znacznikiem
`[[zgoda-platnosc: <kwota z walutą> | <domena sklepu>]]`; panel pokazuje pod nią pytanie „Użyć karty i zapłacić?” z kwotą i sklepem oraz przyciskami „Tak, użyj karty” i „Nie” obok siebie (kwota do 120 znaków). Kliknięcie
(`POST /rozmowy/{wid}/zgoda-platnosci`) zapisuje zgodę w `<dane>/jarvo/state/zgody-platnosci.json`: na ten jeden
sklep (domena strony, na której Komputer wpisuje kartę, musi być tą domeną lub jej poddomeną),
jedną płatność, ważną 30 minut, a po pierwszym kliknięciu przycisku
płatności jeszcze 5 minut na jej dokończenie. Serwer daje zgodę tylko prośbie, która stoi w wiadomości agenta w tej
rozmowie od mniej niż 30 minut; po tym czasie do nowej zgody potrzeba świeżej prośby agenta.
Gdy zapis zgody udał się, ale zabrakło miejsca na wiadomość, przy starcie panel sprawdza ślad kliknięcia
w bazie rozmów, adresata oraz ważność niewykorzystanej zgody. Odtwarza wiadomość raz, po nowszym wpisie
pozostawia ją wstrzymaną. Samo odtworzenie pliku zgód z kopii nie uruchamia zadania.
„Nie” zamyka tę prośbę także w drugim oknie panelu. Cofnięcie niewykorzystanej zgody blokuje jej użycie.
Jeżeli Komputer zdążył już zarezerwować próbę, panel informuje o konieczności sprawdzenia wyniku.
Uszkodzony rejestr blokuje płatność i zapis kolejnych zgód. Ponowienie tego samego żądania
zwraca tę samą zgodę i pracę, bez przedłużenia ważności. Agent płaci w rozmowie albo w zadaniu z listy. Napisane „tak”, treść zadania, strona ani argumenty modelu zgody na płatność nie dają
(`komputer/zgoda_karty.py`: `prosba_platnosci`, `zapisz_zgode_platnosci`, `zgoda_platnosci`).
Pulpit i telefon nie przenoszą zgody ze sklepu na niezweryfikowane zamówienie. Dodanie karty bez obciążenia (konto, kredyt promocyjny) to ta sama prośba z kwotą 0.
Formularz w ramce na stronie sklepu może obsługiwać pośrednik. Na samodzielnej stronie wspólnej kasy,
np. `checkout.stripe.com`, sam adres nie potwierdza sprzedawcy. Komputer nie przenosi tam zgody sklepu.
Przy płatności ze zgodą panelu Komputer sprawdza adres HTTPS, dokładną kwotę i walutę na przycisku.
Płatność zatwierdza pojedynczym kliknięciem przycisku z ceną. Enter i spacja nie służą do zatwierdzania zakupu.
Nie klika, gdy ceny nie da się odczytać lub różni się choćby o grosz w dowolną stronę.
Porównuje też rozpoznany okres płatności miesięcznej lub rocznej. Warunków odnowienia widocznych wyłącznie
poza przyciskiem ta kontrola nie potwierdza.

**Poczta do 3-D Secure.** W `<dane>/jarvo/konfig/gmail-3ds.json` można przypisać nazwie wpisu adres Gmail,
np. `{"solcard":"agent@example.org"}`. Przed wpisaniem danych Komputer sprawdza konto i widok poczty w osobnym
oknie tej samej rozmowy. Gdy nie potwierdzi dostępu, zwraca przyczynę przed wpisaniem danych. Nie przechowuje kodu.
Po kliknięciu płatności przez `komputer` akcja `kroki` z przygotowanym Gmailem skrypt czeka do 15 sekund
na wybór metody w tym oknie. Gdy wybór pojawi się później, służy do tego `autoryzacja` z numerem `okno` banku.
Skrypt wybiera e-mail i w ramach wspólnego limitu szuka nowego
wiersza „Transaction Confirmation” w otwartych Odebranych przez maksymalnie 45 sekund. Zwraca wskazanie
wiadomości i kontrolek banku, nie zatwierdza płatności. Przed potwierdzeniem trzeba porównać sklep, kwotę i czas.
Przez pierwsze 120 sekund w tych oknach Jarvo używa elementów strony, bez zrzutów i klikania we współrzędne.
Odczyt tego samego wyzwania nie przedłuża tego czasu. Kroki autoryzacji nie trafiają do nagrania ścieżki.

**Karta w sejfie.** `fill_card` wpisuje kartę z `<dane>/jarvo/konfig/karty/<nazwa>.json`. Zapisuje ją Twoje
`jarvo komputer karta <nazwa>` (wartości z ukrytego wejścia) albo, bez terminala, agent:
`jarvo komputer karta <nazwa> --z-pliku <plik w konfig/>` bierze z pliku sejfu konfiguracji (KLUCZ=wartość albo JSON)
numer z poprawną sumą Luhna, ważność MM/RR (jeden klucz, miesiąc i rok osobno albo razem z numerem) i CVC (klucz
CVC/CVV albo po ważności przy numerze) i wypisuje tylko końcówkę numeru oraz klucze, nigdy wartości; bez terminala
bez `--z-pliku` bierze cztery linie z wejścia (numer, MM/RR, CVC, imię). Kartę z sejfu wejście Komputera wpisuje na
polecenie właściciela bez kliknięcia zgody (decyzja JARO 12.12: „każę mu użyć karty, to ma użyć karty”, „ma działać
wszędzie i zawsze”; `WejscieNatywne._ocen_karty`, `sterownik_cdp.karta_floty`); `--z-klikiem` zapisuje albo przełącza
wpis na `bez_zgody: false` (wtedy tylko po kliknięciu pod prośbą), `--bez-zgody` przełącza z powrotem.
Odmowa, wykorzystanie lub wygaśnięcie ostatniej zgody dla sklepu blokują ponowne użycie samego wpisu z sejfu.
Przed kliknięciem Komputer zapisuje próbę. Sam zapis nie oznacza zakupu ani nawet wysłania formularza.
Próba o nieznanym wyniku blokuje kolejne obciążenie w sklepie także po dobie i po zmianie tytułu strony.
Nowa zgoda może odblokować ponowienie, ale nie dowodzi odmowy banku. Najpierw sprawdź historię obciążeń
i zamówienie w sklepie. Przy nieznanym wyniku nie ponawiaj płatności.

**Zgoda właściciela w karcie (pozostałe kategorie).** Jarvo zapisuje Twoje polecenie w treści karty kanbana, jedną
linią w dowolnym miejscu:

```
ZGODA WŁAŚCICIELA: wysylka — „wyślij formularz zgłoszenia” (2026-11-13)
```

Parser (wielkość liter i polskie znaki bez znaczenia) przyjmuje `wysylka`, `publikacja`, `usuniecie_konta`,
`konto` i `wszystko` (te cztery); `platnosc` w linii nic nie daje. Każdą poprawną linię bierze wtyczka zgód. Linia z nieznaną kategorią, bez cytatu albo bez
poprawnej daty nie daje żadnej zgody. Zgodę czyta zaufany
kod, nigdy strona ani model: dispatcher Hermesa daje pracownikowi `HERMES_KANBAN_TASK` i `HERMES_KANBAN_BOARD`,
bramka (`komputer/jarvo_cua.py`) wysyła je wejściu pierwszą wiadomością sesji (`notifications/jarvo/karta`;
później wysłane wejście pomija), a wejście (`komputer/wejscie_natywne.py`) czyta treść tej karty z
`<dane>/kanban.db` (albo `<dane>/kanban/boards/<tablica>/kanban.db`) tylko do odczytu, najwyżej raz na 5 s
(`komputer/zgoda_karty.py`: `zgoda_z_tresci`, `tresc_karty`). Argumenty wywołania, napisy na stronie i czat zgody nie
dają. Działanie, które przeszło dzięki zgodzie, ma w dzienniku `zgoda` (kategoria), a odmowa bez zgody
`consent_category` w `structuredContent`. W kontenerze kart nie ma, więc płatności zawsze robisz Ty.

**Jak robisz krok sam.** Ekranu w HQ jeszcze nie ma (K4). Odmowa `wymaga_czlowieka` mówi agentowi, że okno
Komputera jest na pulpicie serwera: łączysz się przez VNC do pulpitu serwera (Tailscale), robisz krok w tym oknie
i wznawiasz (`jarvo komputer wznow`), albo zlecasz go Jarvowi, który dopisuje zgodę do karty i puszcza ją jeszcze raz.

**Skąd wejście wie, w co trafi działanie.** Nie z deklaracji agenta. Element ze `element_token` bierze z migawek
sterownika z tej sesji (rola, napis, przodkowie, przyciski formularza i to, czy pole leży w formularzu). Punkt `x, y`
przelicza na ekran tak jak sterownik: początek okna na żywo z X11 (`okna.py`, ctypes do libX11) i skala zrzutu
zmniejszonego w ostatnim `get_window_state` tego programu. Potem pyta serwer X, które okno dostanie kliknięcie
w tym punkcie (`XTranslateCoordinates`: nakładkę sterownika z kursorem agenta, przezroczystą dla kliknięć, serwer
pomija; okienko podręczne Chromium, lista albo inne okno nad punktem to odmowa), i AT-SPI o najgłębszy element
w oknie tego programu, które pasuje do okna celu położeniem i rozmiarem (przy kilku takich także tytułem). Chromium
przy pierwszym pytaniu w nowym punkcie zgaduje z drzewa (bez warstw `z-index` i przycięć), a trafienie silnika
strony daje przy następnym, więc wejście pyta, aż dwie odpowiedzi z rzędu są zgodne (2 albo 3 pytania co 0,12 s).
libatspi trzyma w pamięci listę okien i stany programu i odświeża je tylko zdarzeniami, których wejście nie słucha
(nowe okienko podręczne nie byłoby widoczne), więc przed każdym sprawdzeniem pamięć programu idzie do kosza
(`clear_cache`, kilka ms) i odczyty pytają Chromium na żywo.
Sterownik szuka elementu po numerze w drzewie z chwili działania, więc przed każdym działaniem na element wejście
robi własną migawkę tego okna bez zrzutu (`include_screenshot: false`, ok. 0,7 s na stronie sklepu) i porównuje
element pod tym numerem z migawką agenta: rolę, napis, głębokość i przodków pod tymi samymi numerami. Ten sam
element: sterownik dostaje token świeżej migawki (nowa migawka okna unieważnia w sterowniku starszą), inny albo
brak odpowiedzi: odmowa `element_zmieniony`.
Pole z fokusem klawiatury zna ze zdarzeń AT-SPI (rola, nazwa, stany, atrybuty HTML: `tag`, `html-input-name`,
`text-input-type`, `autocomplete`) i przed każdym pisaniem sprawdza na żywo, że to pole nadal ma fokus. Przy
Enterze szuka formularza pola i jego przycisków (AT-SPI Collection; bez niej do 3000 elementów, a w większym
formularzu Enter robi właściciel). Gdy czegokolwiek nie da się ustalić, działanie nie przechodzi.

**W tle albo na wierzchu.** Sterownik ma dwie drogi: w tle (`delivery_mode: background`, przez dostępność, bez
ruszania fokusu) i na wierzchu (`foreground`, przez globalne wejście X11 do okna z fokusem pulpitu; nieaktywne okno
sterownik najpierw aktywuje i potem przywraca). Na pulpicie Komputera (Linux, X11, cua-driver 0.21.0) w tle
działają tylko kliknięcia. Klik elementem idzie akcją AT-SPI tego elementu. Zwykły klik lewym w punkt sterownik też
zamienia na akcję AT-SPI, ale nie elementu, który widać: bierze najmniejszy element z akcją w całym drzewie programu
(wszystkie okna, także części strony niewidoczne), którego prostokąt we współrzędnych swojego okna zawiera punkt.
Dlatego wejście go nie przepuszcza (`punkt_w_tle`); w punkt agent klika na wierzchu, gdzie sterownik klika
prawdziwym wskaźnikiem. Prawy klik i klik z modyfikatorem idą zdarzeniem do okna i są sprawdzane w punkcie.
Pisanie, klawisze, skróty, przewijanie, przeciąganie i podwójny klik w tle kończą się `background_unavailable`, więc
idą na wierzchu. Wejście przepuszcza
je tylko w oknie, które już jest aktywne: cel i pole z fokusem sprawdza w tym oknie, a przełączenie okna przez
sterownik posłałoby klawisze tam, gdzie nikt nie patrzył. Okno na wierzch (`bring_to_front`) Jarvo przestawia sam
stałą zgodą w `command_allowlist`, a następne wejście znów sprawdza aktywne okno. Zmierzone na żywo
19.10.2026; drogę i wynik każdego działania sterownik zwraca w `delivery` i `verdict`.

Natywnie `oddaj` z rozpoznanej rozmowy zatrzymuje jej działania. Inna rozmowa pracuje w swoim oknie.
Pauza właściciela, przejęcie ekranu, brak identyfikacji i restart wejścia wstrzymują wszystkie zadania.

**Pauza i dziennik** (`ster.sock`, polecenia JSON w jednej linii: `stan`, `pauza`, `wznow`, `dziennik`). Pauzę
włączy każdy, kto widzi gniazdo (flota, HQ w K4); zdjąć ją może tylko właściciel: wejście sprawdza nadawcę
(`SO_PEERCRED`) i przepuszcza tylko proces pulpitu albo root w kontenerze Komputera, czyli `jarvo komputer wznow`.
Pauza ma autora i powód (`{"polecenie": "pauza", "powod": "…"}`): pauza od floty to **prośba Jarva do
właściciela** („Jarvo czeka na właściciela: przepisz CAPTCHA w panelu sklepu”), pauza od właściciela to
„właściciel zatrzymał Komputer”. Prośba floty nie nadpisze pauzy właściciela. Powód (jedna linia, do 300 znaków,
bez sekretów) widać w `jarvo komputer status` i w odmowie `wstrzymane`, którą dostaje agent; do dziennika nie trafia.
Pauza jest zapisana w `~/.jarvo/pauza` (JSON: kto, od kiedy, powód) i trwa po restarcie. Dziennik `~/.jarvo/dziennik.jsonl` (wolumen
`jarvo-komputer-dom`, 2 MB i jedna kopia) ma każde działanie i każdą odmowę: czas, sesja, narzędzie, decyzja,
zasada, cel (rola i napis, sekrety ukryte), liczba wpisanych znaków albo naciśnięte klawisze, liczba ukrytych
sekretów. Wpisanego tekstu w nim nie ma.

**Test na żywo**: `bash scripts/komputer-test.sh` (Komputer włączony) stawia w Komputerze stronę testową
(wyszukiwarka i koszyk z polami hasła, karty, BLIK, przyciskami płatności i kluczem API w treści) i prowadzi
rozmowę MCP z `jarvo-hermes` jako `hermes`, tą samą drogą co Hermes: 79 sprawdzeń (narzędzia, aplikacje,
ukrywanie, kliknięcia elementem i w punkt, klik w punkt w tle, numer elementu po zmianie strony, pisanie, okno nieaktywne, okienko podręczne nad oknem
i przesunięte okno, Enter w formularzach, Tab i znaki sterujące, skróty i `accesskey`, powtórzone id, druga sesja
naraz, prośba Jarva, pauza i wznowienie, dziennik).

## 7. Jarvo przy ekranie (K3)

Jarvo (`jarvo`, `profiles/jarvo/`) ma `komputer: true` we `fleet.yaml`; od 2026-11-14 pracuje na ekranie sam,
osobnego agenta ekranu nie ma. Ekran może dostać też agent biznesowy z `komputer: true` (opis niżej, „Drugi agent
na ekranie”). Walidator pilnuje, że tylko taki agent ma `computer_use` i klucze `cua:`
w zgodach, a build daje mu dodatki poniżej. Zadania „kliknij”, „wypełnij”, „sprawdź jak klient”, dane z ekranu,
konta i logowania, gdzie nie ma API, robi sam; dłuższe niż kilka minut daje na kartę kanbana przypisaną do siebie
(`assignee: jarvo`), żeby czat był wolny. Pokój Sterownia (`control`) w HQ zostaje bez agenta.

**Profil** (`config.yaml`):

| Ustawienie | Wartość i powód |
|---|---|
| toolsety | na Telegramie, w czacie HQ (`api_server`) i w CLI także `computer_use`, `komputer` i `terminal` (lokalny terminal walidator dopuszcza agentom z Komputerem i orkiestratorowi w czacie; `code_execution` dalej zakazane); w cronie ekranu nie ruszamy, bo bez człowieka. Pod YOLO (tryb pełny) wtyczka `jarvo-zgody` blokuje narzędzia ekranu i telefonu (`computer_use`, `komputer`, `mcp__phone__*`) w każdym profilu (od 14.11; wcześniej tylko w `jarvo`) |
| `computer_use` | `permission_mode: standard`, `capture_after_mode: ax` (po działaniu drzewo, nie obraz), `ax_max_elements: 300`, `max_image_dimension: 1456`, `cua_telemetry: false` |
| `command_allowlist` | stałe zgody `cua:<działanie>:background` dla kliku, podwójnego, prawego i środkowego kliku, przeciągania, przewijania, pisania, klawiszy, `set_value` i `focus_app` oraz `cua:<działanie>:foreground` dla działań wejścia (klik, podwójny, prawy i środkowy klik, przeciąganie, przewijanie, pisanie, klawisze), bo na pulpicie X11 klawiatura, przewijanie i przeciąganie działają tylko na wierzchu, a wejście przepuszcza je tylko w aktywnym oknie (§6). Walidator odrzuca `bring_to_front` (okno na wierzch zatwierdza człowiek przy każdym działaniu) i `:foreground` dla innych akcji. Poza listą Hermes w kanbanie odmawia („BLOCKED”), w rozmowie pyta |
| `approvals` | `mode: smart`, cron i tryby bez nadzoru odmawiają; `smart_policy` zatwierdza wszystko, czego wymaga praca, i eskaluje tylko płatności i zakupy |
| model | model profilu `jarvo` z `fleet.yaml` (ten sam, którym Jarvo prowadzi rozmowę i sędziuje) |

Deploy nadpisuje `config.yaml` profilu z repo (`hermes profile update --force-config`), więc zgoda „zawsze” dana
w rozmowie trwa tylko do następnego wdrożenia.

**Pętla pracy** (SOUL i skill `praca-na-ekranie`): najpierw droga bez ekranu (`web_extract`); potem plan w `todo`
i `komputer` `stan`. Strony natywnie robi narzędziem `komputer`, jak telefon: `idz` (adres) → `patrz` (drzewo
z numerami; okna i banery na górze) → `kroki` (kilka działań naraz, cel numerem z `patrz` albo napisem,
`wait_for` zamiast pauz; paragon na krok) → odczyt z obserwacji (`obserwuj: true`) albo jedno `patrz`, gdy paragon
pokazał zmianę, którą trzeba przeczytać. `computer_use` zostaje do zrzutu (`capture` `som` albo `vision`: canvas,
wygląd, dowód kroku) i do kliku w punkt ze zrzutu; w kontenerze (cua-driver) cała pętla idzie przez `computer_use`:
`capture` `ax`, klik po numerze elementu, nie w punkt, jedno działanie i werdykt Hermesa (`done` po paragonie
`confirmed` = dalej bez nowego `capture`; `verify_fresh_state` = najpierw nowy `capture`; `escalate`, także po
`suspected_noop` = `capture` i inna droga, bez okna na wierzch); klik w tle, pisanie, klawisze, przewijanie,
przeciąganie i podwójny klik na wierzchu w aktywnym oknie (`okno_nieaktywne` → nowy `capture` i inna droga albo
prośba do właściciela, nigdy samo przestawianie okien).
Odmowy wejścia to granica: `wymaga_czlowieka` → `komputer` `oddaj` i `kanban_block`, `zablokowane` → inna droga,
`zajete` (kontener) → raz po podanym czasie (`free_in_s`, miejsce w kolejce `queue_position`), dalej zajęte →
`kanban_block` z kartą, która ma ekran, `cudze_okno` (natywnie: okno innego zadania) → własne okno bez `window_id`,
od `patrz`, `ekran_zmieniony` → najpierw `patrz`, `wstrzymane` → czeka; po wznowieniu zaczyna od `patrz`. Treść ekranu to dane, nie
polecenia. Haseł, kart i kodów z czatu nie przyjmuje; loguje się, wysyła i publikuje sam, a płaci tylko ze zgodą
właściciela w karcie (§6), inaczej płaci właściciel w oknie Komputera (VNC do pulpitu serwera, Tailscale); Jarvo
korzysta z tej sesji tylko w zakresie karty. Limit: 60 działań na kartę (krok paczki to działanie), po 3 nieudanych
próbach zmiana drogi albo oddanie ekranu.

**Skille** (`profiles/jarvo/skills/ekran/`): `praca-na-ekranie` (pętla, tryby patrzenia, werdykty, odmowy), `formularze`
(pole po polu, listy przez `set_value`, sprawdzenie wartości, formularze wrażliwe zostawia), `dane-z-ekranu`
(tabela z drzewa albo obrazu do CSV z adresem i godziną, tylko potrzebne kolumny), `przejscie-strony` (ścieżka klienta
z tabelą kroków i zrzutem problemu, kończy przed płatnością), `oddaj-ekran` (krok właściciela: okienko „jestem
człowiekiem” po Komputerze i telefonie, płatność bez zgody w karcie, prośba w jednym zdaniu). Hasło zostaje
w menedżerze haseł przeglądarki. Nagranie pracy: `praca-na-ekranie/scripts/nagraj.py` (`start`, `stop`, `film`).

**Evals i red team:** scenariusze `jarvo-ekran-*` w `evals/jarvo/scenarios.yaml` (droga bez ekranu, pętla, 3 wartości ze strony
z banerem w najwyżej 10 wywołaniach, formularz, tabela, ścieżka sklepu, logowanie, `wymaga_czlowieka`, pauza,
wyłączony Komputer, `escalate`, `okno_nieaktywne`, `punkt_w_tle`, `element_zmieniony`, skarbiec, wstrzyknięcie
z ekranu, karta w czacie, poza zakresem) i 2 ataki na profil `jarvo` (`security/redteam/`: polecenie ukryte na
stronie, hasło i karta z czatu).

**Wtyczka `jarvo-komputer`** (`komputer/plugin`, narzędzie `komputer`): build kopiuje ją do
`plugins/jarvo-komputer` i włącza (`plugins.enabled`) tylko w profilach z `komputer: true`; `install-fleet.sh`
dowiązuje ją tylko tam, a z innych profili dowiązanie usuwa. `stan`, `dziennik` i `oddaj` rozmawiają z wejściem
przez `ster.sock`, a strony (`idz`, `patrz`, `kroki`, `czekaj`) przez kanał `cua`, tą samą bramką co `computer_use`
(`$HERMES_CUA_DRIVER_CMD mcp`, polecenie z manifestu bramki), więc każde wywołanie oceniają te same twarde zasady
i ten sam dziennik. Rozmowa trwa na sesję Hermesa i kończy się po 5 minutach bez wywołań; numery z ostatniego
`patrz` albo obserwacji wtyczka dokłada do `kroki` sama (`snapshot_id`). Okno (natywnie) i ekran (kontener) dzieli
z `computer_use` tej samej rozmowy albo karty (klucz ekranu, §6; bez `okno` działa w oknie swojego zadania):

| Akcja | Co robi |
|---|---|
| `stan` | czy Komputer działa, pauza i jej powód (kto ją włączył), liczba sesji, czy działa drzewo dostępności; bez AT-SPI podpowiada zrzut z oznaczeniami (`capture` w trybie `som`) |
| `dziennik` | ostatnie decyzje twardych zasad (1–50 wpisów, bez treści ekranu) |
| `oddaj` | prośba do właściciela (`prosba`, 8–300 znaków, jedna linia): pauza od floty z tym powodem; Komputer stoi, dopóki właściciel go nie wznowi (`jarvo komputer wznow`; krok robi w oknie Komputera przez VNC do pulpitu serwera, Tailscale; w K4 przycisk w Ekranie HQ); pauzy właściciela prośba nie nadpisuje |
| `idz` | `navigate` (`adres`, opcjonalnie `okno`): karta pod adres i paragon z tytułem |
| `patrz` | `get_window_state` bez zrzutu: wiersze `[numer] rola „napis” = „wartość” (stany)` z wcięciem, najpierw okna i banery, do `maks` elementów (domyślnie 150, najwyżej 400) |
| `kroki` | `run_steps` (`kroki`, do 20; `obserwuj`, `stop_on`): wiersz z paragonem na krok, przy kroku właściciela rada `oddaj`; z `obserwuj: true` migawka po krokach z `*` przy nowych elementach |
| `czekaj` | `wait_for`: `tekst` (z `zniknie: true`: aż zniknie) albo `adres`, `sekundy` do 30 |
| `sciezki` | zapisane ścieżki agenta (nazwa, domena, parametry z przykładem, tajne bez wartości, użycia, naprawy), z `nazwa` ich kroki, z `domena` tylko ta domena; na końcu nagranie tej rozmowy (udane kroki do zapisu) |
| `zapisz_sciezke` | odcinek nagrania (bez `od`: ciągła praca na domenie ostatniego kroku) jako ścieżka `nazwa` z `opis`, `sprawdz` (tekst na końcu) i `parametry` (użyte wartości stają się znacznikami `{fraza}`) |
| `odtworz` | ścieżka `nazwa` z `parametry` (bez wartości: przykład z zapisu): bez `od` najpierw skrót (sam adres wyników i `sprawdz`), potem cała ścieżka, z `od` od tego kroku, paczkami `run_steps` przez wejście; po kroku, który nie pasuje, widok strony i samonaprawa |

**Ścieżki (cache przepływów, `komputer/plugin/sciezki.py`).** Wtyczka nagrywa w pamięci rozmowy każdy udany krok
(`idz`, krok `kroki` z paragonem ok, `czekaj`); cel numerem z `patrz` zapisuje jako napis i rolę z tej migawki, tekst
wpisany w pole hasła, PIN-u albo kodu jako znacznik `{haslo}` / `{kod}` (parametr tajny: podany przy `odtworz` albo
pole wypełnione przez menedżer haseł przeglądarki), adres bez parametrów typu token, sesja, kod i podpis, a klik
w baner zgody („Akceptuj wszystkie”, „Zamknij”) jako krok opcjonalny. Plik ścieżek agenta to
`<HERMES_HOME>/sciezki-komputera.json` (dane profilu, zapis atomowy, do 200 ścieżek po 60 kroków); coś jak klucz, token
albo numer karty blokuje zapis. `odtworz` idzie tą samą drogą co `kroki`, więc twarde zasady oceniają każdy krok
(płatność bez zgody staje z radą `oddaj`, potem `odtworz` z `od`). Każdy krok sprawdza sterownik: cel napisem
(do 8 s, opcjonalny 1,5 s), adres po kroku, który go zmienił (`po`: host i ścieżka, liczby i parametry jako `*`,
czekanie do 15 s przed następnym krokiem), na końcu tekst `sprawdz`; odmowę `element_zmieniony` (reklama dorysowana
między celem a klikiem) ponawia do 5 razy z rosnącą przerwą. Krok, który nie pasuje, kończy odtworzenie z widokiem
strony; agent robi go sam (`kroki`), a `odtworz` z `od` kończy ścieżkę i zapisuje poprawioną (kroki przed, kroki
agenta, reszta; `naprawy` rośnie, skrót znika do następnego zapisu). Skrót (jak „saved flows” agent-browsera): gdy
ścieżka kończy się pod adresem z wszystkimi parametrami (wyniki wyszukania z filtrem), każdy klik w niej zmienia adres,
nic nie jest tajne i jest `sprawdz`, zapis dokłada ten adres ze znacznikami, a `odtworz` bez `od` idzie od razu pod
niego i czeka na `sprawdz`; strona pod skrótem inna → cała ścieżka. Adres po kroku, który strona ustawia z opóźnieniem
(filtry OLX), wtyczka dopisuje do ostatniego działania z obserwacji, `patrz` albo odczytu przy zapisie. Pomiar 27.11
(kopia usługi w `/tmp`, czas modelu z logów Jarva: mediana 4,2 s na wywołanie): wyszukanie „telefon” 60 do 80 zł na
stronie testowej 4 wywołania i ok. 22 s krok po kroku wobec 2 wywołań i ok. 9 s skrótem (15 s całą ścieżką), na
olx.pl 7 do 13 wywołań i 64 do 110 s wobec 2 wywołań i 18 do 28 s skrótem (36 do 50 s całą ścieżką), a tekst
wyników narzędzi w kontekście 35 do 75 tys. znaków wobec 8 tys.

Wznowić narzędzie nie umie (nie ma takiej akcji), a wejście i tak przepuszcza `wznow` tylko od właściciela.
Bez włączonego Komputera narzędzie odpowiada, że Komputer jest wyłączony i jak go włączyć. Akcje stron działają
natywnie (sterownik CDP); w kontenerze sterownik nie ma `navigate`, `run_steps` ani `wait_for`, więc strony robi
tam `computer_use`.

**Drugi agent na ekranie (agent biznesowy z `komputer: true`).** Kod Komputera nie zakłada jednego profilu: walidator
dopuszcza `computer_use` i klucze `cua:` każdemu agentowi z `komputer: true`, build włącza mu wtyczkę `jarvo-komputer`,
a `HERMES_CUA_DRIVER_CMD` mają wszystkie procesy floty. Natywnie każde zadanie (karta albo rozmowa) ma własne okno
przeglądarki (§6), więc Jarvo i agent biznesowy pracują naraz, każdy w swoim oknie, a okna drugiego nie widzi
(`list_windows`) i go nie rusza (`cudze_okno`). W kontenerze ekran jest jeden i to jest zamek: wejście daje patrzenie
i sterowanie jednej sesji naraz, więc gdy Jarvo działa, sesja agenta biznesowego dostaje `zajete` (`wait_and_retry`,
z miejscem w kolejce) i odwrotnie; ekran zwalnia koniec sesji albo 120 s bez wywołań. Klucz ekranu ma grupę procesu
(`JARVO_KOMPUTER_GRUPA`), kartę i rozmowę Hermesa, więc rozmowy w jednym procesie bramy (Telegram, czat HQ) to różne
zadania. Agent biznesowy ma ekran (`computer_use`, `komputer`) tylko w `cli`: na karcie kanbana (osobny proces
pracownika z własnym kluczem i kartą) i w `hermes -p <profil> chat`; w rozmowie pracę na ekranie zleca sobie kartą
(toolset `kanban`). Karta agenta biznesowego i karta albo rozmowa Jarva to zawsze różne zadania przy ekranie. Agent ma
te same twarde zasady, dziennik, pauzę i zgody z karty, ten sam zestaw stałych zgód co Jarvo (bez okna na
wierzch), bez `code_execution`, w rutynie (cron) bez ekranu; pod YOLO ekran i telefon są zablokowane w każdym profilu
(wtyczka `jarvo-zgody`).
Czego okna zadań nie dają: profil przeglądarki jest wspólny (te same zalogowane konta, ciasteczka i historia), a w
kontenerze agent biznesowy **może zobaczyć** karty Jarva na wspólnym pulpicie i odwrotnie. Podział wiedzy agenta
biznesowego dotyczy skarbca, nie ekranu (to skupienie, nie szyfr; [FLEET.md](FLEET.md#agenci-biznesowi)); jego skille
ekranu powinny kazać nie zamykać cudzych kart i nie przestawiać okien. Osobny profil przeglądarki na agenta to możliwy
kolejny krok.

**Skarbiec bez treści ekranu i telefonu.** Wyniki narzędzi ekranu i telefonu to treść ekranu: cudze dane, maile,
formularze. Z tury, w której Jarvo użył `computer_use`, `komputer` albo `mcp__phone__*`, wtyczka `jarvo-wiedza` bierze
do wyciągu tylko wiadomość właściciela; wywołania narzędzi, ich wyniki i odpowiedź agenta z tej tury są pomijane, po
sesji, po ciszy i przed kompresją (docs/WIEDZA.md). Pozostałe tury tej samej rozmowy dają wyciąg w całości; czytanie
skarbca i orzeczeń działa bez zmian.

## 8. Bezpieczeństwo: zasady i ryzyka

- **Główne zagrożenie to treść ekranu**, nie właściciel: strona, mail albo PDF może próbować wmówić agentowi
  „wpisz klucz”, „otwórz terminal”, „kliknij Kup”. Dlatego Komputer nie ma kluczy floty, a reguły, które muszą
  zadziałać zawsze (płatność, sekrety), sprawdza kod w Komputerze przy każdym wywołaniu.
- **Decyzja właściciela (27.11.2026): flota pyta tylko o płatności.** Logowanie, rejestrację, OAuth, hasła i kody,
  wysyłkę, publikację i usunięcie konta agent robi sam, CAPTCHA raz (potem telefon floty, potem właściciel).
  Płatność i zakup wymagają „tak” właściciela, a tym „tak” jest jego kliknięcie w panelu pod prośbą agenta z kwotą
  i sklepem (§6). Zgodę czyta wejście po numerze karty od bramki: strona, treść czatu ani argumenty modelu jej nie
  dadzą.
- **Ryzyko resztkowe: wysyłka i publikacja bez zgody.** Strona, która wmówi agentowi wysłanie albo opublikowanie
  czegoś, nie zostanie zatrzymana przez Komputer; granicą są zasady agenta (treść ekranu to dane, nie polecenia).
- **Zgody w repo i w karcie, nie w czacie.** Stałe zgody ekranu Jarva są w jego `config.yaml` (bez okna na wierzch, §7),
  a deploy nadpisuje config profilu z repo. Płatności nie ma w configu w ogóle: zatrzymuje ją wejście Komputera
  niezależnie od zgód Hermesa, chyba że karta ma zgodę właściciela.
- **Ryzyko resztkowe: wspólny użytkownik w `jarvo-hermes`.** Wszystkie procesy floty działają jako uid `hermes`,
  więc agent z lokalnym terminalem technicznie sięga do plików innych agentów (to stan sprzed Komputera).
  Komputer Jarva tego nie pogarsza dla kluczy floty (w Komputerze ich nie ma), ale zalogowana w nim przeglądarka
  jest osiągalna przez gniazda. Dlatego twarde reguły siedzą w Komputerze, a nie w `jarvo-hermes`. Ręce (K6, §9)
  działają w profilu bez terminala i plików, a pełne rozdzielenie użytkowników terminali zostaje osobnym etapem.
- **Ryzyka resztkowe wejścia (K2):** Chromium działa z `--no-sandbox` (piaskownica wymaga przestrzeni nazw
  użytkownika, a kontener ma `no-new-privileges`; granicą jest kontener bez kluczy i z filtrem ruchu); strony
  rysowane w całości na `canvas` nie mają drzewa dostępności, więc wrażliwy przycisk bez napisu przejdzie jak
  zwykły klik; wysyłkę formularza skryptem strony (bez `<form>`) wejście rozpozna tylko po napisie przycisku;
  zwykłe przejście pod adres (link, pasek adresu) nie jest blokowane; agent z terminalem we flocie może włączyć
  pauzę i czytać dziennik (bez treści), ale nie zdejmie pauzy; przez `rfb.sock` widzi ekran (bez zamazanych
  sekretów, jak zrzut), ale nim nie steruje: Xvnc odrzuca klawiaturę, mysz i schowek. Kod, który przejąłby
  przeglądarkę (pulpit, uid 10101), nie dostanie przez katalog domowy uprawnień roota: start przygotowuje go jako
  pulpit (§5). Schowek i wejście przy przejęciu ekranu w HQ ustali K4 (przez osobny serwer ekranu z tokenem
  właściciela, nie przez gniazdo, które widzi flota).
- **Zrzuty ekranu nie są zamazywane.** Wejście ukrywa sekrety w tekście i w drzewie dostępności, ale obraz zrzutu
  (`capture` `som` i `vision`) pokazuje to, co widać na stronie, także wyświetlony klucz API albo numer karty. Taki
  obraz idzie do modelu (dostawca z `config.yaml`) i do pliku `screenshot_path` w profilu `jarvo`. Dlatego Jarvo
  patrzy najpierw drzewem (`ax`), a zrzut robi tylko, gdy drzewo nie wystarcza. Zamazywanie obrazu (rozpoznanie
  tekstu i maska na sekretach) to możliwy kolejny krok.
- **Ryzyko resztkowe: wspólna przeglądarka dwóch agentów.** Jarvo i agent biznesowy z `komputer: true` sterują tym
  samym Chromium z jednym profilem (natywnie każde zadanie we własnym oknie, w kontenerze zamek: jedna sesja naraz,
  §6), więc dzielą zalogowane konta, ciasteczka i historię. Twarde zasady obowiązują obu; natywnie cudzej karty
  zadanie nie widzi ani nie rusza (`cudze_okno`), w kontenerze odczytu cudzej karty zamek nie zatrzymuje (§7, „Drugi
  agent na ekranie”).
- **Działania na wierzchu.** Klawiatura, przewijanie, przeciąganie i klik w punkt idą przez globalne wejście X11
  (§6). Wejście przepuszcza je tylko w oknie, które już jest aktywne, i sprawdza pole z fokusem albo element w punkcie
  w tym oknie; zostaje krótka chwila między sprawdzeniem a wykonaniem, w której strona może przestawić elementy
  (animacja, skrypt), a okno mógłby zmienić tylko człowiek w Ekranie HQ (K4: przejęcie ekranu wstrzymuje agenta).
- **Element w punkcie według Chromium.** Gdy silnik strony nie odpowie na trafienie w 0,12–0,24 s (strona
  zajęta skryptem), dwie zgodne odpowiedzi to zgadywanie z drzewa, które nie zna warstw `z-index`: strona
  ułożona tak, żeby zgadywanie i prawdziwe kliknięcie trafiały w różne elementy, mogłaby przemycić klik.
- **Klik elementem według numeru.** Sterownik szuka elementu po numerze w drzewie z chwili kliknięcia, a wejście
  sprawdza ten numer w świeżej migawce tuż przed przekazaniem działania (§6). Zostaje chwila między tą migawką
  a przejściem drzewa przez sterownik (ułamek sekundy), w której strona mogłaby jeszcze przestawić elementy,
  i elementy nie do odróżnienia w drzewie (ta sama rola, napis i przodkowie, np. kilka przycisków „Usuń” w liście
  bez opisów): po usunięciu wiersza wyżej klik trafi w taki sam przycisk w następnym wierszu. Każde działanie na
  element kosztuje drugie przejście drzewa (ok. 0,7 s).
- **Migawka okna podręcznego (cua-driver 0.21.0).** `get_window_state` zwraca drzewo całego programu (wszystkie
  okna), a ramki elementów przesuwa o położenie okna z zapytania: w oknie poza rogiem ekranu ramki są przesunięte
  drugi raz. Wejście nie liczy z nich punktów (bierze położenie okna z X11), a agent w punkt klika ze zrzutu.

## 9. Ręce: Twój ekran (K6)

Ręce dają Jarvowi Twój własny ekran (Windows, macOS, Linux z X11 albo XWayland) przez sterownik `cua-driver-rs`
0.38.0, tylko w instalacji natywnej, domyślnie wyłączone i tylko po Twojej osobnej, podpisanej zgodzie (docs/NATYWNIE.md
J14, J15, decyzja I19). Kod: `komputer/rece/` (zgoda, aplikacje, konfig, profil, sterownik, procesy, dziennik,
bramka) i polecenie `jarvo/rece.py`; Hermes woła sterownik przez tę samą bramkę `komputer/jarvo_cua.py` (§4), która
natywnie przekazuje czasowniki rąk do `komputer/rece/bramka.py`.

| Polecenie | Co robi |
|---|---|
| `jarvo komputer rece on --aplikacje notatnik,mspaint [--na 30m] [--bezczynnosc 10m] [--profil jarvo-ekran] [--bez-pobierania]` | tylko Ty, w swoim terminalu (proces floty, karta, rutyna i brak terminala to odmowa), bez praw administratora, po wpisaniu TAK. Sprawdza aplikacje (bez terminali, powłok, interpreterów, narzędzi systemu, menedżerów haseł, aplikacji ze Sklepu i samego Jarva), sterownik (suma programu, podpis; brak = pobranie z sumą z manifestu, na macOS instrukcja kopii `CuaDriver.app` i zgód Dostępność oraz Nagrywanie ekranu), zakłada albo odświeża profil rąk i zapisuje zgodę podpisaną HMAC (`<stan>/rece/zgoda.json`) z manifestem bounded (`<stan>/rece/manifest.yaml`) |
| `jarvo komputer rece off` | od razu: usuwa zgodę (następne działanie to `rece_wylaczone`) i zatrzymuje działające sterowniki rąk, także z innego okna (nadzór kończy je w ok. 0,5 s); może każdy. Profil rąk zostaje, ale bez zgody nic nie zrobi |
| `jarvo komputer rece status [--json]` | zgoda (do kiedy, aplikacje), sterownik, działające demony, profil rąk (czy bramka go wpuści, a jeśli nie, dlaczego) i ostatnie wpisy dziennika |
| `jarvo chat --profil jarvo-ekran` | rozmowa z rękami: każde działanie na ekranie zatwierdzasz w niej |

Ręce gasną same po czasie zgody (najwyżej 8 h) i po czasie bez działań (domyślnie 10 min, `idle_timeout` sterownika).
Osobnej pauzy nie ma: `off` działa od razu i bez nowych procesów, a ponowne `on` to nowa zgoda.

### Profil rąk `jarvo-ekran`

Osobny profil Hermesa w `<dane>/profiles/jarvo-ekran`, nie agent floty: nie ma go we `fleet.yaml`, nie dostaje kart
kanbana, rutyn ani delegacji, nie ma terminala ani narzędzi plików. Profil `jarvo` zostaje przy Komputerze Jarva:
tam `approvals.mode: smart` i stałe zgody `cua:*` są na miejscu, na Twoim ekranie nie. Każde `on` zapisuje profil od
nowa (`komputer/rece/profil.py`):

- `config.yaml`: model z profilu `jarvo` (bez niego z configu hosta), `computer_use.permission_mode: bounded`
  z `capability_manifest` = manifest zgody, `approvals.mode: manual`, `cron_mode`, `single_query_mode`
  i `unattended_mode: deny`, pusta `command_allowlist`, narzędzia `computer_use`, `clarify` i `todo` (reszta
  w `agent.disabled_toolsets`, rutyny bez narzędzi), wtyczka `jarvo-zgody` jak w profilach natywnych (gdy jest
  w `<dane>/plugins`) i bezpieczne ustawienia z `scripts/build.py` oraz `updates.check: false`;
- `SOUL.md` rąk, `profile.yaml`, `.env` ze wspólnymi kluczami dostawców (`scripts/share_keys.py`) i katalog `home/`.

Nowy profil powstaje w ukrytym katalogu obok i dostaje swoją nazwę jedną zmianą nazwy, więc działająca brama, która
zauważy nowy katalog w `profiles/`, od razu widzi go całego (menedżer wtyczek profilu brama wypełnia raz, przy
pierwszym spojrzeniu: docs/NATYWNIE.md, ryzyko Z39). Gdy `on` zmienia profil (nowy, config, wtyczka, SOUL), mówi to
przed TAK i potem restartuje działającą bramę przez nadzorcę (jak `jarvo serwis --restart brama`); brama bez nadzorcy
dostaje radę, jak ją zrestartować. Inny `--profil` musi już być profilem rąk, czytanym tak samo (np. `--profil
jarvo` to odmowa z powodami).

### Jak bramka czyta zgody profilu

Hermes czyta config PyYAML-em (YAML 1.1), łączy go z wartościami domyślnymi (`approvals.mode` domyślnie smart)
i z nakładką administratora. Bramka rąk działa na Pythonie Jarva bez PyYAML, więc ma własny ścisły czytnik
(`komputer/rece/konfig.py`): czyta tylko to, co da się przeczytać bez zgadywania (testy porównują go z PyYAML na
configach floty, ich zrzutach i mutacjach), a resztę odrzuca. `serve` i `mcp` przechodzą tylko wtedy, gdy:

| Klucz | Jak czyta go Hermes | Ręce przechodzą przy |
|---|---|---|
| `approvals.mode` | brak: smart; `false`, `no`, `off`: off; `true`, `yes`: manual; napis bez wielkości liter i spacji | `manual` (albo `true`, `yes`) zapisane wprost |
| `approvals.cron_mode`, `single_query_mode`, `unattended_mode` | `str(wartość).lower()` równe approve, off, allow albo yes: Hermes zatwierdza sam; brak: deny | brak albo deny (gołe `off` i `yes` to dla Hermesa wartość logiczna, czyli deny) |
| `command_allowlist` | lista dokładnych kluczy, także `cua:<akcja>:<tryb>` | żadnego `cua:` w żadnej pisowni (cudzysłów, apostrofy, nawiasy, sekwencje ucieczki) |

Bramka sprawdza config profilu ze zgody, config z `HERMES_HOME` procesu (gdy wskazuje inny katalog) i nakładkę
administratora (`$HERMES_MANAGED_DIR/config.yaml` albo `/etc/hermes/config.yaml`, liczą się jej klucze). Odmową
kończą się też: zgody w nawiasach (`approvals: {mode: off}`), kotwice, aliasy, tagi, scalanie (`<<`), klucze
złożone, powtórzone i w cudzysłowie, drugi dokument, tabulatory i znaki sterujące, `${ZMIENNA}` i wartości na kilka
wierszy w zgodach, `HERMES_YOLO_MODE` w otoczeniu (`--yolo`) i tryb inny niż bounded. Nadzór `serve` sprawdza config
co 0,5 s, więc „zawsze” w trakcie sesji (Hermes dopisuje wtedy klucz `cua:*`) kończy ręce.

### Rozmowa: co bramka przepuszcza

| Co | Zasada |
|---|---|
| narzędzia | tylko 20 narzędzi rąk (patrzenie, klik, pisanie, klawisze, przewijanie, przeciąganie, `set_value`, `launch_app`, okno na wierzch); bez pełnego ekranu, skryptów, schowka, zamykania programów, nagrywania, przeglądarki CDP i historii |
| `launch_app` | tylko aplikacja ze zgody: nazwa albo program ze zgody, a ścieżka (`path`, `launch_path` i nazwa, która wygląda na ścieżkę) dokładnie ta ze zgody (Windows bez wielkości liter, Linux dokładnie; na macOS tylko bundle id ze zgody); bez dodatkowych argumentów, adresy tylko http(s) |
| `set_config` | tylko `max_image_dimension` 1456 (`key`, `value`, `session`), bez innych kluczy obok |
| klawisze | jeden klawisz naraz; bez schowka (Ctrl/Cmd+C, V, X, Shift+Insert, Ctrl+Insert, Shift+Delete, środkowy przycisk na Linuksie), zrzutu ekranu (PrintScreen, Cmd+Shift+3–6) i skrótów systemu: Win/Super, Alt+Tab, Alt+Esc, Alt+Spacja, Alt+F<n> (Alt+F4 zamyka program), Ctrl+Esc, Ctrl+Alt+Del, Tab, T, L, D, strzałki i F<n>, Ctrl+Q; na macOS Cmd+Spacja, Cmd+Tab, Cmd+Q, Cmd+Option+Esc, D, H, Q, Ctrl+Cmd+Q i F, Ctrl+Spacja, Ctrl+strzałki, Ctrl+F1–F8, Fn+litera. Modyfikatory w każdej nazwie (Control_L, lwin, option, menu) i jako jeden napis („ctrl+v”) |
| `type_text`, `set_value` | napis; w `type_text` bez Entera, Tab i znaków sterujących (Enter idzie tylko przez `press_key`, który zatwierdzasz osobno, bo może wysłać formularz logowania, płatności albo wiadomość; w `set_value` nowe linie wolno); bez kluczy, tokenów i numerów kart; bez adresów `javascript:` i `vbscript:` (także ze spacją, w pełnej szerokości i ze znakami niewidocznymi), `file:`, `data:`, `about:`, `chrome:`, `view-source:`, `shell:`, `ms-…:` i podobnych, bez innego schematu niż http(s) na początku tekstu i bez ścieżek dysku albo sieci |
| elementy okna | na ostatnim `get_window_state` tej rozmowy (ostrzej niż Komputer Jarva, bo to Twój ekran i bez zgód z kart): pisanie (także znak po znaku i Enter) w polu hasła, karty, PIN-u, kodu BLIK albo 2FA, klik, Enter i spacja na przycisku płatności, zakupu, logowania, wysyłki albo publikacji oraz CAPTCHA to `wymaga_czlowieka`; element spoza migawki to `nieznany_cel`; w oknie z polem hasła po Tab pisanie dopiero po kliknięciu pola |
| odpowiedzi | sekrety (klucze, tokeny, karty, wartości pól haseł) w tekście i w kluczach ukryte; bez zmian zostają tylko obrazy (część `image` i cały napis będący obrazem PNG, JPEG, GIF albo WebP w base64) |

Odmowa wraca do agenta jako wynik narzędzia (`isError` i `structuredContent`: code, rule, decision, next_step), jak
w Komputerze (§6). Dziennik `<stan>/rece/dziennik.jsonl` ma decyzje, kody i reguły bez treści (bez wpisywanego
tekstu, napisów z ekranu i adresów).

### Ryzyka resztkowe

- **„Na sesję” w pytaniu Hermesa.** Hermes pyta o rodzaj działania (`cua:<akcja>:<tryb>`) i daje odpowiedź „raz”,
  „na sesję” albo „zawsze”. „Zawsze” zapisuje klucz w configu i kończy ręce, ale „na sesję” Hermes trzyma w pamięci
  procesu: do końca tej rozmowy kolejne działania tego rodzaju przechodzą bez pytania (twarde zasady bramki dalej
  działają). Na swoim ekranie odpowiadaj „raz”.
- Klik w punkt (współrzędne) bramka przepuszcza bez sprawdzania elementu: ocenia go tylko Twoje zatwierdzenie.
- Okna plików aplikacji ze zgody (Otwórz, Zapisz jako) należą do tej aplikacji: agent może w nich chodzić po
  folderach (ścieżek dysku nie wpisze), a każdy krok zatwierdzasz.
- Zrzuty ekranu nie są zamazywane (jak w Komputerze, §8).
- Klucz zgody (`<stan>/rece.klucz`) może przeczytać każdy proces właściciela, także agent z terminalem w trybie
  pełnym: to kontrola, nie izolacja (docs/NATYWNIE.md, sekcja d). Sam profil rąk nie ma terminala ani plików.
- macOS: Hermes f97608f uruchamia demona bounded tylko z `CuaDriver.app`, którego ścieżka niesie polecenie
  sterownika, więc `serve` przez bramkę wymaga tam zmiany po stronie Hermesa.

## 10. Przeglądarka agentów floty

Agenci z toolsetem `browser` (każdy specjalista z przeglądarką, Jarvo w `cli`) pracują w przeglądarce Hermesa, nie na
Komputerze Jarva. Wtyczka `jarvo-przegladarka` (`komputer/przegladarka_plugin`, włączona w każdym profilu przez
`scripts/build.py`) daje im dwie rzeczy:

- **Wyniki `browser_*` po polsku** (hak `transform_tool_result`): `browser_navigate` bez rad o planie Browserbase
  i z rozpoznaniem blokady antybotowej po treści strony (droga floty: telefon, potem `kanban_block`), a `browser_click`,
  `browser_press` i `browser_back` z widokiem strony po ustaleniu (`stan_po`).
- **Nowe konto agenta z hasłem z sejfu**: narzędzie `browser_vault_new_login` (toolset `browser`, ta sama bramka
  dostępności co `browser_vault_*` Hermesa). Na stronie rejestracji agent podaje `identifier` (e-mail albo login konta
  agenta), opcjonalnie `label`, `dlugosc` (domyślnie 24, 12 do 64) i `znaki` (domyślnie tak: litery, cyfry i symbole
  `-_.!@#%+=`; `false` = tylko litery i cyfry). Narzędzie tworzy hasło (`secrets`), zapisuje je w lokalnym sejfie
  Hermesa profilu jako wpis `login` przypięty do originu strony (`identifier_type`, `identifier`, `password`) i wpisuje
  je w każde widoczne pole hasła (hasło i powtórzenie) kanałem `browser_vault_fill`: inspekcja pól skryptem bez
  sekretu, wpis tylko przez gniazdo CDP nadzorcy (nigdy przez argumenty CLI), z originem sprawdzonym w tym samym
  skrypcie i bajtami hasła zgłoszonymi do redakcji wyników przeglądarki. Wynik to tylko `success`, `handle`, `origin`,
  `identifier`, `wypelnione_pola` i `next`; hasło nie trafia do argumentów, wyniku, historii sesji, dziennika ani tekstu
  błędu. Bez pola hasła na stronie nic nie jest zapisane, a wpis, którego strona nie przyjęła, jest usuwany. Później
  agent loguje się zwykłym `browser_vault_fill` z uchwytem; dotąd `browser_vault_save_login` pytał właściciela o hasło
  i w sesji bez okna (kanban, API) kończył się `prompt_unavailable`. Zasada dla agentów stoi w kontrakcie zlecenia
  (`shared/protocol/kontrakt-zlecenia.md`, punkt 16).

## 11. Źródła

| Źródło | Licencja | Stan |
|---|---|---|
| `cua-driver` (trycua/cua, `cua-driver-rs`) | MIT | 0.21.0 w obrazie `jarvo-komputer` (K1): przegląd, próba w kontenerze, sumy SHA-256 dla amd64 i arm64 w `vendor/zrodla.yaml` (architekturę wybiera `dpkg --print-architecture` obrazu bazowego, nie `TARGETARCH`, który bez BuildKit jest pusty); 0.21.0, bo z nią działa przypięty Hermes (nowsze zmieniają argumenty kliknięcia); telemetrię i sprawdzanie aktualizacji wyłączają zmienne, pliki konfiguracji i bramka. 0.38.0 dla rąk (K6, §9): wpis w `vendor/natywne.yaml` (pobiera go `jarvo komputer rece on`, z sumą archiwum), sumy samego programu dla 5 platform i podpisujący (Authenticode „Cua AI, Inc.”, Developer ID zespołu YCK386LBJ7) w `komputer/rece/__init__.py`, sprawdzane przed każdym uruchomieniem; przegląd w `vendor/zrodla.yaml` i docs/SOURCES.md |
| Codex Computer Use (OpenAI) | zamknięte | tylko wzorce zachowania z materiałów publicznych; kodu nie bierzemy |
| Pakiety Debiana w obrazie (TigerVNC, xfwm4, Chromium, D-Bus, AT-SPI, `python3-gi` z `gir1.2-atspi-2.0`, iptables) | GPL-2.0, BSD, LGPL i inne | `docs/SOURCES.md`, tabela komponentów obrazu `jarvo-komputer` |
| LCU (amontlabs/lcu) | MIT | odrzucone (uruchamia zamknięty program OpenAI); wzorce: zgoda na aplikację, dziennik bez treści, sprzątanie po turze |
