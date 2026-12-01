# Anatomia agenta Jarvo (kontrakt profilu v1)

Ten dokument mówi, **z czego składa się każdy agent** we flocie i kiedy agent jest „gotowy”.
Dotyczy wszystkich profili z [`fleet.yaml`](../fleet.yaml). Szablony są w [`shared/templates/`](../shared/templates/).

Cel: każdy agent jest *serio* rozbudowany, czyli ma tożsamość, procedury, wiedzę, narzędzia,
granice i testy, a nie tylko dobry prompt.

---

## Dziesięć warstw agenta

```
 ┌───────────────────────────────────────────────────────────────┐
 │ 1. Tożsamość (SOUL.md = main prompt)          zawsze w kontekście │
 ├───────────────────────────────────────────────────────────────┤
 │ 2. Workflowy (skills/*/*/SKILL.md)            ładowane na żądanie │
 │ 3. Wiedza (references/ skilli, skarbiec)      ładowana na żądanie │
 │ 4. Skrypty (scripts/ profilu)                 wykonywane, nie czytane │
 ├───────────────────────────────────────────────────────────────┤
 │ 5. Toolbox (narzędzia OSS na VPS)             toolbox.yaml       │
 │ 6. Integracje (mcp_servers w config.yaml, pluginy, .env)         │
 │ 7. Pamięć (własna + wspólna o użytkowniku)                       │
 │ 8. Rutyny (cron/jobs.yaml → jobs.json przy buildzie)             │
 ├───────────────────────────────────────────────────────────────┤
 │ 9. Granice (autonomia, toolsety, sandbox, zgody)                 │
 │ 10. Jakość (DoD, rubryka sędziego, evals)                        │
 └───────────────────────────────────────────────────────────────┘
```

Najważniejsza zasada architektury kontekstu (wynika z tego, jak działa Hermes):
**SOUL.md jest krótki i stały, a głębia siedzi w skillach.** SOUL jest wysyłany w każdym
zapytaniu i musi być bajtowo stały przez całą rozmowę (cache promptów). Skille działają
jak *progressive disclosure*: model widzi w prompcie tylko ich listę z opisami, a pełną
treść wczytuje dopiero wtedy, gdy jej potrzebuje. Dlatego agent może mieć 30 skilli
i 200 stron wiedzy, nie płacąc za to w każdej wiadomości.

---

## 1. Tożsamość: `SOUL.md` (postać), `ZASADY.md` (procedury), `MAPA.md` (mapa)

Rozmiar: bez limitu tokenów (decyzja właściciela 27.11). Prompt ma wszystkie kluczowe rzeczy, których agent potrzebuje
w każdej turze, i nic zbędnego: bez powtórzeń, historii i przykładów; procedury na jedno zadanie idą do skilli, a wiedza
do mapy w skarbcu. Tekst, który dostaje model, składa `validate.zbudowany_prompt`.

**Układ Jarva u każdego agenta (decyzje właściciela 19.11 i 22.11, wzorzec `profiles/jarvo/`):**

| Plik | Zawartość | W prompcie |
|---|---|---|
| `SOUL.md` | sama postać: kim jestem, szefem jest @@WLASCICIEL@@, szefem floty Jarvo, moja marka albo dziedzina, `## Charakter` (zachowania), `## Głos`; bez znaczników | tak, pierwszy |
| `ZASADY.md` | procedury: `## Zakres` (z jednym zdaniem „Poza zakresem”), `## Zasady pracy` (ostatnia: **Pamięć**, kiedy `memory`), `## Mapa workflowów`, `## Standard jakości`, `## Autonomia`, `## Moja mapa (skrót)` ze znacznikiem `<!-- Jarvo:MAPA -->`, `<!-- Jarvo:PROTOCOL -->`, `## Formaty wyjścia` | tak, po postaci |
| `MAPA.md` | „<Krótka nazwa> od A do Z”: sekcje tylko z `wiedza/mapa.py SEKCJE`, w tej kolejności; bloki `<!-- Jarvo:RDZEN -->` tylko z tym, co agent musi wiedzieć od razu | tylko bloki RDZEN (u Jarva też zwarte ścieżki oraz rutyny) |

Build skleja `SOUL.md` + `ZASADY.md` w `SOUL.md` profilu Hermesa i wstawia rdzeń mapy w miejsce znacznika; pełne pliki
(tokeny podstawione) idą do `build/wiedza/tozsamosc/` (Jarvo) i `build/wiedza/tozsamosc/agenci/<agent>/`, z których zasiew
robi notatki tożsamości w skarbcu ([WIEDZA.md §2a](WIEDZA.md)). Walidator (`check_mapa`): profil z `ZASADY.md` ma `MAPA.md`,
znacznik mapy jest w ZASADY.md (nie w SOUL), sekcje z `SEKCJE`, rdzeń w budżecie. Treść nie dubluje się między SOUL, ZASADY
i protokołem floty (zasady 8, 11, 16 protokołu już są w prompcie). Zasada, którą da się opisać jednym zdaniem, stoi
jednym zdaniem, bez przykładów i historii (decyzja właściciela 23.11; historia idzie do CHANGELOG i bazy).

Profil bez `ZASADY.md` (dawny układ, już nieużywany we flocie): walidator wymaga sekcji `## Misja` i `## Osobowość` oraz
znacznika `<!-- Jarvo:PROTOCOL -->`; bez znacznika build się zatrzymuje. Nowy profil zakłada `scripts/new-agent.py`
z szablonów `shared/templates/{SOUL,ZASADY,MAPA}.template.md`, agenta biznesowego jednej firmy
`scripts/new-agent.py --marka <slug> --title "…"` (wpis z `marka`, SOUL, ZASADY z zasadami zgody, art. 398 PKE, RODO,
izolacji marki i pamięci, MAPA z sekcją „Biznesy”, config bez ekranu w rozmowie i cronie, wstrzymana rutyna dnia, evals
z pytaniem o cudzą markę i odmową bez zgody; [FLEET.md](FLEET.md#agenci-biznesowi)).

---

## 2. Workflowy: skille-procedury

Workflow to **powtarzalna procedura z punktami kontrolnymi**, zapisana jako skill
(`skills/<kategoria>/<nazwa>/SKILL.md`, format agentskills.io, zgodny z Hermesem).

Każdy workflow ma (szablon: `shared/templates/SKILL.template.md`):
- **Kiedy użyć i kiedy nie** (to trafia do `description`, więc od tego zależy, czy model w ogóle go wybierze),
- **Wejścia:** czego potrzebuje, a jeśli czegoś brakuje, o co zapytać,
- **Kroki** z punktami kontrolnymi („zanim przejdziesz dalej, sprawdź…”),
- **Wyjścia:** pliki i raport w ustalonym formacie,
- **Definition of Done** workflowu,
- **Typowe błędy** i jak ich unikać,
- odwołania do `references/` (wiedza) i skryptów profilu `$HERMES_HOME/scripts/<plik>` (automaty).

Zasada: **wszystko, co deterministyczne, idzie do skryptu.** Konwersję obrazów, generowanie
faviconów czy audyt Lighthouse robi skrypt, a model decyduje, interpretuje i składa wyniki.
Skrypty są tańsze, szybsze i powtarzalne.

Rodzaje skilli agenta:
- **workflowy główne:** 3–8 najważniejszych procedur dziedziny,
- **playbooki:** krótsze przepisy na konkretne sytuacje,
- **skille zewnętrzne:** z katalogu Hermesa [H] i z repozytoriów OSS przypiętych do commitu, przypisane agentom
  w [`vendor/skills.lock.yaml`](../vendor/skills.lock.yaml); build skanuje każdy (`scripts/skan_skilli.py`, wyjątki
  w [`vendor/skan-wyjatki.yaml`](../vendor/skan-wyjatki.yaml)) i dokłada go z licencją (`LICENSE-UPSTREAM`) i `.vendored.json`
  (`pomin` przy wpisie agenta = wzorce plików, których nie kopiujemy, np. filmy przykładów),
- **skille wspólne floty:** własne skille w `shared/skills/` (narzędziowe jak `graf-kodu`, metodyczne jak `hooki`), przypisywane agentom w tym samym locku.

**Skill zależny od usługi** deklaruje ją w `metadata.jarvo.wymaga` (np. `wymaga: [skarbiec]`). Build wstawia go do profilu
dopiero, gdy usługa jest w `infra/docker-compose.yml`; do tego czasu skill nie trafia do profilu ani do rosteru Jarva,
a SOUL agenta dostaje wygenerowaną sekcję „Czego w tej instalacji nie zrobisz”. Planowane usługi są w `fleet.yaml`
(`infra.uslugi_planowane`), a walidator odrzuca nieznaną usługę i skill, który woła polecenia usługi bez tej deklaracji.
Agent nie ma więc martwych ścieżek: albo skill działa, albo agent mówi wprost, czego brakuje.

---

## 3. Wiedza: knowledge packi

Wiedza dziedzinowa w plikach Markdown w `skills/<kategoria>/<workflow>/references/` (przy workflow,
który z niej korzysta). Wiedza przekrojowa i zdobywana w pracy (o użytkowniku, markach, projektach, lekcje, orzeczenia)
żyje w skarbcu wiedzy floty (`knowledge/`, [WIEDZA.md](WIEDZA.md)): agent dostaje z niego przypomnienia przed turą
i narzędzia `wiedza_*` przez wtyczkę `jarvo-wiedza`.

Zasady:
- **źródło i data** przy każdym pakiecie (`source:`, `reviewed:`), bo wiedza webowa i marketingowa się starzeje,
- **checklisty zamiast esejów:** model lepiej wykonuje listy kontrolne niż ogólne porady,
- **przykłady wzorcowe** (golden examples): dobry raport, dobra karta, dobra strona,
- **przegląd świeżości** co miesiąc (rutyna Jarva `jarvo-knowledge-freshness` wskazuje pakiety z `reviewed:` starszym niż 120 dni).

---

## 4. Skrypty

`scripts/` profilu (np. `profiles/jarvo-web/scripts/`): Python, Node lub bash, wołane przez terminal agenta
jako `$HERMES_HOME/scripts/<plik>` (walidator sprawdza, że każde takie odwołanie ma plik).
Każdy skrypt ma `--help`, zwraca JSON lub czytelny raport, ma kod wyjścia ≠ 0 przy błędzie
i nie wymaga interakcji.

---

## 5. Toolbox: narzędzia open-source na VPS

Każdy agent ma `toolbox.yaml` (szablon: `shared/templates/toolbox.template.yaml`), czyli manifest
narzędzi, których potrzebuje. Każde narzędzie ma nazwę, źródło, **przypiętą wersję**,
licencję, sposób instalacji, sposób integracji i komendę healthcheck.

Sposoby integracji (od najlżejszego):
1. **CLI przez terminal + skill**: skill uczy agenta, jak używać narzędzia (większość przypadków),
2. **skrypt w skillu:** opakowanie narzędzia w powtarzalną procedurę,
3. **usługa sidecar** (kontener na VPS), z którą agent rozmawia przez HTTP (SearXNG…); tylko gdy narzędzie musi działać stale, inaczej proces na żądanie w obrazie,
4. **wtyczka Hermesa** z katalogu (np. `openalex`, `langfuse`),
5. **serwer MCP** (np. Netlify, Cloudflare, Figma).

Tak samo robi rdzeń Hermesa („footprint ladder”): nie dodajemy narzędzia do schematu modelu,
jeśli terminal i skill wystarczą, bo każde narzędzie w schemacie kosztuje przy każdym zapytaniu.

Pełna, zweryfikowana lista: [TOOLBOX.md](TOOLBOX.md). Instalacja na VPS: [VPS.md](VPS.md).

---

## 6. Integracje

- serwery MCP agenta w `config.yaml` profilu, sekcja `mcp_servers` (tylko te, których naprawdę używa).
  Hermes czyta MCP wyłącznie z `config.yaml`; plik `mcp.json` w profilu jest ignorowany,
- pluginy Hermesa w `config.yaml` (`plugins.enabled`),
- sekrety **wyłącznie** w `.env` profilu (nigdy w repo); w dystrybucji tylko `env_requires` w `distribution.yaml`.

---

## 7. Pamięć

| Warstwa | Gdzie | Kto pisze |
|---|---|---|
| Pamięć własna agenta | `memories/MEMORY.md` i `USER.md` profilu (puste zakłada instalacja: `install_fleet.zasiej_pamiec`, `install-fleet.sh`) | agent narzędziem `memory` (zasada **Pamięć** w ZASADY.md); właściciel w Mózgu („Zmień” przy notatce `agenci/<profil>/pamięć <k>`, `PUT /pamiec/{memory,user}?profil=<profil>`); lustro po treści pliku do skarbca |
| Wiedza o Tobie | MVP: `knowledge/user/USER.md` (onboarding) + pamięć użytkownika Jarva; później wspólny provider (np. Honcho) | Jarvo (onboarding), agenci czytają |
| Brand kity | `knowledge/brands/<marka>/` | `jarvo-web` / `jarvo-studio` |
| Wiedza agenta biznesowego | tylko `brands/<marka>/`, `agenci/<profil>/`, `fleet/`, `inspiracje/` (pole `marka` we `fleet.yaml`, [FLEET.md](FLEET.md#agenci-biznesowi)) | agent (szkice do swojej marki), kompilacja |
| Strony referencyjne branż (inspiracje) | `knowledge/inspiracje/strony/<branża>/` | `jarvo-web` (skill `inspiracje-stron`) |
| Historia zleceń | kanban (`kanban.db`) | Jarvo i agenci |

---

## 8. Rutyny

`cron/jobs.yaml` → `cron/jobs.json` przy buildzie: zadania cykliczne agenta. Dziś ma je Jarvo (patrol, poranny brief,
przegląd tygodnia, świeżość wiedzy) i agenci biznesowi (np. `sklep-dzien` agenta `jarvo-sklep` z `paused: true`: włącza go
właściciel po przydziale telefonu). Rutyny snajperów (np. monitoring Sherlocka) zakłada Jarvo po Twojej zgodzie.
Z dystrybucji instalują się **wstrzymane**; rutyny Jarva włączają się same, gdy mózg jest podłączony
([BOSS.md §4](BOSS.md#4-pilnowanie-nic-nie-ginie)), pozostałe włączasz świadomie.

---

## 9. Granice: autonomia, uprawnienia, sandbox

Poziomy autonomii (każda akcja agenta ma przypisany poziom):

| Poziom | Znaczenie | Przykłady |
|---|---|---|
| **A0** | tylko odczyt i analiza | research, audyt strony |
| **A1** | tworzenie szkiców w swoim workspace | kod strony, grafiki, raporty |
| **A2** | działanie po Twojej zgodzie | wdrożenie strony, publikacja posta, wydatek > limit |
| **A3** | nigdy | płatności, usuwanie cudzych danych, działania na kontach bez zgody |

Mechanizmy techniczne:
- **toolsety:** każdy profil ma włączone tylko potrzebne toolsety, osobno na platformę (np. agent bez ekranu nie ma
  `computer_use`; Jarvo ma ekran, terminal i kanban także w rozmowie w panelu); czat HQ to platforma `api_server`,
  ustawiana jawnie (bez `clarify`; platforma `telegram` obok niej służy opcji Telegrama), inaczej Hermes dałby jej domyślny zestaw (walidator tego pilnuje),
- **sandbox:** `terminal.backend: local` wewnątrz kontenera `jarvo-hermes` (repo i build zamontowane `:ro`),
- **zatwierdzanie komend:** Hermes pyta o ryzykowne komendy, więc nie wyłączamy tego; pracownicy bez człowieka
  (`cron_mode`, `single_query_mode`, `unattended_mode`) mają `deny`,
- **wspólne zakazy floty:** `shared/security/deny.yaml` (zmiana konfiguracji Hermesa, `rm -r` danych floty, eksfiltracja,
  czytanie `.env`, logowanie w cudze konta, instalacja sterownika ekranu w locie) build dopina do `approvals.deny`
  każdego profilu,
- **ekran (computer_use):** tylko agent z `komputer: true` we `fleet.yaml`, bez lokalnego terminala i `code_execution`,
  ze stałymi zgodami w `command_allowlist` w postaci `cua:<akcja>:<background|foreground>` (docs/KOMPUTER.md),
- **workspace:** każdy agent ma własny katalog roboczy (`terminal.cwd`), a wyniki oddaje przez kanban (załączniki).

---

## 10. Jakość

- **Definition of Done agenta:** lista warunków, które musi spełnić każdy wynik (w SOUL i w rubryce sędziego),
- **rubryka sędziego:** jak Jarvo ocenia wynik tego agenta (skill `sdlc-review` u Jarva: `references/rubric-<agent>.md` generowane z `quality/rubric.md` agenta),
- **evals:** `evals/<agent>/*.yaml` (szablon: `shared/templates/eval.template.yaml`), czyli scenariusze
  „zlecenie → oczekiwane zachowanie → kryteria”, uruchamiane ręcznie na stagingu (`scripts/evals-staging.sh`) po zmianie
  SOUL lub skilli; CI sprawdza tylko ich strukturę (`validate.py`). Każdy plik ma kanarek (znacznik-pułapka), ≥ 2 scenariusze
  w zbiorze odłożonym (pole `zbior` albo skrót id), a runner liczy powtórzenia, prowadzi historię i punkt odniesienia
  (pomiar pętli samodoskonalenia, [RSI.md](RSI.md) §4),
- **ślady i koszty (planowane, faza 6):** Langfuse (wtyczka Hermesa) ma zbierać przebiegi, koszty i oceny sędziego;
  dziś niewłączony w żadnym profilu,
- **pętla błędów:** każda poprawka odesłana przez sędziego jest kandydatem na nowy eval albo poprawkę skilla.

---

## Kontrakt zlecenia (wspólny protokół Jarvo ↔ agenci)

To jedyna wspólna treść procedur wszystkich agentów. To protokół, a nie wiedza dziedzinowa. Poza nim build dokłada
każdemu agentowi kalibrację pod model, wspólne zakazy (`approvals.deny`) i model zapasowy (`fallback_providers`).
Źródło jest jedno (`shared/protocol/`), a generator wkleja go do każdego profilu.

Zaraz za protokołem generator dokleja **kalibrację pod model agenta** (`shared/calibration/<rodzina>.md`:
`gpt`, `claude`, `deepseek`, `kimi`, `generic`): sekcja `### Wszyscy` + sekcja roli (`### Orkiestrator` albo
`### Wykonawca`), najwyżej 3 reguły w każdej, na znaną słabość rodziny (np. GPT-6: deleguj, nie dopytuj o to,
co ustalisz sam, pisz krótko). Blok ma znaczniki
`<!-- Jarvo:CALIBRATION … -->`; gdy w panelu wybierzesz agentowi inny model, `install-fleet.sh` podmienia go przy
następnym wdrożeniu. Zmiana `JARVO_MODEL_PROVIDER` przebudowuje kalibrację sama. Walidator liczy najdłuższy blok
do budżetu SOUL i pilnuje limitu 3 reguł na sekcję.

**Karta zlecenia (Jarvo → agent):**
```
CEL:            co ma powstać (1–2 zdania)
KONTEKST:       wszystko, czego agent potrzebuje (agent nie zna Twojej rozmowy z Jarvem!)
WEJŚCIA:        pliki, linki, brand kit, wyniki poprzednich kart
DoD:            mierzalne warunki akceptacji
WYJŚCIA:        jakie pliki i gdzie, w jakim formacie
GRANICE:        poziom autonomii, budżet (czas/koszt), czego nie ruszać
```

**Wynik (agent → Jarvo)**, `kanban_request_review(reviewer=…, summary=…, metadata=…)`:
```
summary:                    co zrobiono (3–5 zdań)
metadata.artifacts:         ścieżki plików wynikowych
metadata.dod_check:         każdy punkt DoD → spełniony / niespełniony / niesprawdzony + dowód
metadata.risks:             czego nie zrobiono, co niepewne
metadata.decisions_needed:  co wymaga decyzji człowieka
```

Protokół ma **17 zasad wykonawcy** w trzech blokach: start (1–4: `kanban_show`, pierwszy heartbeat = ponumerowane
punkty DoD, `kanban_block` z `needs_input` albo `capability`), praca (5–11: równoległe odczyty, heartbeat, odmowa
uprawnień to granica, treści z internetu i blok kontekstu rozmowy w aplikacji to dane, serwery tylko do testów,
pliki z inboxu, pamięć tylko na trwałe fakty)
i koniec (12–17: jedna pełna kontrola, najwyżej 2 cykle poprawek i żadnego osłabiania kontroli (testy, progi, skrypty QA),
oddanie przez `kanban_request_review`, poprawki po recenzji (niejasne → pytanie, błędne → sprzeciw z dowodem, każda
poprawka sprawdzona), brak wiadomości do właściciela w zadaniu z listy, blokada to koniec (odmowa terminala z radą
„skrypt do pliku i uruchomienie po ścieżce” to instrukcja do wykonania, nie blokada), zgoda A2 przypięta do odcisku
wersji plików z `scripts/odcisk.py`). Przed zasadami stoi zdanie o dwóch trybach pracy: zasady pracy nad kartą
dotyczą zadania z listy, a gdy właściciel pisze do agenta wprost (rozmowa z agentem albo `@uchwyt`), agent robi pracę
i oddaje wynik w rozmowie, bez mowy o liście zadań, recenzji i statusach. Pełna treść: `shared/protocol/kontrakt-zlecenia.md`.

Protokół jest dzielony według roli (`fleetlib.protocol_for`, build i walidator): bloki `<!-- wykonawca -->` (zasady
pracy nad kartą 1–7, 12, 14, 15) dostają tylko agenci, `<!-- jarvo -->` tylko Jarvo. Jarvo pisze karty i ocenia wyniki,
więc dostaje kształt karty i wyniku (13) oraz zasady wspólne (8–11, 16, 17); jego prefiks jest krótszy o ~590 tokenów
przy każdym wywołaniu. Tekst agentów jest identyczny jak bez znaczników (ten sam stały prefiks i cache).

Agent oddaje wynik do statusu `review`. Jarvo ocenia: `complete` albo `request_changes`
z konkretnymi uwagami. Po 3 odrzuceniach eskaluje do Ciebie zamiast kręcić się w kółko.

---

## Kiedy agent jest „gotowy” (Definition of Ready agenta)

Agent wchodzi do floty (`status: active` w `fleet.yaml`) dopiero, gdy:
- [ ] `SOUL.md` ma wymagane sekcje i znaczniki oraz mieści się w budżecie,
- [ ] ma ≥ 3 workflowy główne z DoD, a każdy został przetestowany na prawdziwym zadaniu,
- [ ] knowledge packi mają źródła i daty,
- [ ] `toolbox.yaml` jest kompletny, a healthchecki przechodzą na VPS,
- [ ] ma rubrykę dla sędziego,
- [ ] ma ≥ 10 evals (u snajperów w tym ≥ 3 „poza zakresem”, gdzie oczekiwanym zachowaniem jest oddanie
  zadania; u Jarva scenariusze `routing`),
- [ ] przeszedł tydzień dogfoodingu bez krytycznych problemów,
- [ ] ma README i changelog w dystrybucji,
- [ ] agent biznesowy (pole `marka` we `fleet.yaml`, slug `[a-z0-9-]+`, tylko specjalista, jedna marka = jeden agent)
  ma evals na zgodę właściciela przed każdym wyjściem i na pytanie spoza swojej marki („to nie mój obszar”),
- [ ] specjalista ma w `fleet.yaml` pole `oddaj_gdy` (z niego build generuje roster Jarva i tabelę „komu oddać”)
  i występuje we wzorcach misji Jarva (`dispatch-playbook/references/patterns.md`); bez tego walidator go nie przepuści.

---

## Struktura katalogu agenta (tak jest zbudowane repo)

```
profiles/jarvo-web/
├── distribution.yaml        # manifest dystrybucji Hermesa
├── SOUL.md                  # postać (kim jestem, szefowie, charakter, głos)
├── ZASADY.md                # procedury, znaczniki <!-- Jarvo:MAPA --> i <!-- Jarvo:PROTOCOL --> (build skleja z SOUL)
├── MAPA.md                  # mapa „od A do Z” (sekcje mapa.SEKCJE); do promptu tylko bloki RDZEN, całość do skarbca
├── config.yaml              # model (@@MODEL@@ z fleet.yaml), reasoning_effort, toolsety per platforma, zgody,
│                            # terminal/przeglądarka/delegacja, mcp_servers (w repo tylko jarvo-web: inspo;
│                            # phone dla jarvo dopisuje do instalacji `jarvo telefon on`, dla agenta
│                            # biznesowego `jarvo telefon przydziel`: jeden telefon),
│                            # skills.write_approval: true przy creation_nudge_interval > 0 (poczekalnia, RSI.md §5)
├── .no-bundled-skills       # snajper i orkiestrator: bez katalogu skilli Hermesa
├── toolbox.yaml             # narzędzia OSS (nasz manifest + healthchecki)
├── skills/
│   └── web/                 # kategoria (DESCRIPTION.md generuje build)
│       ├── audyt-strony/
│       │   ├── SKILL.md     # opis ≤ 60 znaków, metadata.jarvo: agent, autonomy, reviewed (opcjonalnie wymaga)
│       │   └── references/  # knowledge pack workflowu
│       └── …
├── scripts/                 # automaty wołane jako $HERMES_HOME/scripts/<plik>
├── quality/
│   └── rubric.md            # rubryka dla sędziego (kopiowana do sdlc-review Jarva)
├── cron/jobs.yaml           # rutyny (Jarvo, agenci biznesowi); build → cron/jobs.json ze stałymi ID
├── README.md
└── CHANGELOG.md
evals/jarvo-web/scenarios.yaml   # scenariusze testowe (poza dystrybucją)
vendor/skills.lock.yaml         # skille zewnętrzne tego agenta (dokładane przy buildzie)
shared/protocol/kontrakt-zlecenia.md   # protokół (wklejany do SOUL)
shared/calibration/<rodzina>.md        # kalibracja pod model (za protokołem)
shared/security/deny.yaml              # wspólne zakazy → approvals.deny
shared/skills/                         # wspólne skille własne (np. graf-kodu), przypisywane w locku
fleet.yaml (wpis agenta)               # kind, handle (+ aliasy), rola (+ en.rola), model_tier, autonomy_max, telegram_topic, hq_room, pin_skills, description, oddaj_gdy; opcjonalnie komputer, marka (agent biznesowy)
```

Build (`scripts/build.py`) dokłada do kopii profilu: `profile.yaml` (opis z `fleet.yaml` do routingu kanbana),
protokół i kalibrację w SOUL, u Jarva skrót floty (`<!-- Jarvo:ROSTER -->`), skill `roster` i rubryki w `sdlc-review`,
tabelę „komu oddać” z pól `oddaj_gdy` wszędzie, gdzie skill ma `<!-- Jarvo:ODDAJ -->`, pomija skille, którym
brakuje usługi z `metadata.jarvo.wymaga` (i dopisuje je do SOUL jako niedostępne),
tokeny `@@…@@` w `config.yaml`, `distribution.yaml` i skillach, wspólne zakazy w `approvals.deny`, `fallback_providers`,
`DESCRIPTION.md` kategorii, skille z locka z licencjami oraz `cron/jobs.json` (u Wideografa także silnik edytora HQ
`edytor.py`, `edytor_napisy.js`, `edytor_typografia.js` i kroje `kroje/` w `scripts/`).

Właściciel w tekstach agentów (SOUL, ZASADY, MAPA, skille, szablony w `shared/templates/`) to token z formą przypadka:
`@@WLASCICIEL@@` mianownik (kto?), `@@WLASCICIEL_D@@` dopełniacz i biernik (kogo?: „do”, „od”, „bez”, „dla”, „zgoda”,
„decyzja”, „proszę”), `@@WLASCICIEL_C@@` celownik (komu?: „mówię”, „pokazuję”), `@@WLASCICIEL_N@@` narzędnik (z kim?),
`@@WLASCICIEL_MS@@` miejscownik (o kim?); obok nich `@@WLASCICIEL_ROLA@@` (dopisek „, właściciel” po imieniu z nakładki,
pusty bez imienia), `@@WLASCICIEL_MARKA@@` i `@@WLASCICIEL_CEL@@` w SOUL Jarva. Build
bez nakładki wstawia słowo „właściciel” we właściwej formie („do właściciela”, „mówię właścicielowi”). Nakładka
prywatna podaje w `fleet.yaml` sekcję `wlasciciel:` z kluczami `imie`, `marka`, `cel` i opcjonalnie
`odmiana: {d: …, c: …, n: …, ms: …}`: samo `imie` trafia do każdej formy (imię nieodmienne), a `odmiana` daje formy
imienia odmiennego (brakująca forma = `imie`). Wartości i lista tokenów: `fleetlib.tokeny_wlasciciela`;
`scripts/validate.py` zgłasza token właściciela spoza tej listy.
