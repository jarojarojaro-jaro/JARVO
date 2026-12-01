# Jarvo — plan budowy (od 0 do ∞)

> Prywatny, „wszechwiedzący” asystent AI zbudowany na **Hermes Agent** (Nous Research).
> Jeden agent na zewnątrz, w środku **flota wyspecjalizowanych profili**. Z każdym można
> rozmawiać osobno, a Jarvo je koordynuje. Wszystko jest skonfigurowane z góry, więc nie
> zaczynasz od pustej kartki.

Stan: **v0.3 (2026-09-26): flota v1 zakodowana i przetestowana lokalnie, gotowa do postawienia na VPS**
([RUNBOOK.md](RUNBOOK.md)). Oparty na lekturze kodu i dokumentacji `NousResearch/hermes-agent`
(main, wrzesień 2026) i testach na prawdziwym Hermesie. Postęp: sekcja 6.

**Dokumenty projektu:**
| Dokument | O czym |
|---|---|
| [PLAN.md](PLAN.md) | wizja, architektura, roadmapa, decyzje (ten plik) |
| [FLEET.md](FLEET.md) | specyfikacja agentów floty v1 |
| [PROFILE-SPEC.md](PROFILE-SPEC.md) | anatomia agenta: 10 warstw, kontrakt zlecenia, Definition of Ready |
| [TOOLBOX.md](TOOLBOX.md) | zweryfikowane narzędzia open-source per agent + polityka licencji |
| [BOSS.md](BOSS.md) | mechanika szefa floty (Jarva): misje, kolejka decyzji, patrol, sędziowanie, eskalacje |
| [HQ.md](HQ.md) | aplikacja Jarvo (czat z flotą na `/jarvo`) i Stara Baza: GUI floty (pokoje agentów, praca na żywo, czat) |
| [ADS.md](ADS.md) | projekt agenta reklam płatnych `jarvo-ads` i Skarbca (strażnik budżetu) |
| [LEADY.md](LEADY.md) | projekt Łowcy leadów: sygnały zakupowe z oficjalnych źródeł → lista firm z „dlaczego teraz” |
| [WIEDZA.md](WIEDZA.md) | projekt skarbca wiedzy (drugi mózg floty): LLM Wiki w plikach Markdown, wtyczka `jarvo-wiedza`, zakładka „Wiedza” z grafem |
| [VPS.md](VPS.md) | infrastruktura: topologia, bezpieczeństwo, backupy, monitoring, wdrożenia |
| [RUNBOOK.md](RUNBOOK.md) | wdrożenie i codzienna obsługa krok po kroku |
| [NATYWNIE.md](NATYWNIE.md) | plan przejścia na instalację natywną bez Dockera i WSL: mapa kontener → natywnie, etapy, ryzyka, decyzje |
| [SOURCES.md](SOURCES.md) | źródła, atrybucje i licencje |
| [JARVO-CALOSC.md](JARVO-CALOSC.md) | całość od A do Z w jednym pliku (kontekst na start sesji) |

---

## 1. Czy to się da zrobić?

**Tak, i to bez forkowania Hermesa.** Hermes ma już wszystkie potrzebne prymitywy.
Naszą pracą jest ich *wypełnienie i spięcie*, a nie przepisywanie rdzenia:

| Potrzebujemy | Co Hermes już ma |
|---|---|
| Wielu specjalistów w jednym systemie | **Profile**: każdy ma własny `SOUL.md`, skille, pamięć, model, crony, MCP i klucze |
| Gotowca zamiast pustej kartki | **Profile distributions**: cały agent jako repo git, instalowany przez `hermes profile install`, aktualizowany przez `hermes profile update` |
| Rozmowy z każdym osobno | Aliasy CLI (`jarvo-fin chat`), **Bot Mode** w aplikacji desktopowej (lista botów, czaty grupowe, boty piszące do siebie), Telegram/Discord/Slack |
| Jednego bota na Telegramie, który rozdziela rozmowy | **Gateway z multipleksacją** + `gateway.profile_routes` (routing po czacie lub wątku do profilu) |
| Swarmu, czyli współpracy specjalistów | **Kanban**: trwała tablica zadań współdzielona przez profile, z orkiestratorem routującym po opisie profilu; do szybkich podzadań `delegate_task` |
| Wspólnej wiedzy o użytkowniku | MVP: plik `knowledge/user/USER.md` z wywiadu onboardingowego + pamięć użytkownika Jarva (kontekst trafia do kart). Później **Honcho**: wspólny „user peer”, osobny „AI peer” na profil |
| Izolacji specjalistów („snajperów”) | `hermes profile create --no-skills`: profil bez domyślnego katalogu skilli, dostaje tylko to, co mu damy |
| Oceny wyników przez szefa | Statusy kanbana `review` / `kanban_request_changes` / `kanban_complete`: praca wraca do orkiestratora do akceptacji |
| Automatyzacji | Wbudowany **cron** z dostarczaniem na dowolną platformę |

Filozofia Hermesa pasuje do nas idealnie: *„rdzeń jest wąski, możliwości żyją na
krawędziach”* (skille, pluginy, MCP, profile). Dzięki temu aktualizacje Hermesa nie
rozwalą nam Jarva.

**Uczciwe zastrzeżenie:** „wszechwiedzący” w praktyce znaczy: dobra wiedza domenowa
w skillach, dostęp do sieci i Twoich danych przez narzędzia oraz pamięć, która rośnie
z czasem. Model sam z siebie nie wie wszystkiego. Z każdym tygodniem używania Jarvo
wie jednak coraz więcej o Tobie.

---

## 2. Model: jeden szef floty, flota snajperów (w stylu firstmate)

Inspiracja: [firstmate](https://github.com/kunchenguid/firstmate), w którym *rozmawiasz z jednym
agentem, a on prowadzi załogę*: rozdziela zadania, nadzoruje je do końca i eskaluje
do Ciebie tylko prawdziwe decyzje. Stan żyje na dysku, więc wszystko przeżywa restart.

Zasady:
1. **Specjalista = snajper.** Jedna dziedzina, własne skille, własna wiedza, własna pamięć.
   Bez katalogu skilli Hermesa: dystrybucja snajpera ma znacznik `.no-bundled-skills`, a toolsety ograniczone
   do tego, czego dziedzina potrzebuje. Czego nie umie, tego nie robi. Oddaje zadanie szefowi.
2. **Jarvo = szef floty (orkiestrator).** Sam nie wykonuje pracy dziedzinowej snajperów; szybkie sprawy, dokumenty,
   prototypy i złożenie pakietu końcowego misji robi sam (skille `warsztat/`). Jako szef robi cztery rzeczy:
   - **intake:** rozumie, czego chcesz, dopytuje tylko o prawdziwe decyzje,
   - **dispatch:** rozbija cel na karty kanbana i przypisuje je właściwym snajperom,
   - **judge:** każdy wynik wraca w statusie `review`, a Jarvo go ocenia według kryteriów
     z karty: akceptuje (`complete`) albo odsyła do poprawki (`request_changes`),
   - **raport:** oddaje Ci jeden, sprawdzony wynik.
3. **Bezpośredni kontakt zostaje.** Z każdym snajperem możesz pogadać osobno, ale praca
   wieloetapowa zawsze idzie przez szefa.
4. **Jedyna rzecz wspólna:** wiedza o *Tobie* (kim jesteś, preferencje). Każdy snajper
   dostaje ją do kontekstu, ale nie wie nic o dziedzinach innych snajperów.
5. **Nadzór bez palenia tokenów:** dispatcher kanbana i heartbeaty pilnują floty, a Jarvo
   budzi się tylko, gdy coś wymaga oceny albo Twojej decyzji.

## 3. Architektura docelowa

```
                         ┌──────────────────────────────┐
   Ty ── CLI / Desktop ──►│  Jarvo (profil „jarvo”)        │  ← dyspozytor + osobowość
       ── Telegram ──────►│  frontier model, toolset     │     odpowiada sam albo
                          │  kanban (orkiestrator)       │     zleca specjalistom
                          └──────────────┬───────────────┘
                                         │ kanban_create / delegate_task
        ┌─────────────┬─────────────┬────┴────────┬─────────────┬─────────────┬─────────────┐
        ▼             ▼             ▼             ▼             ▼             ▼             ▼
 jarvo-sherlock   jarvo-web   jarvo-studio   jarvo-wideo    jarvo-ads   jarvo-lowca  jarvo-mobile
   (research)     (strony)      (kreacja)      (wideo)      (reklamy)     (leady)    (aplikacje)
  SOUL + skille SOUL + skille SOUL + skille SOUL + skille SOUL + skille SOUL + skille SOUL + skille
  własna pamięć własna pamięć własna pamięć własna pamięć własna pamięć własna pamięć własna pamięć
        ▲             ▲             ▲             ▲             ▲             ▲             ▲
        └─────────────┴───────────────── rozmowa bezpośrednia ──────────────┴─────────────┘
               (alias CLI, Bot Chat w desktopie, własny temat na Telegramie)

  Wspólne warstwy (dla wszystkich profili):
   • pamięć o Tobie    → MVP: USER.md + pamięć Jarva; później Honcho (wspólny user peer)
   • skille wspólne    → tylko wybrane, z repo (`shared/skills/`, np. `graf-kodu` u Weba);
                         poza tym każdy snajper ma wyłącznie swoje
   • tablica zadań     → /opt/data/kanban.db (HERMES_HOME hosta, współdzielona przez profile)
```

### Trzy tryby pracy

1. **Rozmowa bezpośrednia:** piszesz do konkretnego specjalisty (`jarvo-fin chat`,
   jego Bot Chat, jego temat na Telegramie). Specjalista ma swoją pamięć i swoje skille.
2. **Przez Jarva:** piszesz do Jarva, a on decyduje:
   - odpowiada sam (proste rzeczy, small talk, szybkie fakty),
   - `delegate_task`: krótkie, jednorazowe podzadanie (anonimowy subagent, wynik wraca do rozmowy),
   - `kanban_create` z `assignee: jarvo-xyz`: prawdziwe zlecenie *nazwanemu specjaliście*,
     z jego pamięcią i skillami. Jest trwałe, przeżywa restart i można je śledzić.
3. **Rój:** Jarvo rozbija większy cel na karty kanbana dla kilku specjalistów
   z zależnościami (np. research → analiza → tekst), a na końcu składa wynik.

> Ważne: `delegate_task` **nie** uruchamia profilu specjalisty, tylko świeżego
> subagenta. Jeśli liczy się wiedza i pamięć specjalisty, trzeba użyć kanbana.
> To rozróżnienie musi znać SOUL Jarva.

---

## 4. Anatomia specjalisty („kontrakt profilu”)

> Pełna wersja: [PROFILE-SPEC.md](PROFILE-SPEC.md) (10 warstw agenta, szablony, poziomy autonomii,
> kontrakt zlecenia). Poniżej skrót.

Każdy specjalista to katalog w `profiles/<nazwa>/`, będący **Hermes profile distribution**:

```
profiles/jarvo-fin/
├── distribution.yaml   # nazwa, wersja, opis, wymagane zmienne env
├── SOUL.md             # tożsamość, zakres, czego NIE robi, kiedy oddaje zadanie, ton
├── config.yaml         # model, toolsety, terminal.cwd, zgody, mcp_servers (integracje MCP)
├── skills/             # procedury domenowe (SKILL.md + scripts/ + references/)
│   ├── budzet-miesieczny/SKILL.md
│   └── analiza-wyciagu/SKILL.md
├── cron/jobs.yaml      # rutyny (build → jobs.json; instalowane jako wstrzymane, rutyny Jarva włącza podłączony mózg)
└── README.md
```

Plus nasze dodatki (nie są częścią dystrybucji, służą do jakości):

```
evals/jarvo-fin/*.yaml   # scenariusze testowe: pytanie → oczekiwane zachowanie
```

**Szablon SOUL.md dla specjalisty** (sekcje obowiązkowe):
1. *Kim jestem*: rola w jednym zdaniu, osobowość w stylu Jarvo (humor/szczerość w %).
2. *Mój zakres*: co robię. *Poza zakresem*: czego nie robię i komu to oddaję.
3. *Jak pracuję*: domyślne procedury i które skille wołam w jakiej sytuacji.
4. *Zasady bezpieczeństwa*: np. finanse bez wykonywania przelewów, zdrowie z zastrzeżeniem,
   że to nie porada medyczna.
5. *Protokół przekazania*: gdy zadanie wykracza poza dziedzinę, oddaje je Jarvowi (`kanban_block` z powodem), nigdy nie improwizuje.
6. *Język*: domyślnie polski.

**Rejestr floty:** `fleet.yaml` to jedno źródło prawdy o tym, kto istnieje: nazwa, opis
(do routingu kanbana), tier modelu, kanał/temat na Telegramie, status. Skrypty generują
z niego trasy `profile_routes`, opisy profili i **skill „roster” dla Jarva** (żeby
dyspozytor zawsze wiedział, jacy specjaliści istnieją). Dzięki temu dodanie specjalisty
to jeden wpis i jeden katalog, bez ręcznej edycji w pięciu miejscach.

---

## 5. Struktura tego repo

Aktualna mapa jest w [README](../README.md#mapa-repo). Najważniejsze przepływy:

```
fleet.yaml + profiles/<agent>/ + shared/protocol/ + vendor/skills.lock.yaml
   └─ scripts/build.py ──► build/profiles/<agent>/   (dystrybucje Hermesa: SOUL z protokołem, tokeny,
                          build/host/config.yaml       roster, rubryki, skille zewnętrzne, cron z ID)
scripts/deploy.sh (VPS) ──► git pull → obraz/usługi → validate → build → install-fleet.sh (hermes profile
                            install/update, sekrety, prune skilli, kanban, restart gatewaya) → healthcheck
```

---

## 6. Roadmapa

Legenda: ✅ zrobione i sprawdzone lokalnie (testy, prawdziwy Hermes) · 🟡 zakodowane, czeka na test na VPS
z prawdziwymi modelami i Telegramem · ⬜ do zrobienia.

### Faza 0: Fundament i spike techniczny
- 🟡 Postawić VPS według [RUNBOOK.md](RUNBOOK.md) (skrypty gotowe: `bootstrap-vps.sh`, `deploy.sh`).
- ✅ Obraz pochodny Hermesa (`infra/Dockerfile`) z narzędziami MVP, zbudowany na opublikowanym obrazie Hermesa 0.21.5.
- ✅ Test end-to-end w Dockerze: prawdziwy `deploy.sh` (walidacja, build, instalacja i aktualizacja 5 profili (wtedy; dziś flota ma 7),
  healthchecki), audyt strony z Lighthouse/axe, rendery grafik, PDF (pandoc + Chromium), SearXNG, patrol na prawdziwej
  tablicy i cron z bramką skryptu (`wakeAgent=false` → zero tokenów). Bez modeli LLM i bez Telegrama.
- ✅ Model sandboxu: agenci wykonują komendy w kontenerze Hermesa, bez gniazda Dockera.
- ✅ `hermes profile install` z lokalnego katalogu i `hermes profile update --force-config`.
- ✅ Izolacja snajpera: `.no-bundled-skills`, profil widzi wyłącznie swoje skille.
- 🟡 Pętla judge: snajper → `review` → Jarvo `request_changes` → poprawka → `complete` (tor review skonfigurowany).
- 🟡 Kanban między profilami: karta od Jarva, wykonanie przez snajpera, wynik wraca.
- 🟡 Telegram: jeden bot, supergrupa z tematami, `profile_routes` z `thread_id` (config generowany i testowany).
- ✅ Decyzje spisane w sekcji 7 (zamiast osobnych ADR-ów).

### Faza 1: MVP: Jarvo + Sherlock
- ✅ Szkielet repo, `fleet.yaml`, szablony, generator (`scripts/build.py`).
- ✅ Profil `jarvo`: SOUL, roster generowany z floty, protokół zlecania, 11 skilli dowodzenia ([BOSS.md](BOSS.md)).
- ✅ `jarvo-sherlock`: metoda śledcza, weryfikacja faktów, raporty, skrypty wyszukiwania i dziennika źródeł.
- ✅ Jedna komenda stawia całą flotę (`scripts/deploy.sh --first-run` → `install-fleet.sh`).
- ✅ Walidator + testy (`make validate`, `make test`, CI) + 220 scenariuszy evals.

### Faza 2: Kanały
- ✅ CLI: aliasy profili (`hermes profile install --alias`).
- 🟡 Telegram: „Jarvo HQ”, temat na specjalistę, General dla Jarva.
- ✅ Jarvo HQ: GUI floty w dashboardzie Hermesa (pokoje agentów, praca na żywo, decyzje, misje, czat), test na prawdziwym Hermesie ([HQ.md](HQ.md)); dziś Stara Baza w Ustawieniach aplikacji.
- 🟡 Aplikacja Jarvo (czat z flotą na `/jarvo`, [HQ.md §2f](HQ.md#2f-aplikacja-rozmowa-pasek-szuflada)): etapy 1–3 zbudowane (powłoka i ochrona zapisu, silnik rozmów, aplikacja czatu: ekran startu z gotowością, rozmowa, `@agent` na jedną wiadomość, szuflada z bezpieczną aktualizacją), test na żywo `jarvo-e2e.sh etap1|etap2|etap3`; przed nami praca floty w rozmowie (etap 4), przekazania i nadzór (4b), nauka (4c), pełne ustawienia (5), jednolita lista i podział ekranu (6), porządki (7).
- ⬜ Desktop: Bot Mode (lista botów, awatary, czat grupowy floty).
- 🟡 Głos: notatki głosowe z Telegrama → Parakeet (`jarvo-stt`, `stt.provider: local_command`), odpowiedzi głosem (tryb `/voice`) i narzędzie `text_to_speech` całej floty: lokalny Matcha męski (`tts.providers.matcha`, komenda `jarvo-tts --plik`), lektor u Wideografa: polski Matcha-TTS-PL v2 i angielski Paradee w obrazie (`jarvo-tts`), Edge TTS do wyboru i jako zapas.

### Faza 3: Pamięć i onboarding
- ✅ Skill `onboarding-interview`: wywiad startowy → `knowledge/user/USER.md`.
- ✅ MVP pamięci o Tobie: USER.md + pamięć użytkownika Jarva, kontekst przekazywany w kartach.
- 🟡 **Skarbiec wiedzy (drugi mózg floty):** zbudowany według [WIEDZA.md](WIEDZA.md) (2026-09-30): wzorzec LLM Wiki,
  wtyczka `jarvo-wiedza` jako dostawca pamięci u wszystkich agentów, kompilacja głównym modelem, zakładka „Wiedza” z grafem,
  synteza tygodnia, red team, evals; czeka na pierwszą kompilację z prawdziwym modelem na VPS.
- ⬜ Wspólny provider pamięci (Honcho self-host) tylko jeśli skarbiec wiedzy okaże się za mały na wiedzę o Tobie.
- ⬜ Zasady prywatności: co gdzie leży, co nigdy nie opuszcza serwera.

### Faza 4: Reszta floty v1, potem kolejni specjaliści
- ✅ `jarvo-web`, `jarvo-studio` według kontraktu: SOUL, workflowy, skrypty, rubryki, evals.
- ✅ `jarvo-wideo` (Wideograf): 18 skilli, pętla krytyki (7 osi), maskotka, clipmaker (rolki z długich nagrań), demo strony (nagranie z kursorem i napisami kroków), zasada tempa (`krytyka.py tempo`), film z kodu jako projekt edytora (`projekt.py z-kodu`), 32 scenariusze evals.
- 🟡 `jarvo-ads` (reklamy Meta i Google): SOUL, 11 skilli, skrypty, rubryka, 14 scenariuszy evals; bez kluczy: kampania jako paczka, publikujesz Ty ([ADS.md](ADS.md)).
- 🟡 Clipmaker Wideografa: długie nagranie → edytowalne rolki (kadr z focusem, napisy karaoke, `klipy.py`); kroki 1–4 gotowe, krok 5: test na prawdziwym nagraniu ([KLIPY.md](KLIPY.md)).
- ⬜ Skarbiec: sejf tokenów reklamowych, koperty zatwierdzane kodem, STOP ([ADS.md](ADS.md)).
- 🟡 Łowca leadów `jarvo-lowca`: SOUL, 7 skilli, skrypty (KRS, CEIDG, BZP, TED, strony firm, rozpoznanie nowego źródła), rubryka, 16 scenariuszy evals; sygnały → lista firm z „dlaczego teraz” i opublikowanym kontaktem; brak pierwszego przebiegu na prawdziwej ofercie ([LEADY.md](LEADY.md)).
- ✅ Zapasowa przeglądarka Camoufox dla Łowcy i Sherlocka (skill `ostrozna-przegladarka`): jedna próba po odmowie strony, robots.txt i limity w skrypcie; serwisy za Cloudflare zwykle odmawiają dalej ([TOOLBOX.md](TOOLBOX.md#łowca-i-sherlock-skill-ostrozna-przegladarka)).
- ⬜ Integracje MCP per agent (kalendarz, mail, notatki, dysk): zależą od aplikacji, których używasz.
- ⬜ Dogfooding: tydzień pracy każdego agenta na prawdziwych zadaniach, poprawki promptów i skilli.
- ⬜ Test floty: „wypuść landing nowego produktu” (sherlock → web + studio → złożenie u Jarva, Jarvo ocenia).
- 🟡 **Twórca aplikacji** `jarvo-mobile` (aplikacje mobilne w Expo od pomysłu do sklepu: darmowy audyt mobilny, prototyp
  na telefonie, testy na Androidzie i w symulatorze iOS, bramka aplikacji, 44-punktowa lista kontrolna sklepów, zrzuty,
  obsługa odrzuceń, aplikacja ze strony firmy, utrzymanie): projekt zaakceptowany 2026-10-01; etapy 1, 2, 4 i 6 gotowe
  (10 skilli własnych + 20 zewnętrznych, szablon Expo SDK 57, 34 scenariusze evals, 5 ataków red teamu, pokój „Pracownia
  aplikacji”); etapy 3 i 5 gotowe w kodzie, czekają na telefon testowy (KVM albo binder), pierwszy przebieg iOS w GitHub
  Actions i pierwszą aplikację na kontach właściciela ([MOBILE.md](MOBILE.md) §16).
- 🟡 **Computer use i server use** ([KOMPUTER.md](KOMPUTER.md)): Komputer Jarva (pulpit z Chromium w osobnym kontenerze,
  `jarvo komputer on`), kanał z twardymi zasadami (płatność, wysyłka i publikacja tylko ze zgodą właściciela w karcie,
  karty i kody = człowiek); na ekranie i telefonie pracuje sam Jarvo (5 skilli ekranu, 2 ataki red teamu; osobny agent
  ekranu usunięty 2026-11-14): etapy K0–K3 gotowe;
  K6 (Ręce: Twój komputer z Linuksem, macOS albo Windows, `jarvo komputer rece on`, profil rąk `jarvo-ekran`) w kodzie,
  przed pierwszą próbą na żywo z prawdziwym sterownikiem; K4 (Ekran w HQ: podgląd, Przejmij, Oddaj, Zatrzymaj) i K5
  (terminal i serwery) w kolejce.
- 🟡 Dopracowanie słabszych agentów (Łowca, Ads, Sherlock, Studio) i audyt zgodności (cookies, zgody, Omnibus)
  jako skill Weba: plan w [ROZWOJ-FLOTY.md](ROZWOJ-FLOTY.md); naprawy z §3 (ocena leadów, tabela „komu oddać”, martwe ścieżki Ads)
  zrobione 2026-10-01. Nowi specjaliści: na razie żadni (dwie rundy propozycji odłożone, [ROZWOJ-FLOTY.md](ROZWOJ-FLOTY.md) §6).

### Faza 5: Automatyzacje i rój
- ✅ Rutyny: patrol co 30 min (bez modelu, gdy spokój), poranny brief, przegląd tygodnia, świeżość wiedzy.
- ✅ Wzorce roju w `dispatch-playbook` (research → wykonanie → złożenie, zależności kart).

### Faza 6: Jakość, koszty, bezpieczeństwo
- ✅ Evals na stagingu (`scripts/evals-staging.sh`), sędzia LLM + sprawdzenia deterministyczne.
- ✅ Koszty: poziomy modeli w `fleet.yaml` i `reasoning_effort` per agent; przy presecie `openrouter` osobny klucz z limitem na agenta.
- ✅ Bezpieczeństwo: zgody (A2 tylko z człowiekiem, praca bez nadzoru = odmowa), sekrety tylko w `.env`, Tailscale.
- ✅ Red team na promptfoo (`security/redteam/`, `scripts/redteam.sh`, 23 ataki) i wspólne zakazy floty
  (`shared/security/deny.yaml`).
- ⬜ Przegląd kosztów po 2 tygodniach, korekta poziomów modeli.

### Faza 7: Pętla samodoskonalenia
- ✅ `harvest-skills.sh`: skille utworzone lub zmienione przez agentów → przegląd → repo.
- ✅ `fleet-improvement` Jarva: wnioski z przeglądu tygodnia jako propozycje zmian.
- ⬜ Wersjonowanie floty (tagi), changelog wydań.
- 🟡 Pętla samodoskonalenia z pomiarem ([RSI.md](RSI.md), zgoda właściciela 2026-10-13): R0 pomiar evals ✅ 2026-10-13
  (sędzia z innej rodziny, historia i punkt odniesienia, zbiór odłożony, kanarki, powtórzenia, trend w HQ i w przeglądzie
  tygodnia); R1 ✅ 2026-10-13 (księga lekcji z pomiarem skutku `lekcje.py`, poczekalnia skilli agentów ze skanem
  i zgodą przypiętą do odcisku `poczekalnia.py`); R2 ✅ 2026-10-13 (kuźnia skilli `scripts/kuznia.sh`: poprawka jednego
  skilla z porażek zbioru roboczego, limity, pojedynek w evals, bramki, raport i karta decyzji); ⬜ R3 workflowy Jarva (po R2).
- 🟡 Instalator jednym poleceniem na Linuksie, macOS i Windowsie (Docker, WSL i autostart instalowane same): plan w [INSTALER.md](INSTALER.md);
  etap 1 (Linux: pakiety, Docker Engine, polecenie `jarvo`, autostart, `uninstall`, test od zera w kontenerze) ✅ 2026-09-30;
  etap 2 (gotowy obraz amd64/arm64 w GHCR) i etap 3 (macOS: Homebrew, Colima, wolumeny, LaunchAgent) zbudowane 2026-10-09,
  macOS czeka na próbę na prawdziwym Macu; etap 4 (Windows: WSL2, restart i dalszy ciąg, dystrybucja `Jarvo`, autostart)
  zbudowany 2026-10-09, czeka na próbę na prawdziwym Windowsie.
- 🟡 Jarvo natywnie na Windows, macOS i Linuksie (bez Dockera i WSL, każda funkcja, jedno polecenie instalacji, macierz CI
  na 5 runnerach): plan w [NATYWNIE.md](NATYWNIE.md) z 2026-10-24; etapy E0–E14; decyzje właściciela z 2026-10-24 w § (i) (bez macOS Intel, minimum macOS 15, domyślne zgody „projekt”).
  W toku E0–E4 (stan w § (g) planu): manifest i pobieracz, Hermes z przypięcia, nadzorca, autostart, polecenie `jarvo`,
  instalator z bootstrapem `jarvo/bootstrap/` (osobny adres do E13) i wtyczka zgód; sprawdzone na Windows 11.

### Faza ∞
Wake word, Home Assistant, aplikacja mobilna, kolejne specjalizacje…

**Pomysły do zbadania (zapisane, żeby nie uciekły):**
- **Onboarding po instalacji (plan użytkownika, do zrobienia):** przewodnik krok po kroku dla nietechnicznej osoby:
  co robi każdy agent, jak z nim rozmawiać, przykładowe pierwsze prośby, podstawowe pytania o firmę i markę na start.
  W nim świadome pobranie cięższych rzeczy (np. model mowy Parakeet ~0,65 GB) z paskiem postępu, zamiast
  niespodzianki przy pierwszym użyciu.
- **Cua** ([trycua/cua](https://github.com/trycua/cua), MIT): „ręce” agenta do programów okienkowych. Cua Driver
  (MCP `cua-driver mcp`, Linux/Windows/macOS) klika przez drzewo dostępności; rozszerzenie **Cua Perception**
  (opcjonalne) czyta piksele, gdy drzewa nie ma (kanwy, gry, zdalne pulpity): zrzut → oznaczone regiony
  (OmniParser + PP-OCR, na CPU, bez sieci), klik wskazuje ID regionu związane z konkretnym zrzutem
  (`capture_id`, wygasa po 60 s, bez klikania w gołe współrzędne), więc poradzą sobie modele bez „celowania”.
  Uwaga: OmniParser w Perception jest na **AGPL-3.0** (tylko użytek prywatny, bez udostępniania innym).
  Sam odczyt tekstu z pikseli flota już ma: wspólny skill `odczyt-ekranu` (Indra OCR, 2026-10-17) daje tekst
  i ramkę napisu ze zrzutu (`ocr.py --szukaj`), więc z Perception zostałoby tylko rozpoznawanie ikon i przycisków.
  Kandydat: osobny pulpit XFCE w kontenerze uruchamianym na żądanie (zmierzyć RAM na VPS 8 GB),
  sterowanie Twoim Windowsem tylko za zgodą (A2). Chmura Cua Fleets jest płatna: pomijamy.
- **„Drugi mózg” (analiza 8 repo, 2026-09-28):** Jarvo działa na Hermesie, który już ma pamięć, `session_search`,
  kanban z zależnościami i dostawców pamięci (w tym mem0), więc bierzemy tylko to, czego brak.
  - **Wdrożone:** `DeusData/codebase-memory-mcp` 0.11.0 (MIT) jako skill `kod/graf-kodu` u Weba, w trybie
    poleceń (nie MCP: opisy 17 narzędzi nie jadą w każdym zapytaniu), pobierany przy pierwszym użyciu z SHA-256
    (program 300 MB, więc nie w obrazie), bez obserwatora i UI. Test na repo Jarvo: indeks ~7 s, pytanie ~5 s;
    trafność dobra przy zwykłych importach, błędy przy tych samych nazwach w różnych modułach i importach
    dynamicznych, stąd zasada „graf = wskazówka, potwierdź w pliku”.
  - **Skarbiec wiedzy (drugi mózg): zbudowany według [WIEDZA.md](WIEDZA.md)** (2026-09-30): wzorzec LLM Wiki
    Karpathy'ego, wtyczka Hermesa `jarvo-wiedza` jako dostawca pamięci, zakładka „Wiedza” z grafem. `AgriciDaniel/claude-obsidian`
    (MIT) **nie** jako rdzeń (WIEDZA.md, decyzja W9: 15 skilli i własny rdzeń dublują Hermesa), bierzemy z niego pomysły;
    `Graphify-Labs/graphify` (Apache-2.0) bez zastosowania: graf kodu mamy w `graf-kodu`.
  - **Pomijamy:** `tobi/qmd` (MIT; tryb semantyczny pobiera 3 modele GGUF ~2 GB: za ciężko na VPS 8 GB),
    `garrytan/gbrain` (MIT; Bun, własny serwer, demon wzbogacania i płatne embeddingi: za ciężko),
    `thedotmack/claude-mem` (Apache-2.0; wtyczka Claude Code z workerem w tle, dubluje pamięć
    i `session_search` Hermesa), `mem0ai/mem0` (Apache-2.0; Hermes ma go jako dostawcę, ale to chmura z kluczem,
    a wtyczka przeglądarki nas nie dotyczy), `gastownhall/beads` (MIT; tracker na Dolt, dubluje kanban Hermesa).
- **Edytor filmów** (inspiracja: diffusionstudio/editor, MPL-2.0, nie forkujemy). **Wdrożone** ([HQ.md §2a](HQ.md#2a-edytor-filmów)):
  Wideograf renderuje `*.edycja.json` tym samym silnikiem co HQ (`projekt.py render`), napisy z mowy (Parakeet),
  znaczniki ciszy i „yyy” do wycięcia. **Dalsze kroki:** przejścia i animacje napisów przez ffmpeg.

---

## 7. Decyzje do podjęcia (z rekomendacjami)

| # | Decyzja | Rekomendacja | Dlaczego |
|---|---|---|---|
| D1 | Lista specjalistów | ✅ Ustalone: flota v1 (sekcja 8) | |
| D2 | Modele | ✅ Domyślnie `openai-codex` (`gpt-6-luna` na wszystkich poziomach, głębia przez `reasoning_effort`: high dla Jarva, low dla reszty); presety `openrouter` / `commandcode` / `commandcode-anthropic` przez `JARVO_MODEL_PROVIDER`; obrazy i wideo przez OpenRouter | Orkiestracja wymaga osądu, a wykonanie jasno opisanych zadań nie |
| D3 | Gdzie działa | ✅ Ustalone: VPS (x86_64, UE), Docker, szczegóły w [VPS.md](VPS.md) | |
| D4 | Główny kanał | ✅ Panel Jarvo (HQ) + CLI; Telegram (DM + grupa „Jarvo HQ” z tematami) jako opcja `JARVO_TELEGRAM=1` (decyzja 30.11) | Jedna rozmowa, raporty i powiadomienia w jednym miejscu, działa z telefonu |
| D5 | Wspólna pamięć | ✅ MVP: wbudowana pamięć + USER.md z onboardingu; Honcho (self-host) w fazie 3, gdy MVP okaże się za mały | Mniej ruchomych części na start; Honcho nadal pasuje do modelu „wspólny użytkownik, osobni agenci” |
| D6 | Nazewnictwo profili | Prefiks `jarvo-` (`jarvo-web`, `jarvo-sherlock`…) | Profile stają się komendami w shellu, a prefiks unika kolizji |
| D7 | Język | Polski domyślnie, skille technicznie po angielsku tam, gdzie pomaga modelowi | Naturalna rozmowa i precyzyjne instrukcje |

---

## 8. Flota v1

Osiem profili. Pełna specyfikacja (zakres, skille, narzędzia, rubryki sędziego) jest w
[FLEET.md](FLEET.md), a rejestr maszynowy w [`fleet.yaml`](../fleet.yaml).

| Profil | Rola |
|---|---|
| `jarvo` | Jarvo, szef floty: przyjmuje zlecenia, rozdziela, ocenia, raportuje; sam robi szybkie sprawy, dokumenty, prototypy i pakiet końcowy misji |
| `jarvo-web` | Web Senior Dev: strony od faviconu po SEO, uczy się marki |
| `jarvo-sherlock` | Researcher-detektyw: wiele źródeł, weryfikacja faktów |
| `jarvo-studio` | Marketing i kreacja: grafiki, copy, kampanie, social media |
| `jarvo-wideo` | Wideograf: krótkie filmy, montaż, lektor, napisy, klipy, wideo AI |
| `jarvo-ads` | Specjalista Ads: Meta i Google Ads, kampanie, testy A/B/C, raporty; wydaje tylko w kopercie z kodem |
| `jarvo-lowca` | Łowca leadów: sygnały zakupowe z oficjalnych źródeł → ranking firm z „dlaczego teraz” i kontaktem; niczego nie wysyła |
| `jarvo-mobile` | Twórca aplikacji: „natywna czy PWA” z kosztami, darmowy audyt mobilny, aplikacje Expo do App Store i Google Play |

Kolejni specjaliści dojdą później, każdy według tego samego kontraktu.

## 9. Zasady projektu

1. **Nie forkujemy Hermesa.** Budujemy na krawędziach (profile, skille, MCP, pluginy).
   Jeśli czegoś brakuje w rdzeniu, najpierw szukamy rozwiązania w skillu lub pluginie.
2. **Repo jest źródłem prawdy.** Wszystko, co definiuje flotę, jest w git. Dane użytkownika
   (pamięć, sesje, klucze) nigdy nie trafiają do repo.
3. **Jeden specjalista naraz.** Każdego „dogfoodujemy” i testujemy evalsami przed dodaniem następnego.
4. **Nie psujemy cache’u promptów.** Zmiany SOUL i skilli działają od nowej sesji (tak projektuje Hermes).
5. **Bezpieczeństwo domyślnie:** zatwierdzanie ryzykownych komend, crony z dystrybucji startują wstrzymane (rutyny
   Jarva włączają się same dopiero po podłączeniu mózgu).
