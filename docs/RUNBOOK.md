# RUNBOOK: stawiamy Jarva na VPS

Instrukcja krok po kroku: od pustego serwera do floty odpowiadającej w panelu Jarvo, plus codzienna
obsługa. Architektura i uzasadnienia są w [VPS.md](VPS.md) i [BOSS.md](BOSS.md), tu są same kroki.

Czas: ok. 1,5 h przy pierwszym razie (z czego ~20 min to budowa obrazu).

---

## 0. Co przygotować przed startem

| Co | Po co | Uwagi |
|---|---|---|
| VPS x86_64, Ubuntu 24.04 (albo Debian 12), region UE | wszystko działa tutaj | cała flota: **4 vCPU / 8 GB / 80 GB** (obraz `jarvo-hermes` 2,5 GB pobrania, 7,3 GB po rozpakowaniu, na start ok. 9 GB dysku; RAM w spoczynku ok. 0,7 GB, w szczycie ok. 4,5 GB; szczegóły: [VPS.md §2](VPS.md#2-rozmiar-serwera)) |
| Darmowe konto Docker Hub | `docker login` na serwerze | anonimowe pobieranie obrazów ma limit, który na współdzielonych IP VPS-ów łatwo wyczerpać |
| Klucz SSH (ed25519) | logowanie na serwer | hasła będą wyłączone |
| Konto [Tailscale](https://tailscale.com) (darmowe) | prywatny dostęp do serwera i paneli | nic nie wystawiamy publicznie |
| Konto ChatGPT (z dostępem do Codex) | domyślne modele floty (`openai-codex`, gpt-6-luna) | logowanie OAuth w dashboardzie: Models → Login przy profilu „default” |
| Konto [OpenRouter](https://openrouter.ai) z kredytami | obrazy i wideo AI (modele tylko przy zestawie `openrouter`) | **11 kluczy**: host + 10 agentów, każdy z limitem kredytów |
| Klucz [Pexels](https://www.pexels.com/api/) albo [Pixabay](https://pixabay.com/api/docs/) (darmowy) | ujęcia stock dla Wideografa | `PEXELS_API_KEY` / `PIXABAY_API_KEY` w Keys (profil główny) |
| Token [CEIDG](https://dane.biznes.gov.pl) (darmowy, opcjonalny) | jednoosobowe działalności dla Łowcy | `CEIDG_TOKEN` w Keys przy profilu `jarvo-lowca` (Własne klucze); kroki: [LEADY.md](LEADY.md#token-ceidg) |
| Konto Telegram (opcja) | drugi kanał obok panelu, włączany `JARVO_TELEGRAM=1` ([§3](#3-telegram-opcja-bot-i-jarvo-hq)) | bot + supergrupa „Jarvo HQ” z tematami |
| Miejsce na backup (Backblaze B2, S3 albo SFTP) | nocne kopie restic | poza serwerem |

Limity kluczy OpenRouter na start (miesięcznie, do korekty po 2 tygodniach): `jarvo` 30 $, `jarvo-sherlock` 20 $,
`jarvo-web` 20 $, `jarvo-studio` 20 $ (obrazy), `jarvo-wideo` 30 $ (wideo AI), `jarvo-ads` 15 $, `jarvo-lowca` 10 $, `jarvo-mobile` 15 $, host 5 $. Klucz z limitem to bezpiecznik:
zapętlony agent nie wyczyści konta.

Przed wdrożeniem sprawdź, czy modele z `fleet.yaml` nadal istnieją (lokalnie albo na serwerze). Przy domyślnym
`openai-codex` skrypt nic nie sprawdza (dostawca nie ma publicznej listy modeli); ma sens dla zestawów
`openrouter`, `commandcode` i `commandcode-anthropic`:

```bash
JARVO_MODEL_PROVIDER=openrouter python3 scripts/check-models.py
```

---

## 1. Bootstrap serwera (root, jednorazowo)

```bash
ssh root@<IP-VPS>
curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/<gałąź>/scripts/bootstrap-vps.sh -o bootstrap-vps.sh
bash bootstrap-vps.sh --user jarvo --ssh-key "ssh-ed25519 AAAA… ty@laptop"
passwd jarvo                 # hasło tylko do sudo (logowanie SSH i tak wyłącznie kluczem)
```

Skrypt: aktualizacje i automatyczne łatki, swap 4 GB (swappiness 10), użytkownik `jarvo` (sudo, docker; bez hasła,
dlatego `passwd`), SSH tylko z kluczy i bez roota, UFW (tylko SSH), fail2ban, Docker + compose, Tailscale (bez
logowania), katalogi `/srv/jarvo/*`, usługa `jarvo-updater` (włączona, uruchamiasz ją po pierwszym wdrożeniu).

**Repo prywatne:** `raw.githubusercontent.com` nie wyda pliku bez tokenu, więc skrypt skopiuj z laptopa
(`scp scripts/bootstrap-vps.sh root@<IP-VPS>:`). Potem klucz tylko do odczytu (deploy key), klon i drugi przebieg
bootstrapu (jest idempotentny, a za drugim razem skopiuje szablony konfiguracji):

```bash
ssh jarvo@<IP-VPS>
ssh-keygen -t ed25519 -f ~/.ssh/jarvo_deploy -N "" && cat ~/.ssh/jarvo_deploy.pub
#   → GitHub: repo → Settings → Deploy keys → Add (bez "Allow write access")
cat >> ~/.ssh/config <<'EOF'
Host github.com
  IdentityFile ~/.ssh/jarvo_deploy
  IdentitiesOnly yes
EOF
git clone --branch <gałąź> git@github.com:jarojarojaro-jaro/JARVO.git /srv/jarvo/repo
sudo bash /srv/jarvo/repo/scripts/bootstrap-vps.sh --user jarvo
```

(Repo publiczne: wystarczy od razu `--repo https://github.com/jarojarojaro-jaro/JARVO.git --branch <gałąź>`.)

`<gałąź>`: `main` po scaleniu, do tego czasu gałąź robocza (`claude/epic-allen-qfjd0s`).

## 2. Tailscale

```bash
sudo tailscale up            # otwórz link i zaloguj serwer do swojej sieci
tailscale ip -4              # np. 100.101.102.103 → to będzie JARVO_BIND_IP
```

Zainstaluj Tailscale też na laptopie i telefonie. Od teraz łącz się przez `ssh jarvo@<ip-tailscale>`.

---

## 3. Telegram (opcja): bot i „Jarvo HQ”

**Kanałem floty jest panel Jarvo (HQ).** Rozmowa z agentem, raporty rutyn (rozmowa agenta i kanał „Aktualizacje”)
i powiadomienia są w panelu; build wpisuje bramie `platforms.telegram.enabled: false`, nie tworzy tras
(`gateway.profile_routes`) i daje rutynom cel `local` (Hermes zapisuje raport w `cron/output/`, panel go czyta).
Ten rozdział możesz pominąć.

**Włączenie Telegrama:** dopisz `JARVO_TELEGRAM=1` do pliku ustawień floty (`/srv/jarvo/compose/jarvo.env`, natywnie
`<dane>/jarvo/konfig/jarvo.env`), wykonaj kroki niżej i wdróż flotę (`deploy.sh --no-pull`, natywnie `jarvo instaluj`).
Bez tej zmiennej zmienne `TELEGRAM_*` nie mają skutku, `jarvo doctor` nie pokazuje wiersza o Telegramie,
a `jarvo telegram wyslij` kończy się kodem 3 i niczego nie wysyła. To jedyne miejsce z opisem opcji; pozostałe
dokumenty opisują Telegram tylko jako stan po jej włączeniu.

1. **Bot:** w [@BotFather](https://t.me/BotFather) → `/newbot` → nazwa (np. „Jarvo”) → zapisz **token**.
2. **Prywatność:** `/setprivacy` → wybierz bota → **Disable**. Bez tego bot w grupie widzi tylko komendy i @wzmianki.
3. **Twoje ID:** napisz do [@userinfobot](https://t.me/userinfobot) → liczba `Id` = `TELEGRAM_OWNER_ID`.
4. **Supergrupa:** nowa grupa „Jarvo HQ” → Ustawienia → **Tematy (Topics): włącz**. Dodaj bota
   (**po** zmianie prywatności; jeśli był dodany wcześniej: usuń i dodaj ponownie) i nadaj mu admina.
5. **Tematy:** temat General nazywa się „JARVO” i należy do Jarva; własny wątek ma tylko agent biznesowy z nakładki
   (np. `JARODEV`) i sesja zewnętrzna (`KERNEL`). Specjaliści (Sherlock, Web, Studio, Wideograf, Ads, Łowca,
   Aplikacje) wątków nie mają: pracują przez Jarva (decyzja 16.11). Wątki zakłada i nazywa (krótka nazwa wielkimi literami,
   General przez `editGeneralForumTopic`; powtórka niczego nie zmienia) `jarvo telegram tematy`; bot potrzebuje prawa
   „Zarządzanie tematami”. Adresata wybierasz tematem.
   **Dom Jarva (decyzja 17.11):** wszystko, co Jarvo wysyła sam, idzie do tematu JARVO: rutyny (patrol, brief, przegląd
   tygodnia, świeżość wiedzy, nowe wersje; `deliver` = `HOME_DELIVER` z `scripts/build.py`), wyniki kart i blokady
   `needs_input` (wtyczka `jarvo-wiedza`, `cisza_tablicy.py`, przenosi subskrypcję karty z DM do tematu JARVO),
   powiadomienia bramy (`TELEGRAM_HOME_CHANNEL` w `<dane>/.env` = grupa, bez wątku; ustawia `jarvo telegram tematy`
   i `ustaw`), `jarvo telegram test` i `jarvo telegram wyslij` bez `--czat`. DM z botem zostaje wejściem zapasowym:
   Jarvo odpowiada tam na Twoje wiadomości, ale sam nic do DM nie wysyła; „… gpu” z DM idzie do Kernela, a jego odpowiedź
   przychodzi w temacie KERNEL. Bez grupy domem Jarva jest DM. Układ pokazuje `jarvo telegram status`.
   **Sprawdzenie po wdrożeniu:** `jarvo telegram tematy` (nazwy, trasy, kanał domowy, wdrożenie i restart bramy), potem
   `jarvo telegram status`, `jarvo telegram test --bez-rutyn` (wiadomość w JARVO) i po jednej wiadomości właściciela:
   w JARVO (odpowiada Jarvo w JARVO), w JARODEV (odpowiada Jarodev), w KERNEL (potwierdzenie „📥 Kernel”, odpowiedź
   w KERNEL) i w DM (odpowiedź Jarva w DM; „… gpu” z DM: odpowiedź w KERNEL).
6. **ID grupy i wątków** (zanim uruchomisz flotę, bo gateway przejmie odbieranie wiadomości):
   napisz po jednej wiadomości w każdym temacie, potem:
   ```bash
   curl -s "https://api.telegram.org/bot<TOKEN>/getUpdates" | jq '.result[].message | {chat: .chat.id, thread: .message_thread_id, text}'
   ```
   `chat` (zaczyna się od `-100`) → `TELEGRAM_HQ_CHAT_ID`, `thread` dla każdego tematu → `TELEGRAM_TOPIC_*`.
   Alternatywa: w aplikacji „Kopiuj link” do tematu → `https://t.me/c/<grupa>/<ID-wątku>`.
   **Natywnie (bez ręcznego kopiowania ID):** właściciel pisze w grupie „start”; bot zapisuje grupę i wątek i mówi,
   że wątki agentów założy `jarvo telegram tematy` w terminalu tego komputera: polecenie zakłada brakujące wątki, a gdy
   bot zna tylko numer grupy sprzed włączenia tematów, samo pobiera nowy numer supergrupy (Telegram podaje go
   w błędzie wysyłki, `migrate_to_chat_id`). W instalacji z inżynierem floty (plik zleceń `missions/DLA-CLAUDE.md`
   istnieje) bot dopisuje mu to polecenie jako zlecenie, a właściciel nie uruchamia niczego na serwerze.

---

## 4. Konfiguracja na serwerze

Wszystkie pliki mają już szablony (utworzył je bootstrap). `compose/.env` ma tryb 600. Pliki w `secrets/`
mają tryb 640 i grupę `10000` (użytkownik `hermes` w kontenerze), bo instalator floty czyta je z kontenera.
Nowe pliki w tym katalogu dziedziczą grupę (setgid), a przy ręcznym kopiowaniu użyj
`sudo chgrp 10000 plik && chmod 640 plik`.

**`/srv/jarvo/compose/.env`** (docker compose):
```ini
JARVO_BIND_IP=100.101.102.103      # IP Tailscale: dashboard i panele tylko w Twojej sieci
SEARXNG_SECRET=…                  # wygenerowany przez bootstrap, zostaw
DASHBOARD_PASSWORD=…              # hasło do dashboardu (użytkownik: jarvo), wygenerowane przez bootstrap
HERMES_MEM_LIMIT=5g               # sufit RAM kontenera Hermesa (VPS 8 GB); przy 16 GB można 10g; mniej pamięci
                                  # w Dockerze → scripts/limity.py obniża sumę limitów (compose/.limity-auto)
HERMES_CPUS=4                      # sufit CPU; deploy.sh obniża go do liczby procesorów maszyny
JARVO_EXTRAS=                      # opcjonalnie: rembg media office docling manim (więcej dysku, nie RAM); Wideograf: lemo mgaudio
```

**`/srv/jarvo/compose/jarvo.env`** (ustawienia floty i dostawca modeli, nie sekrety; linie `TELEGRAM_*` tylko z opcją
Telegrama, §3):
```ini
JARVO_TELEGRAM=1                    # opcja: bez tej linii kanałem jest tylko panel
TELEGRAM_OWNER_ID=123456789
TELEGRAM_HQ_CHAT_ID=-1001234567890
TELEGRAM_TOPIC_SKLEP=2              # wątek agenta biznesowego z nakładki (przykład); specjaliści bez wątków
JARVO_MODEL_PROVIDER=              # puste = openai-codex (niżej: „Dostawca modeli”)
```

**`/srv/jarvo/secrets/host.env`** (gateway):
```ini
TELEGRAM_BOT_TOKEN=…
TELEGRAM_ALLOWED_USERS=123456789
TELEGRAM_GROUP_ALLOWED_USERS=123456789
TELEGRAM_REQUIRE_MENTION=false
OPENROUTER_API_KEY=sk-or-v1-…     # klucz "host" (niski limit)
```

**`/srv/jarvo/secrets/<agent>.env`** dla `jarvo`, `jarvo-sherlock`, `jarvo-web`, `jarvo-studio`, `jarvo-wideo`, `jarvo-ads`, `jarvo-lowca`, `jarvo-mobile`:
```ini
OPENROUTER_API_KEY=sk-or-v1-…     # osobny klucz na agenta
```
Opcjonalne klucze (wdrożenia stron, Postiz) są opisane w komentarzach szablonów. Agent bez własnego klucza
dostaje klucz hosta (blok „klucze wspólne”, `scripts/share_keys.py`), czyli jego niski limit; `install-fleet.sh`
ostrzega tylko, gdy brakuje całego pliku `secrets/<agent>.env`.

---

### Dostawca modeli (OpenAI, OpenRouter, CommandCode…)

Domyślnie agenci używają OpenAI przez logowanie ChatGPT (`openai-codex`, model gpt-6-luna; zaloguj się
w dashboardzie: Models → Login przy profilu „default”). OpenRouter służy wtedy do obrazów i wideo AI.
Inny dostawca dla całej floty: w `compose/jarvo.env` ustaw `JARVO_MODEL_PROVIDER` na nazwę zestawu
z `fleet.yaml` → `models.presets` (`openrouter`: Claude przez OpenRouter, `commandcode-anthropic`: Claude
przez CommandCode, `commandcode`: DeepSeek/Kimi przez CommandCode) i wdroż. Pojedyncze modele:
`JARVO_MODEL_FRONTIER` / `_STRONG` / `_FAST`, model zapasowy `JARVO_MODEL_FALLBACK` (albo `off`;
domyślne zapasowe: `fleet.yaml` → `models.fallback`). Lokalnie jednym poleceniem:
`JARVO_MODEL_PROVIDER=commandcode bash scripts/local-up.sh`. Host (zadania pomocnicze
kanbana) dostaje najszybszy model zestawu, chyba że wybrano mu model ręcznie przez `/model`.
`make models` sprawdza, czy modele wybranego zestawu istnieją u dostawcy (przy `openai-codex` nic nie sprawdza).

### Klucze dostawców i logowanie (OAuth)

Każdy agent floty to osobny profil Hermesa z własnym `.env`, a Hermes celowo ich nie miesza (izolacja kluczy
przy multipleksowaniu). Żeby nie wpisywać klucza osiem razy:

- **Klucze API** (CommandCode, OpenRouter, OpenCode, Exa…) dodawaj w dashboardzie **Keys przy profilu
  „default”**. Jarvo HQ w ciągu kilku sekund kopiuje je do wszystkich agentów (`scripts/share_keys.py`, blok
  „klucze wspólne” na końcu `.env` agenta). Dzielone są tylko klucze dostawców i narzędzi; tokeny
  komunikatorów (Telegram, Discord…) zostają tam, gdzie je wpisano.
- **Inny klucz dla jednego agenta:** wybierz go w lewym górnym rogu i ustaw klucz w Keys. Ma pierwszeństwo
  przed wspólnym i synchronizacja go nie nadpisze.
- **Logowanie OAuth** (ChatGPT/Codex, Nous Portal, Copilot…): zaloguj się raz, przy profilu „default”.
  Agenci korzystają z niego sami (Hermes czyta główny `auth.json` jako zapas dla profili).
  Nie loguj się na to samo konto osobno w agentach.

## 5. Pierwsze wdrożenie

```bash
cd /srv/jarvo/repo
bash scripts/deploy.sh --first-run
```

Co się dzieje (i co powinieneś zobaczyć):

| Krok | Oczekiwany wynik |
|---|---|
| budowa obrazu `jarvo-hermes:local` | kilkanaście minut za pierwszym razem |
| start usług | `hermes`, `searxng`, `valkey` w stanie `running` |
| walidacja repo | `Walidacja: 0 błędów` |
| build dystrybucji | `✓ jarvo: … skilli, 5 rutyn cron`, `✓ jarvo-sherlock: …` itd., `✓ skan skilli: … (… znanych wyjątków, … ostrzeżeń)`; brak linii `!` o wyjątkach skanu (z opcją Telegrama także o Telegramie) |
| instalacja floty | `Instalacja profilu …` ×8, `✅ Flota zainstalowana` |
| healthchecki | `✓` przy narzędziach, `○` przy opcjonalnych (dodatki `JARVO_EXTRAS`, narzędzia Wideografa z `narzedzia.py`, klucze Pexels/Pixabay, postiz, skarbiec); każdy `✗` sprawdź w sekcji 10 |

Przed pierwszym wdrożeniem zaloguj się do Docker Hub (`docker login`), żeby nie trafić na limit pobrań.

Wersje obrazów przypina repo, nic nie trzeba przypinać ręcznie: Hermesa `ARG HERMES_IMAGE` w `infra/Dockerfile`,
usługi (SearXNG, Valkey, monitoring, telefon testowy) tag i digest w `infra/docker-compose.yml`
([SOURCES.md](SOURCES.md#1-platforma)). Nowa wersja przychodzi z aktualizacją repo po przeglądzie; dawne `IMAGE_*`
z ruchomym tagiem albo z digestem z usuniętego `pin-images.sh` `deploy.sh` czyści w `compose/.env` sam.

Uruchom też pomocnika aktualizacji (przycisk „Aktualizuj” w dashboardzie; bootstrap tylko go włączył):

```bash
sudo systemctl start jarvo-updater
```

## 6. Test dymny (smoke test)

1. **DM z botem:** „Cześć, kim jesteś i kogo masz w zespole?” → odpowiada Jarvo i wymienia 7 specjalistów.
2. **Temat Sherlock:** „Jaka jest aktualna stawka VAT na usługi IT w Polsce? Podaj źródło.” → odpowiada Sherlock.
3. **Misja przez Jarva (DM):** „Sprawdź 3 konkurentów kawiarni specialty w Krakowie i przygotuj szkic landing page’a.”
   Jarvo powinien potwierdzić zlecenie efektami, a na tablicy pojawić się karty:
   ```bash
   docker exec -u hermes jarvo-hermes hermes kanban list
   ```
   Po kilku–kilkunastu minutach: recenzja Jarva (status `review` → `done` albo prośba o poprawki) i raport w DM.
4. **Aplikacja Jarvo:** `http://<ip-tailscale>:9119/jarvo` (zakładka **Jarvo**, pierwsza w menu, nad CHAT; adres `/` prowadzi tam sam; obok **Wiedza** z grafem skarbca: po wdrożeniu
   widać huby 10 agentów), login `jarvo` + `DASHBOARD_PASSWORD`
   z `compose/.env`. To aplikacja czatu: ekran startu (powitanie, jedno zdanie gotowości, gdy brakuje modelu albo profilu
   właściciela), rozmowy z Jarvem i agentami, ustawienia w szufladzie (pozycja **Ustawienia** w pasku), [HQ.md](HQ.md). Na `/jarvo` menu Hermesa jest schowane;
   pozostałe strony dashboardu (sesje, cron, logi, konfiguracja) otwiera **Ustawienia › Konto › Klasyczny panel**.
   Kontrola: `/api/plugins/jarvo-hq/health` po zalogowaniu pokazuje klucze API profili i dostępność gatewaya.
   Zapisy wtyczek (`POST` do `/api/plugins/…`) skryptem lub `curl` wymagają nagłówka `X-Jarvo-Request: 1` (ochrona
   zapisu, [HQ.md §3](HQ.md#3-bezpieczeństwo)); bez niego 403 `{"blad": {"kod": "csrf"}}`.

## 7. Włączenie rutyn i onboarding

Na własnym komputerze (instalator, polecenie `jarvo`) rutyny Jarva (patrol co 30 min, poranny brief, przegląd
tygodnia, świeżość wiedzy) włączają się same, gdy mózg jest podłączony; `jarvo rutyny off` wyłącza je na stałe,
a `jarvo rutyny on` włącza z powrotem ([BOSS.md §4](BOSS.md#4-pilnowanie-nic-nie-ginie)).

Na VPS z kontenerem instalują się wstrzymane. Gdy panel działa i odpowiada Ci Jarvo:

```bash
bash scripts/deploy.sh --no-pull --resume-cron
docker exec -u hermes jarvo-hermes hermes -p jarvo cron list
```

**Agenci biznesowi** ([FLEET.md](FLEET.md#agenci-biznesowi)) mają własne rutyny dnia, też wstrzymane
(`paused: true`), i `--resume-cron` ich nie rusza. Włączasz je sam, gdy agent ma czym pracować (przykład `jarvo-sklep`):

```bash
jarvo telefon on --phoneuse <ścieżka PHONEUSE>    # raz, jeśli telefon jeszcze nie jest włączony dla floty
jarvo telefon przydziel jarvo-sklep <telefon>     # jeden telefon (lista: list_phones)
hermes -p jarvo-sklep cron resume sklep-dzien     # w kontenerze: docker exec -u hermes jarvo-hermes hermes …
```

**Instalacja z prywatną nakładką** (agenci biznesowi spoza publicznego repo): sklonuj swoje prywatne repo nakładki
do `<root>/nakladka` (Linux `~/.local/share/jarvo/nakladka`, macOS `~/.jarvo/nakladka`, Windows
`%LOCALAPPDATA%\Jarvo\nakladka`) albo ustaw `JARVO_NAKLADKA=<katalog>`, potem `jarvo update`. Update robi najpierw
`git pull --ff-only` nakładki (błąd tylko w logu, update idzie dalej), a `jarvo status` pokazuje `nakładka: <ścieżka>
<commit>`. Rozmowa z agentem jest w panelu; z opcją Telegrama jego wątek to `TELEGRAM_TOPIC_<TEMAT>` w `jarvo.env` (np. `TELEGRAM_TOPIC_SKLEP`, `jarvo telegram tematy`); klucze
agenta: zwykły plik `secrets/<agent>.env`, nigdy w repo nakładki. Wyłączenie: usuń katalog (albo zmienną) i `jarvo update`.


Potem napisz do Jarva: **„Zróbmy onboarding.”** Wywiad (15–20 min) wypełnia `knowledge/user/USER.md` i pamięć
o Tobie, z której korzystają wszyscy agenci. Brand kity dodajesz poleceniem: „Naucz się marki z https://…”.

## 8. Backupy, monitoring, zamknięcie SSH

**Backup (restic):** dane dostępowe trzymamy w `/srv/jarvo/restic.env` (root, 600), celowo **poza**
`/srv/jarvo/secrets`, bo ten katalog jest widoczny w kontenerze agentów.
```bash
sudo install -m 600 /dev/null /srv/jarvo/restic.env
sudo nano /srv/jarvo/restic.env
#   RESTIC_REPOSITORY=b2:jarvo-backup:/vps
#   RESTIC_PASSWORD=…            # zapisz TAKŻE poza serwerem (menedżer haseł)
#   B2_ACCOUNT_ID=…
#   B2_ACCOUNT_KEY=…
sudo bash /srv/jarvo/repo/scripts/backup.sh          # pierwszy przebieg ręcznie
sudo crontab -e
# 15 3 * * * /srv/jarvo/repo/scripts/backup.sh >> /srv/jarvo/backups/backup.log 2>&1
# 40 4 1 * * /srv/jarvo/repo/scripts/restore-test.sh >> /srv/jarvo/backups/restore-test.log 2>&1
```

Bazy SQLite (`state.db` i `kanban.db` profili, rozmowy aplikacji `jarvo/state/rozmowy.db`) `backup.sh` kopiuje przez
`sqlite3.Connection.backup()` w Pythonie 3, bez zatrzymywania floty. W `backups/stage/run-*/` są `bazy.json` i katalog `sqlite/` ze ścieżkami względem `data/hermes/`. Test porównuje spis, sumy plików i integralność baz oraz odczytuje rozmowy, jeśli były w kopii. Stare kopie bez spisu wymagają ręcznej kontroli. Ręczna
kopia rozmów (`umask 077`, bo kopia ma treść rozmów i nie może być czytelna dla innych):
`(umask 077; sqlite3 /srv/jarvo/data/hermes/jarvo/state/rozmowy.db ".backup '/srv/jarvo/backups/rozmowy.db'")`.
Obok leżą kopie sprzed migracji schematu (`rozmowy.db.bak-v<wersja>`, dwie ostatnie) i `agenci.json` (agenci testowi
E2E). Przywrócenie rozmów z kopii: zatrzymaj sam dashboard (silnik rozmów działa w jego procesie), podmień plik
i usuń `-wal`/`-shm` starej bazy, uruchom dashboard:

```bash
docker exec jarvo-hermes /command/s6-svc -wd -T 40000 -d /run/service/dashboard
cd /srv/jarvo/data/hermes/jarvo/state && rm -f rozmowy.db-wal rozmowy.db-shm \
  && cp /srv/jarvo/backups/rozmowy.db rozmowy.db      # cp na istniejący plik: zostają właściciel i prawa
docker exec jarvo-hermes /command/s6-svc -u /run/service/dashboard
```

Wpisy i przebiegi nowsze niż kopia znikają z aplikacji; odpowiedzi agentów z tego czasu zostają w `state.db` profili
i oś czasu pokaże je jako pozycje spoza aplikacji. Sesje Hermesa należące do rozmów aplikacji nie są usuwane razem z rozmową: rozmowa z kosza znika po 30 dniach,
a jej sesje zostają w `state.db` profilu ([HQ.md §2d](HQ.md#2d-rozmowy-magazyn-czytnik-wzmianki-kontekst)).

**Monitoring (opcjonalnie):** `bash scripts/deploy.sh --no-pull --monitoring`, potem Uptime Kuma
`http://<ip-tailscale>:3001` (monitory: dashboard 9119, SearXNG; w Settings → About wyłącz „Show update if available”,
inaczej co 48 h pyta `uptime.kuma.pet` o nową wersję, a zmiennej na to nie ma) i Beszel `http://<ip-tailscale>:8090`
(klucz agenta z panelu → `BESZEL_AGENT_KEY` w `compose/.env` → ponownie `--monitoring`; system dodaj z hostem
`/beszel_socket/beszel.sock`: agent słucha na gnieździe unix wspólnym z hubem, bez portu na hoście, i nie pyta
rejestrów o nowe obrazy, `DOCKER_IMAGE_CHECK=false`).

**Telefon testowy Twórcy aplikacji (opcjonalnie):** `JARVO_LOCAL=/srv/jarvo bash bin/jarvo android on` sprawdza jądro
(`/dev/kvm` → emulator Google, inaczej moduł `binder_linux` → Redroid, w razie potrzeby doinstalowuje
`linux-modules-extra`), zapisuje `COMPOSE_PROFILES` w `compose/.env` (kolejne `deploy.sh` go pamiętają), startuje
Androida i ekran, czeka na start systemu i wypisuje link do ekranu (`http://<ip-tailscale>:9122/<token>/`, 12 h; w HQ
przycisk 📱 w panelu Twórcy aplikacji). Wyłączenie zwalnia RAM: `bin/jarvo android off`; stan: `bin/jarvo android status`.

**Komputer Jarva (opcjonalnie, computer use):** `JARVO_LOCAL=/srv/jarvo bash bin/jarvo komputer on` buduje obraz
`jarvo-komputer:local` z `infra/komputer/`, zapisuje profil `komputer` w `COMPOSE_PROFILES` i publiczne adresy serwera
w `KOMPUTER_BLOKADA` (Komputer nie sięga do nich ani do sieci lokalnej), startuje pulpit i czeka na healthcheck.
Bierze ok. 0,3 GB w spoczynku, do 2 GB w pracy (`KOMPUTER_MEM_LIMIT`). Stan: `bin/jarvo komputer status`;
wyłączenie: `bin/jarvo komputer off`; skasowanie zalogowań i historii: `bin/jarvo komputer wyczysc`; świeże poprawki
Debiana i Chromium: `bin/jarvo update` raz w tygodniu bierze je sam, od razu `bin/jarvo komputer odswiez` (`status` ostrzega,
gdy obraz ma ponad 14 dni). Gdy nie wstaje: `bin/jarvo logs komputer` (start pokazuje wynik
próby filtra ruchu). Zatrzymanie agenta od razu: `bin/jarvo komputer pauza` (patrzeć może, działać nie), wznowienie
tylko przez Ciebie: `bin/jarvo komputer wznow` (także gdy Jarvo czeka na Ciebie: `status` pokazuje jego prośbę,
np. „zaloguj się do panelu”); decyzje twardych zasad: `bin/jarvo komputer dziennik 50`. Test
całej drogi flota → wejście → sterownik → Chromium po zmianie w `infra/komputer/`: `bash scripts/komputer-test.sh`
(79 sprawdzeń, kod 0 tylko przy komplecie). Szczegóły: [KOMPUTER.md §5](KOMPUTER.md#5-komputer-jarva-infrakomputer-k1)
i [§6](KOMPUTER.md#6-wejście-sterownika-i-twarde-zasady-infrakomputerwejsciepy-zasadypy-k2).

**SSH tylko przez Tailscale** (gdy `ssh jarvo@<ip-tailscale>` działa):
```bash
sudo bash /srv/jarvo/repo/scripts/bootstrap-vps.sh --lock-ssh
```

---

## 9. Codzienna obsługa

| Zadanie | Komenda |
|---|---|
| wdrożenie zmian z repo | `bash scripts/deploy.sh` (pull → walidacja → build → aktualizacja profili → restart gatewaya) |
| przebudowa obrazu (nowe narzędzia) | `bash scripts/deploy.sh --rebuild` (automatycznie, gdy zmienił się `infra/Dockerfile`, `infra/node/`, `infra/python/`, `infra/bin/` albo `branding/`) |
| aktualizacja Hermesa | nowa wersja (tag + digest) w `ARG HERMES_IMAGE` w `infra/Dockerfile`, domyślnej w `infra/docker-compose.yml` i `fleet.yaml` → push (CI buduje obraz floty) → `deploy.sh` u każdego pobiera gotowy obraz. Próba na jednej maszynie: `HERMES_IMAGE=…` w `compose/.env` → `deploy.sh --rebuild` (buduje na miejscu) |
| evals (staging, izolowane dane) | `bash scripts/evals-staging.sh --agent jarvo` (koszt: klucze agentów + sędzia) |
| evals: pomiar przed zmianą i po ([RSI.md](RSI.md) §4) | `bash scripts/evals-staging.sh --agent jarvo-web --powtorzenia 3 --ustaw-odniesienie`, potem bez `--ustaw-odniesienie`; trend: `python3 scripts/evals-wyniki.py --wyniki /srv/jarvo/staging/hermes/eval-results trend` |
| kuźnia skilli: poprawka jednego skilla z pomiarem ([RSI.md](RSI.md) §6) | `bash scripts/kuznia.sh --agent jarvo-web --skill web/nowa-strona --proponuj` (albo `--kandydat moj-SKILL.md`), `--powtorzenia 3 --budzet 5`; raport w `/opt/data/jarvo/kuznia/<id>/raport.md`, przy wygranej karta w HQ → Decyzje; po Twoim „ok” patch idzie do repo jak każda zmiana |
| red team (ataki promptfoo, tylko środowisko testowe) | `bash scripts/redteam.sh` albo `bash scripts/redteam.sh --filtr ads` (koszt: tokeny modeli) |
| nowości w repo, z których bierzemy (skille, style, wzorce) | `make zrodla` (`python3 scripts/zrodla.py sprawdz`): commity od ostatniego przeglądu, nowe katalogi i skille, ⚠ zmiana licencji; spis w [`vendor/zrodla.yaml`](../vendor/zrodla.yaml). Rutyna Claude Code „Źródła Jarva” robi to w poniedziałki, środy i piątki rano i przysyła propozycje; **nic nie wdraża bez Twojej zgody**. Po przeglądzie `zrodla.py przejrzane <nazwa>` |
| skille, które agenci zmienili sami | czekają w poczekalni ([RSI.md](RSI.md) §5): `docker exec -u hermes jarvo-hermes python3 /opt/data/profiles/jarvo/scripts/poczekalnia.py lista`, decyzja przez Jarva w przeglądzie tygodnia (`zatwierdz <agent> <id> --odcisk …` albo `odrzuc`); `bash scripts/harvest-skills.sh > harvest.md` pokazuje zatwierdzone i czekające do przeniesienia do repo |
| skarbiec wiedzy (drugi mózg floty) | zakładka **Wiedza** (`:9119/wiedza`): graf, notatki, orzeczenia (Twoje korekty), skrzynka szkiców; ręczna kompilacja `docker exec -u hermes jarvo-hermes bash /opt/jarvo/repo/scripts/wiedza-kompiluj.sh` (`--na-sucho` = podgląd); szczegóły [WIEDZA.md](WIEDZA.md) |
| nowy agent | lokalnie `make new-agent NAME=jarvo-x TITLE="…"`, uzupełnienie, `make validate`, status `active`, deploy |
| stan floty | `docker exec -u hermes jarvo-hermes hermes kanban stats`, `… hermes gateway status` |
| logi | `docker logs -f jarvo-hermes`, `/srv/jarvo/data/hermes/logs/`; logi kontenerów mają rotację (sterownik `local`, do 3 × 10 MB na kontener, `infra/docker-compose.yml`), więc nie zapychają dysku. Silnik rozmów aplikacji pisze też do `/srv/jarvo/data/hermes/logs/jarvo-hq.log` (5 × 2 MB, tylko właściciel pliku; przejścia przebiegów, połączenia strumienia, odmowy ochrony zapisu, bez treści rozmów) |
| stan silnika rozmów aplikacji | `curl -s -b <ciasteczko logowania> http://127.0.0.1:9119/api/plugins/jarvo-hq/health` (zalogowana przeglądarka: ta sama ścieżka): `silnik` (`ok`, `start`, `awaria` po 3 restartach, `zamkniety`, `wylaczony`; poza `ok` też `silnik_blad` z nazwą typu wyjątku), `rozmowy` (aktywne przebiegi, kolejka, limit: domyślnie z liczby rdzeni, 5 przy 4 rdzeniach, nadpisuje `JARVO_HQ_MAX_PRZEBIEGOW` w `compose/.env`), `strumien`, `obserwator`, `schemat_hermesa`, `sesje_nieprzypiete`, `csrf_odmowy` |
| wycofanie zmiany | `git checkout <tag-albo-commit> && bash scripts/deploy.sh --no-pull` (z `--rebuild`, gdy różni się `infra/` albo `branding/`) |
| koszty | modele `openai-codex`: plan ChatGPT; OpenRouter → Activity (obrazy, wideo, zestaw `openrouter`; per klucz = per agent), dashboard Hermesa |

Zasada: **na serwerze nic nie edytujemy ręcznie** (poza plikami env). Zmiana = commit w repo + `deploy.sh`.
Wyjątek to skille tworzone przez agentów: czekają w poczekalni na Twoją zgodę, potem zbiera je `harvest-skills.sh`.

### Aktualizacje z panelu

Gdy na GitHubie jest nowsza wersja, w aplikacji Jarvo na dole paska rozmów pojawia się odznaka **⬆ N** (N = liczba
nowych zmian). Otwiera **Ustawienia › System › Aktualizacja**: **Aktualizuj** robi `git pull` i wdrożenie
(z przebudową obrazu, gdy trzeba). Gdy agenci akurat pracują (`/opt/data/jarvo/state/praca.json`), aplikacja
najpierw pyta: **Zaktualizuj, gdy skończą** (domyślnie: prośba do pomocnika idzie 30 s po końcu pracy; do tego
czasu w Systemie są **Aktualizuj teraz** i **Anuluj czekanie**, a po 2 h jedno przypomnienie), **Aktualizuj teraz**
(przerywa pracę; przerwane tury wznawia **Ponów**; przy karcie kanbana w toku natywnie i tak czeka na jej koniec)
albo **Anuluj**; okno zamyka też × i Esc. Po wdrożeniu karta z niedokończonym szkicem
albo widoczna pokazuje pasek „Nowa wersja Jarva” z **Odśwież**, a schowana i bezczynna odświeża się sama.
Na klasycznych stronach dashboardu w menu bocznym jest nadal **„⬆ Aktualizacja (n)”** (od chwili, gdy zakładka
Jarvo wczytała się w tej karcie przeglądarki): klik pokazuje listę zmian, **„Aktualizuj teraz”** wdraża, a na koniec
pokazuje **„Odśwież stronę”** (bez samodzielnego odświeżenia, żeby nie przepadł szkic ani praca w toku). Pomocnik sprawdza GitHuba co minutę; z `JARVO_AUTO_UPDATE=1`
(lokalnie: `JARVO_AUTO_UPDATE=1 jarvo autostart on` albo `JARVO_AUTO_UPDATE=1 jarvo up`) instaluje nowe wersje sam, bez klikania. Robi to pomocnik na hoście
(`scripts/updater.py`), bo kontener celowo nie ma dostępu do Dockera: panel może tylko poprosić o
sprawdzenie albo aktualizację tej samej gałęzi. Na VPS działa jako usługa `jarvo-updater` (start: §5;
`sudo systemctl status jarvo-updater`, log: `journalctl -u jarvo-updater`; `JARVO_AUTO_UPDATE=1` przez
`sudo systemctl edit jarvo-updater` → `[Service]` `Environment=JARVO_AUTO_UPDATE=1`); lokalnie uruchamia go
`jarvo up` (`scripts/local-up.sh`): jako usługę `systemd --user` `jarvo-updater` (`jarvo autostart on`, log:
`journalctl --user -u jarvo-updater`) albo, bez systemd, proces w tle do wylogowania (log: `~/jarvo-local/updater.log`).
Gdy nie działa, pozycja w menu się nie pojawia.

### Wyniki agentów w przeglądarce
Flota działa w kontenerze, więc serwer uruchomiony przez agenta (`localhost:8000`, `npm run dev`) jest dla
przeglądarki nieosiągalny. Wyniki otwiera **▶ Odpal** (w aplikacji Jarvo **Odpal** na karcie pliku) albo link, który agent robi poleceniem
`python3 /opt/jarvo/repo/scripts/jarvo_link.py <plik albo katalog>` (serwer podglądu na porcie 9120, ten sam
`JARVO_BIND_IP` co dashboard; link ważny 7 dni). Pliki wysłane w czacie HQ leżą w `/opt/data/jarvo/inbox/<data>/`.

## 10. Rozwiązywanie problemów

| Objaw | Przyczyna i naprawa |
|---|---|
| bot milczy w grupie, w DM odpowiada | prywatność bota włączona albo bot dodany przed jej wyłączeniem → `/setprivacy` Disable, usuń i dodaj bota |
| (opcja Telegrama) w temacie odpowiada Jarvo zamiast snajpera | złe `TELEGRAM_TOPIC_*` → popraw `jarvo.env`, `deploy.sh --no-pull`; build wypisuje `!` przy brakach |
| karty wiszą w `ready` | nie działa dispatcher: `hermes gateway status`; patrol zgłosi to sam po 20 min |
| karta w `blocked` `capability` | brak narzędzia albo klucza: Jarvo pyta w kolejce decyzji; dopisz klucz do `secrets/<agent>.env`, `deploy.sh --no-pull` |
| agent odpowiada błędem 401/402 | `openai-codex`: wygasłe logowanie ChatGPT → ponów Models → Login przy profilu „default”; zestaw `openrouter`: zły klucz OpenRouter albo wyczerpany limit kredytów tego klucza |
| `✗` w healthchecku narzędzia | `docker exec -u hermes jarvo-hermes bash -c '<komenda z toolbox.yaml>'` (nie `bash -lc`: powłoka logowania zeruje `PATH` obrazu) i przebudowa obrazu, jeśli brakuje pakietu |
| build: „Skan skilli: N ustaleń high/critical bez wyjątku” | nowa wersja źródła w locku albo nowy skill ma podejrzany fragment. Przeczytaj każde ustalenie w kontekście (`python3 scripts/skan_skilli.py <katalog skilla>`): fałszywy alarm → wpis w `vendor/skan-wyjatki.yaml` z powodem i rev; prawdziwy problem → nie bierzemy tej wersji (cofnij `rev`) |
| walidacja przy deployu nie przechodzi | deploy zatrzymuje się przed zmianą floty; popraw błąd w repo (lokalnie `make validate`) |
| `install-fleet.sh`: „nieczytelny” przy sekretach | złe uprawnienia `secrets/` → `sudo chgrp -R 10000 /srv/jarvo/secrets && sudo chmod 2750 /srv/jarvo/secrets && sudo chmod 640 /srv/jarvo/secrets/*.env` |
| `toomanyrequests: You have reached your unauthenticated pull rate limit` | limit Docker Hub → `docker login` (darmowe konto) i ponów `deploy.sh` |
| brak miejsca na dysku | `docker system prune`, stare rendery w `/srv/jarvo/data/hermes/jarvo/workspaces/*/` |
| mało RAM-u, OOM w `docker logs` / `dmesg` | `docker stats`; zmniejsz `kanban.max_in_progress` w `profiles/_host/config.yaml` (domyślnie 3) i `deploy.sh --no-pull`; sprawdź swap (`swapon --show`) |
| pierwsza wiadomość głosowa długo się przetwarza | pobiera się model Parakeet (0,65 GB) do `/srv/jarvo/data/hermes/jarvo/models`; raz. Z góry: `docker exec -u hermes jarvo-hermes jarvo-stt --prefetch` |
| typografia bez napisu za osobą, w logu „maska osoby niedostępna” | model MODNet (26 MB) pobiera się przy pierwszym planie do `/srv/jarvo/data/hermes/jarvo/models/modnet`; bez sieci plan idzie bez maski. Z góry: `docker exec -u hermes jarvo-hermes /opt/jarvo/venv/bin/python /opt/data/profiles/jarvo-wideo/scripts/maska.py model` |
| rolka z clipmakera skadrowana na środek, w logu „wykrywanie twarzy niedostępne” | model YuNet (230 KB) pobiera się przy pierwszym `klipy.py zbuduj` do `/srv/jarvo/data/hermes/jarvo/models/yunet`; bez sieci kadr idzie z planu albo ze środka, a rolka nie ma okładki ani sprawdzenia pierwszej klatki. Z góry: `docker exec -u hermes jarvo-hermes /opt/jarvo/venv/bin/python /opt/data/profiles/jarvo-wideo/scripts/twarze.py model` |
| aplikacja: tura agenta stoi na „czeka na swoją kolej” (`czeka_na_ture`) | sesję tego agenta zajmuje inna tura (budzenie po karcie kanbana, cron); przebieg ruszy sam, gdy ona się skończy. Długo trwa: **Zatrzymaj** w aplikacji albo poczekaj; przebieg, który pracuje ponad 2 h, ma w `/przebiegi/<id>` znacznik `dlugo` (`JARVO_HQ_DLUGO_S`) |
| aplikacja: przebieg stoi w `przyjety` albo `pracuje` bez tekstu | stan w `/api/plugins/jarvo-hq/przebiegi/<id>` (zalogowana przeglądarka): `czeka_na_zgode` = agent czeka na decyzję (po `approvals.timeout` profilu zgoda wygasa i polecenie się nie wykona), `odlaczony: true` = po restarcie dashboardu przebieg jest odpytywany co 2 s. Przejścia są w `jarvo-hq.log` (`grep <id przebiegu>`). Strażnik pyta bramę po 90 s ciszy; `zgubione` dopiero, gdy brama nie zna przebiegu i 10 min nic nie przybyło. Zawsze można **Zatrzymaj**, potem **Ponów** |
| aplikacja: przebieg kończy się `blad` z kodem `klucz` | profil nie ma `API_SERVER_KEY` w `.env` (`/srv/jarvo/data/hermes/profiles/<agent>/.env`) albo klucz się rozjechał z bramą; `deploy.sh --no-pull` dopisuje brakujący klucz (`install-fleet.sh`, krok 3b), potem **Ponów** |
| aplikacja: przebiegi czekają w kolejce z powodem `brama` | brama Hermesa nie odpowiada: `docker exec -u hermes jarvo-hermes hermes gateway status`; po 2 min bez bramy przebieg kończy się błędem (bez limitu w trakcie aktualizacji). Restart bramy przerywa trwające tury: `install-fleet.sh` ostrzega przed nim („trwa praca agentów”), a przerwaną turę wznawia **Ponów** |
| aplikacja: ekran startu stoi na „Jarvo się uruchamia…”, po 2 min „Jarvo chwilowo nie odpowiada” | brama Hermesa nie odpowiada na `/health` (stan z `GET /api/plugins/jarvo-hq/app`, pole `gotowosc.brama`): `docker exec -u hermes jarvo-hermes hermes gateway status`, log `/opt/data/logs/gateway.log`. Wiadomości wysłane w tym czasie czekają w kolejce |
| aplikacja: ekran startu mówi „Połącz model…”, choć klucz jest | gotowość czyta status logowania Hermesa dla profilu Jarva (wynik w pamięci 30 s): dostawca na klucz potrzebuje niepustej zmiennej klucza w `.env` profilu `jarvo` (albo w środowisku), dostawca OAuth zalogowania w **Ustawienia › Połączenia › Modele**, dostawca `custom` adresu `model.base_url`. Odśwież stronę po minucie |
| aplikacja: aktualizacja „czeka na koniec pracy” bez końca | agenci dalej pracują (`praca.json`: `aktywne` > 0, także karty kanbana w `running` i tury z innych kanałów). **Ustawienia › System**: **Aktualizuj teraz** (przerywa pracę; przy karcie kanbana natywnie i tak czeka na jej koniec) albo **Anuluj czekanie** |
| aplikacja: System › Aktualizacja „pomocnik nie działa” (503 `pomocnik`) | pomocnik hosta `scripts/updater.py` nie odezwał się od 5 min: lokalnie `jarvo up` (albo `bash scripts/local-up.sh`), na VPS `sudo systemctl status jarvo-updater` |
| `/health`: `schemat_hermesa: zmieniony` po aktualizacji Hermesa | czytnik sesji nie znalazł kolumn, których potrzebuje; oś czasu pomija tych agentów (żółta linia „niedostępni”). Zrzuć schemat na nowo i popraw `SCHEMAT_WYMAGANY` ([HQ.md §2d](HQ.md#2d-rozmowy-magazyn-czytnik-wzmianki-kontekst), „Czytnik sesji”) |
| `/health`: `silnik: awaria` (aplikacja pokazuje „Odśwież”) | wątek silnika rozmów padł 3 razy z rzędu; przyczyna w `jarvo-hq.log` („silnik padł …”). Restart samego dashboardu (tak jak `install-fleet.sh`): `docker exec jarvo-hermes sh -c '/command/s6-svc -wd -T 40000 -d /run/service/dashboard; /command/s6-svc -u /run/service/dashboard'`; przebiegi w toku wracają same (`odlaczony`), kolejka rusza bez otwartej karty |
| dużo sesji Hermesa przypiętych (`pinned`) | aplikacja przypina sesje swoich rozmów, żeby automatyczne sprzątanie Hermesa ich nie usunęło; usunięcie rozmowy w aplikacji (kosz, po 30 dniach na stałe) je odpina. Miejsce na dysku odzyskujesz, usuwając stare rozmowy w aplikacji |
| przeglądarka agenta nie widzi strony (pusta treść) | Lightpanda nie obsługuje wszystkiego; Hermes sam przełącza na Chromium przy zrzutach i błędach. Gdy strona uparcie nie działa: `browser.engine: chrome` w `profiles/<agent>/config.yaml` |
