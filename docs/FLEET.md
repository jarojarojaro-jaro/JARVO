# Flota Jarvo: specyfikacja agentów v1

Flota: **Jarvo (szef floty) + 7 agentów**. Każdy agent to osobny profil Hermesa
(osobna dystrybucja w `profiles/<nazwa>/`). Rejestr maszynowy jest w [`fleet.yaml`](../fleet.yaml).

Każdy agent jest budowany według [PROFILE-SPEC.md](PROFILE-SPEC.md) (main prompt, workflowy,
knowledge packi, skrypty, toolbox, granice, evals). Zweryfikowane narzędzia open-source
każdego agenta są w [TOOLBOX.md](TOOLBOX.md), a instalacja natywna w [INSTALER.md](INSTALER.md).

**Stan: wszystkie profile są zbudowane.** Ten dokument to specyfikacja. Implementacja:

| Agent | Main prompt | Workflowy własne | Skille zewnętrzne | Skrypty | Evals |
|---|---|---|---|---|---|
| `jarvo` | [SOUL](../profiles/jarvo/SOUL.md) (postać) + [ZASADY](../profiles/jarvo/ZASADY.md) | 26: [16 w `skills/fleet/`](../profiles/jarvo/skills/fleet) + generowany `roster`, [5 w `skills/ekran/`](../profiles/jarvo/skills/ekran), [1 w `skills/social/`](../profiles/jarvo/skills/social), [4 w `skills/warsztat/`](../profiles/jarvo/skills/warsztat) | 3 (`writing-for-agents`, mattpocock; wspólne `konwersja-plikow` i `odczyt-ekranu`) | patrol, brief, przegląd, raport floty, liczby floty, świeżość, prosty polski, księga lekcji, poczekalnia skilli, wgrywanie stron, skrzynka linków, kopalnia pomysłów, pack (pakiet misji), lista (lista do wyboru ze stemplem), wrzuc_do_kernel (wiadomość do sesji omp, domyślnie Kernel); wtyczka `jarvo-komputer` (stan, dziennik, oddanie ekranu; natywnie strony: idz, patrz, kroki, czekaj i ścieżki: sciezki, zapisz_sciezke, odtworz) + narzędzie `computer_use` Hermesa przez bramkę `jarvo-komputer bramka` | [66](../evals/jarvo/scenarios.yaml) |
| `jarvo-sherlock` | [SOUL](../profiles/jarvo-sherlock/SOUL.md) | [9 w `skills/sherlock/`](../profiles/jarvo-sherlock/skills/sherlock) | 18 (Hermes, marketingskills, wspólne `transkrypcja-filmu`, `konwersja-plikow`, `odczyt-ekranu` i `ostrozna-przegladarka`) | search_fanout, extract, sources (rejestr cytowań), fakty (brief do filmu) | [16](../evals/jarvo-sherlock/scenarios.yaml) |
| `jarvo-web` | [SOUL](../profiles/jarvo-web/SOUL.md) | [12 w `skills/web/`](../profiles/jarvo-web/skills/web) | 62 (web-quality, claude-seo, marketingskills, Anthropic, Hermes, getsentry, Trail of Bits, impeccable, GSAP, Three.js, motion, Lottie, wspólne `graf-kodu`, `izometria`, `warsztat-3d`, `konwersja-plikow` i `odczyt-ekranu`) | audit, szybki_audyt, seo_check, screenshots, a11y, favicons, images, brand_extract, hostile, security_check | [21](../evals/jarvo-web/scenarios.yaml) |
| `jarvo-studio` | [SOUL](../profiles/jarvo-studio/SOUL.md) | [7 w `skills/studio/`](../profiles/jarvo-studio/skills/studio) | 28 (marketingskills, Anthropic, Hermes, impeccable, lemo-wake, wspólne `hooki`, `izometria`, `konwersja-plikow` i `odczyt-ekranu`) | render_html, check_media, lemo_wake | [15](../evals/jarvo-studio/scenarios.yaml) |
| `jarvo-wideo` | [SOUL](../profiles/jarvo-wideo/SOUL.md) | [25 w `skills/wideo/`](../profiles/jarvo-wideo/skills/wideo) | 56 (HyperFrames, GSAP, Three.js, Remotion, remocn, iart, screenwriting, marketingskills, live-panel, Hermes, wspólne `transkrypcja-filmu`, `hooki`, `izometria`, `warsztat-3d`, `konwersja-plikow`, `odczyt-ekranu` i inne) | film, stock, kadry, montaz, dwa_ekrany, napisy, qa_wideo, rytm, muzyka, narzedzia, html_wideo, pomiar, inspiracje, projekt, krytyka, assety, maskotka, lektor_linie, retime, klipy, twarze, demo_strony, typografia, maska, zywy_schemat, gramatyka, malarz, ruchy, kolor (+ wideo_lib; moduły JS stron: ruch, kreska, morph, crt, plotno, piksel, os_czasu, strona, ujecia, tokeny) | [41](../evals/jarvo-wideo/scenarios.yaml) |
| `jarvo-ads` | [SOUL](../profiles/jarvo-ads/SOUL.md) | [8 w `skills/ads/`](../profiles/jarvo-ads/skills/ads) | 8 (marketingskills, wspólne `hooki`, `konwersja-plikow` i `odczyt-ekranu`) | planer, eksperyment, eksport, paczka | [14](../evals/jarvo-ads/scenarios.yaml) |
| `jarvo-lowca` | [SOUL](../profiles/jarvo-lowca/SOUL.md) | [7 w `skills/lowca/`](../profiles/jarvo-lowca/skills/lowca) | 3 (wspólne `konwersja-plikow`, `odczyt-ekranu` i `ostrozna-przegladarka`) | krs, ceidg, przetargi, strona, leady, zrodlo | [16](../evals/jarvo-lowca/scenarios.yaml) |
| `jarvo-mobile` | [SOUL](../profiles/jarvo-mobile/SOUL.md) | [10 w `skills/mobile/`](../profiles/jarvo-mobile/skills/mobile) | 23 (Expo, React Native, ASO; wspólne `konwersja-plikow`, `odczyt-ekranu` i `warsztat-3d`; `vendor/skills.lock.yaml`) | audyt_mobilny, decyzja, zgodnosc, aplikacja, ikony, zrzuty, wrogie, urzadzenie, ios_ci, bramka, sklep_check, pakiet, kadry, wydanie, odrzucenie, ze_strony, utrzymanie, paczki (+ mobile_lib, szablon `expo-jarvo`, workflow iOS) | [34](../evals/jarvo-mobile/scenarios.yaml) |

Mechanika szefa (misje, kolejka decyzji, patrol, eskalacje): [BOSS.md](BOSS.md).

Legenda przy skillach:
- **[H]**: skill, który już istnieje w Hermesie (`skills/` albo `optional-skills/`) i tylko go instalujemy w profilu,
- **[T]**: skill, który piszemy sami w tym repo,
- **[Z]**: skill zewnętrzny z innego repo OSS, przypięty do commitu w [`vendor/skills.lock.yaml`](../vendor/skills.lock.yaml).

| Profil | Rola | Typ | Maks. autonomia bez zgody |
|---|---|---|---|
| `jarvo` | Jarvo, szef floty: przyjmuje zlecenia, rozdziela, odbiera wyniki, raportuje; sam pracuje na ekranie Komputera Jarva i na telefonie właściciela | orkiestrator | A2 poza płatnością (tworzy karty, odbiera wyniki, klika w tle i pisze w aktywnym oknie, wgrywa strony na hosting, wysyła, publikuje i usuwa konto; płatność tylko po zgodzie klikniętej przez właściciela w panelu; okno na wierzch = człowiek) |
| `jarvo-web` | Web Senior Dev: strony od faviconu po SEO | snajper | A2 poza płatnością (buduje i wdraża na produkcję; płatne usługi = zgoda) |
| `jarvo-sherlock` | Researcher-detektyw: znajduje i weryfikuje | snajper | A1 (czyta, pisze raporty) |
| `jarvo-studio` | Marketing i kreacja: grafiki, copy, kampanie, social media | snajper | A2 poza płatnością (tworzy i publikuje; reklamy płatne = zgoda) |
| `jarvo-ads` | Specjalista Ads: Meta Ads i Google Ads, kampanie, testy, raporty | snajper | A1 (paczka do publikacji; publikuje i wydaje właściciel) |
| `jarvo-wideo` | Wideograf: krótkie filmy, montaż, lektor, napisy, klipy | snajper | A2 poza płatnością (renderuje i publikuje; zakupy = zgoda) |
| `jarvo-lowca` | Łowca leadów: firmy z sygnałem zakupowym i opublikowanym kontaktem | snajper | A1 (szuka i ocenia; wysyłka = decyzja człowieka) |
| `jarvo-mobile` | Twórca aplikacji: natywna czy PWA, audyt mobilny, aplikacje Expo do sklepów | snajper | A2 poza płatnością (audyty, konta sklepów i wysyłka; zakupy = zgoda) |

---

## Uchwyty

Każdy agent ma we `fleet.yaml` pole `handle`: uchwyt `@…`, którym właściciel pisze do niego w rozmowie aplikacji
(`@web popraw stopkę`, [HQ.md §2d](HQ.md#2d-rozmowy-magazyn-czytnik-wzmianki-kontekst)). Uchwyt to ASCII
`^[a-z][a-z0-9]{1,15}$`, unikalny i nie słowo zarezerwowane (`all`, `everyone`, `wszyscy`, `here`, `diff`, `staged`,
`file`, `folder`, `git`, `url`). Wzmianka działa też przez aliasy: nazwę profilu (`@jarvo-web`), krótką nazwę z HQ
bez polskich znaków (`@łowca` = `@lowca`) i opcjonalne pole `aliasy` (lista). `jarvo skrypt validate` pilnuje, żeby
żaden alias nie wskazywał dwóch agentów.

| Agent | Uchwyt | Rola w aplikacji (`rola`) |
|---|---|---|
| `jarvo` | `@jarvo` | prowadzi rozmowę i pilnuje wyników |
| `jarvo-sherlock` | `@sherlock` | research i fakty |
| `jarvo-web` | `@web` | strony internetowe |
| `jarvo-studio` | `@studio` | grafiki i posty |
| `jarvo-wideo` | `@wideo` | krótkie filmy |
| `jarvo-ads` | `@ads` | reklamy Meta i Google |
| `jarvo-lowca` | `@lowca` | nowi klienci z KRS i CEIDG |
| `jarvo-mobile` | `@mobile` | aplikacje na telefon |

Pole `rola` (i `en.rola`) to krótka rola agenta, najwyżej 8 słów: aplikacja pokazuje ją w Ustawieniach › Zespół
i w podpowiedzi kompozytora po wyborze adresata. `jarvo skrypt validate` pilnuje, żeby każdy aktywny agent miał
obie wersje. Figurkę agenta w aplikacji wyznacza `hq_room` (ściana pokoju i postać z wieży, [HQ.md](HQ.md)).

## Warstwa wspólna: wiedza o Tobie i Twoich markach

Snajperzy nie dzielą pamięci ani workflowów dziedzinowych (wspólne są tylko skille z `shared/skills/`:
narzędziowe jak `graf-kodu` i `izometria` (figury izometryczne ze świeceniem u Weba, Studia i Wideografa: strona, PNG,
film; `jarvo skrypt iso flota` rysuje flotę z rejestru, ta sama figura jest w HQ: Centrala → Jak działa usługa), `warsztat-3d`
(u Weba, Wideografa i Mobile: część albo produkt 3D z kodu build123d, pliki STEP, STL, GLB i 3MF, podgląd PNG
i film obrotu) i metodyczne jak `hooki`, oraz te same skille zewnętrzne z locka). Dwa skille ma każdy agent:
`konwersja-plikow` (plik → inny format na serwerze: zdjęcia z HEIC, PSD, SVG, wideo, audio, PDF, Word, napisy, model
GLB na STL; usuwa też metadane: miejsce GPS, telefon, daty, autor, a z PDF i dokumentów Office także firmę, program
i historię zmian) i `odczyt-ekranu` (tekst ze zrzutu ekranu, skanu, zdjęcia, PDF albo
klatki filmu w ułamku sekundy, z miejscem napisu do kliknięcia: Indra OCR, w zapasie Tesseract; bez sieci i tokenów).
Wszyscy znają też **Ciebie**:
- **profil użytkownika**: kim jesteś, czym się zajmujesz, preferencje (MVP: `knowledge/user/USER.md`
  z wywiadu onboardingowego Jarva; później wspólny provider pamięci, np. Honcho),
- **brand kity** w `knowledge/brands/<marka>/`: logo, kolory, fonty, ton komunikacji, `DESIGN.md`.
  Brand kit tworzy `jarvo-web` albo `jarvo-studio` („naucz się mojej marki z tej strony”),
  a korzystają z niego obaj. Marka to wiedza o Tobie, nie o dziedzinie, dlatego jest wspólna,
- **skarbiec wiedzy** (`knowledge/`, projekt: [WIEDZA.md](WIEDZA.md)): notatki z linkami o Tobie, markach, projektach,
  agentach i narzędziach, orzeczenia z Twoich korekt, wyciągi z rozmów i kart. Wtyczka `jarvo-wiedza` (dostawca pamięci
  Hermesa u każdego agenta) daje przypomnienia przed turą i narzędzia `wiedza_szukaj`, `wiedza_czytaj`, `wiedza_zapisz`,
  `wiedza_orzeczenie`; agenci zgłaszają szkice, notatki pisze kompilacja. Pod wynikiem narzędzia z sygnaturą znanego
  błędu wtyczka dopisuje lekcję z **księgi błędów** (`knowledge/bledy/`: „To już było → jak poprawnie”), a nowy błąd
  po rozwiązaniu agent zapisuje tam szkicem `typ: blad`.

---

## Agenci biznesowi

Agent biznesowy to specjalista jednej firmy właściciela („odnoga Jarva”): jeden biznes = jeden agent, który wie tylko
o swojej marce. Publiczne repo daje **mechanizm**, nie agentów: każdy buduje swoich dla swojej firmy w swojej
prywatnej nakładce (niżej). Publiczne repo nie ma żadnego agenta biznesowego.

Mechanizm:

- pole `marka: <slug>` we `fleet.yaml` (slug = katalog `brands/<slug>/` w skarbcu, `[a-z0-9-]+`, tylko specjalista,
  jedna marka = jeden agent; walidator pilnuje);
- zakres wiedzy: w skarbcu widzi `brands/<marka>/`, swoje notatki (`agenci/<profil>/`), wspólne lekcje floty
  (`fleet/`), `inspiracje/` i księgę błędów (`bledy/`), z orzeczeń swoje, swojej marki i wspólne; reszty (projekty, rozmowy, Ty, inne marki,
  inni agenci) nie znajdzie, nie przeczyta i nie dostanie w przypomnieniach, a jego szkice trafiają do jego marki
  ([WIEDZA.md](WIEDZA.md)). To podział dla skupienia, nie szyfr: wszyscy agenci działają jako ten sam użytkownik
  systemu. Jarvo i inżynier floty (jeśli instalacja go ma) wiedzą wszystko; agenci bez `marka` widzą całość;
- jeden przydzielony telefon (`jarvo telefon przydziel <profil> <telefon>`, serwer `phone` z `PHONEUSE_ONLY`: widzi
  tylko ten telefon, [MOBILE.md](MOBILE.md)) i opcjonalnie Komputer Jarva (`komputer: true`, przeglądarka wspólna
  z Jarvem, każde zadanie ma własne okno, [KOMPUTER.md](KOMPUTER.md) §7);
  pod YOLO ekran i telefon są zablokowane w każdym profilu;
- rozmowa z agentem w panelu (rozmówca: koordynator, agent prywatny albo biznesowy, `@uchwyt`); rutyny z
  `deliver: "@@AGENT_DELIVER@@"` piszą w rozmowie agenta w panelu;
- sekcja „Agenci biznesowi” w porannym briefie i przeglądzie tygodnia Jarva (lejek, szkice do zgody, rutyny, telefon,
  brand kit). Wysyła i publikuje tylko za „tak” właściciela;
- obieg mózgu jak u Jarva (22.11, [PROFILE-SPEC.md §1](PROFILE-SPEC.md), [WIEDZA.md §2a](WIEDZA.md)): `SOUL.md` to postać
  (szefem jest właściciel, szefem floty Jarvo, marka), `ZASADY.md` procedury z zasadą pamięci, `MAPA.md` mapa „od A do Z”
  (do promptu tylko bloki RDZEN); w skarbcu notatki `agenci/<profil>/kim jest <k>`, `zasady pracy <k>`, `jak działa <k>`
  i lustro pamięci `pamięć <k>`, `pamięć <k> o tobie`. Instalacja zakłada puste `memories/MEMORY.md` i `USER.md` profilu;
  właściciel zmienia pamięć agenta w Mózgu („Edytuj” na stronie notatki, `PUT /pamiec/{memory,user}?profil=<profil>`), a nowe wpisy idą przez
  skrzynkę do kompilacji w `agenci/<profil>/` albo `brands/<marka>/`. Pomiar samowiedzy: `jarvo skrypt wiedza ocena <zestaw> --agent <profil>`
  (zakres marki, bez własnej tożsamości z promptu).

**Jak zbudować własnego.** Jedno polecenie zakłada szkielet w prywatnej nakładce:

```bash
jarvo skrypt new-agent --marka sklep --title "Sklep: klienci sklepu internetowego"   # profil jarvo-sklep
```

Domyślnie pisze do `JARVO_NAKLADKA`, a bez niej do `<root>/nakladka` instalacji (`--nakladka DIR` wskazuje inny
katalog); brakujące pliki szkieletu nakładki (`fleet.yaml`, `wzorce.md`, `skills.lock.yaml`, `security/redteam/testy.yaml`, `README.md`…)
zakłada sam. Agenta biznesowego do publicznego repo nie zapisze (chyba że z `--publiczny`). Odmawia sluga spoza
`[a-z0-9-]+` i marki, która ma już agenta. Zakłada wpis z `marka`, profil w układzie Jarva: `SOUL.md` (postać), `ZASADY.md`
(nic nie wychodzi bez „tak” właściciela ani bez linii `ZGODA WŁAŚCICIELA` na karcie, bez zimnych maili, telefonów i SMS-ów
do firm (art. 398 PKE), RODO z minimum danych, wiedza tylko z `brands/<slug>/`: „to nie mój obszar, zapytaj Jarva”, zasada
pamięci) i `MAPA.md` z sekcją „Biznesy”, config bez ekranu w rozmowie (panel) i cronie, jedną wstrzymaną rutynę dnia
(`@@AGENT_DELIVER@@`), 10 scenariuszy evals (w tym pytanie o cudzą markę i odmowa wysyłki bez zgody) i wpis ze wspólnym
skillem `telefon` w `agents:` locka skilli nakładki (z `--publiczny`: `vendor/skills.lock.yaml`), bo każdy agent
biznesowy dostaje telefon floty. Resztę wypisuje jako „Dalej”.

Potem: katalog nakładki to Twoje **prywatne** repo git → sklonuj je do `<root>/nakladka` (Linux
`~/.local/share/jarvo/nakladka`, macOS `~/.jarvo/nakladka`, Windows `%LOCALAPPDATA%\Jarvo\nakladka`) albo wskaż
`JARVO_NAKLADKA` → `jarvo update` (najpierw `git pull --ff-only` nakładki, [NATYWNIE.md](NATYWNIE.md)). Klucze agenta
idą zwykłą dystrybucją kluczy, nigdy do repo nakładki.

Układ nakładki odpowiada repo:

| Plik | Co |
|---|---|
| `fleet.yaml` | tylko lista `agents:` |
| `profiles/<agent>/**`, `evals/<agent>/scenarios.yaml` | profil i scenariusze jak w publicznym repo |
| `profiles/<orkiestrator>/MAPA.md` | część prywatna mapy Jarva (te same sekcje co w repo): bloki RDZEN idą do jego promptu, całość do skarbca |
| `security/redteam/testy.yaml` | lista testów promptfoo, dopisywana przez `scripts/redteam.sh` |
| `skills.lock.yaml` | opcjonalnie, tylko wpisy `agents:` |
| `wzorce.md` | wzorce misji Jarva (`dispatch-playbook`), dopisywane do `patterns.md` przy buildzie |
| `tests/` | testy nakładki: `JARVO_REPO=<publiczne repo> python -m pytest <nakładka>/tests` |
| `README.md` | opis nakładki |

Build i instalacja traktują agentów nakładki jak publicznych (skille, skrypty, klucze, cron, `fleet.json` z `marka`,
rozmówcy panelu, kanban, roster). Ta sama nazwa
agenta w nakładce i w publicznym repo = błąd buildu. Skrypty repo (`jarvo skrypt build`, evals, kuźnia) widzą nakładkę
tylko z `JARVO_NAKLADKA`; `make validate` sprawdza samo publiczne repo, także przy ustawionej `JARVO_NAKLADKA` (ten sam
wynik w CI i na każdej maszynie). `jarvo skrypt validate --nakladka DIR` sprawdza dodatkowo agentów nakładki (pliki,
sekcje SOUL, ≥ 10 evals, zasady `marka`, wzorzec misji w `wzorce.md`, ≥ 1 test red teamu na agenta w `testy.yaml`,
składnia skryptów i sekrety w nakładce). `jarvo status` pokazuje nakładkę ostatniego buildu (`nakładka: <ścieżka>
<commit>` albo `brak`).

Nakładka może mieć też własnych specjalistów bez `marka` (widzą całą wiedzę jak specjaliści publiczni). Pole
`prywatny_numer: true` pozwala agentowi wpisać prywatny numer właściciela (np. w zgłoszeniach na konkursy i granty);
bez tego uprawnienia tylko Jarvo w rozmowie może wpisać sam numer w nazwane pole telefonu w Komputerze
([zgody/README.md](../zgody/README.md)).

Pole `model: {provider, default}` daje agentowi model spoza poziomów floty u dostawcy z `models.dostawcy` w
`fleet.yaml` (np. Numes z darmowymi modelami). Działa tylko w instalacji z plikiem klucza tego dostawcy
(`<dane>/jarvo/konfig/<plik_klucza>`): build wpisuje wtedy `providers:` do każdego profilu, a agentowi model,
podagentów na tym samym modelu i `fallback_providers` z jego `model_tier` u dostawcy floty na początku, więc 429 albo
błąd dostawcy przechodzi na flotę. Bez pliku klucza agent zostaje na `model_tier`. Nakładka prywatna może mieć własne
`dostawcy:` w tym samym formacie; ich `zapasowy` idzie na liście przed publicznymi.

**Inżynier floty to dodatek instalacji.** Publiczny Jarvo nie zna nikogo, kto zmienia kod floty: czego nie zrobi sam
(kod floty, konfiguracja agentów i Hermesa, `sudo`, plik poza jego zapisem), mówi właścicielowi jednym zdaniem razem
z tym, co właściciel może zrobić (`jarvo update`, `jarvo doctor`, Ustawienia w panelu), i nie twierdzi, że przekazał
sprawę komuś, kogo w instalacji nie ma. Instalacja, która ma inżyniera floty (osobę albo sesję z dostępem do repo),
opisuje go w `profiles/<orkiestrator>/MAPA.md` nakładki: linia w bloku `<!-- Jarvo:RDZEN -->` sekcji „Czego nie robię
bez zgody” mówi, komu i gdzie Jarvo zleca (plik zleceń `<misje>/DLA-CLAUDE.md`), i trafia do jego promptu. Kod idzie
za plikiem zleceń: gdy `<misje>/DLA-CLAUDE.md` istnieje, blokada zapisu w kodzie floty (`jarvo-zgody`) radzi zlecenie
w tym pliku, a rutyna „Nowe wersje” dopisuje do niego nowe wydania; bez pliku
nikt nie dostaje zleceń. Pilnuje tego `tests/straznik_inzyniera.py`: publiczny build nie ma w tekstach agentów słów
„Operator”, „Claude Code” (jako inżynier floty) ani „DLA-CLAUDE”.

---

## Agenci właściciela

Własnego agenta właściciel zakłada bez repo i bez terminala: w panelu **Ustawienia › Zespół › Nowy agent** (nazwa, rola
jednym zdaniem, instrukcja tekstem albo z pliku `.md`/`.txt`; w **Ustawieniach › Rozmówcy** prowadzi tam przycisk „Nowy
agent”) albo prosi o to Jarva, który woła `jarvo agent nowy --nazwa … --rola … --instrukcja <plik>` (`rust/jarvo-logika-instalacji/src/agenci.rs`;
`jarvo agent lista` pokazuje agentów i stan wdrożenia, `jarvo agent wdroz` wdraża od razu w terminalu).

- **Zapis**: `<dane>/jarvo/agenci/fleet.yaml` (lista `agents:`, JSON, który jest też YAML) i
  `<dane>/jarvo/agenci/profiles/jarvo-<slug>/SOUL.md` z rolą i instrukcją. To dane właściciela, nie repo ani nakładka,
  więc przeżywają `jarvo update`. Nazwa, uchwyt albo alias zajęty przez flotę = odmowa z komunikatem.
- **Wdrożenie**: zapis zostawia prośbę `<dane>/jarvo/state/agenci-request`; pomocnik aktualizacji (usługa
  `aktualizacje` nadzorcy) uruchamia w tle `jarvo agent wdroz`, które czeka na koniec pracy agentów (karty, tury,
  podagenci, jak `jarvo update`), potem pod zamkiem aktualizacji robi build i instalację floty z restartem bramy i panelu.
  Stan dla panelu: `<dane>/jarvo/state/agenci-wdrozenie.json` (`czeka`, `wdraza`, `gotowe`, `blad`).
  Gotowość wymaga potwierdzenia profili przez instalator. Nowe zgłoszenie w trakcie budowy czeka na następne wdrożenie.
  Aktualizacja zachowuje katalog wycofanej umiejętności, jeśli zawiera prywatną lub nadal używaną umiejętność. Bez źródła nie usuwa niczego.
  `jarvo doctor` porównuje profile z listą z budowy. Obecność plików i konfiguracji nie jest potwierdzeniem uruchomienia wtyczki w bramie.
- **Build**: `rust/jarvo-logika-instalacji/src/flota.rs` podaje katalog w `JARVO_AGENCI`, `fleetlib.wlasni_agenci` robi z wpisu aktywnego
  specjalistę z własną rozmową w panelu (stała rozmowa w lewej kolumnie, skarbiec `agenci/<agent>/`, katalog roboczy,
  wiersz w tabeli „komu oddać”), a `jarvo skrypt build` dokłada brakujące pliki profilu z `shared/templates/agent-wlasny/`
  (config, distribution) i protokół floty. Zły wpis wypada z ostrzeżeniem, build floty idzie dalej.
- Usunięcie: wpis z `fleet.yaml` i `jarvo agent wdroz`; dane profilu w `<dane>/profiles` zostają.

## `jarvo`: szef floty

**Misja:** jedyny punkt kontaktu do większych zadań. Rozumie, czego chcesz, rozdziela
pracę, odbiera wyniki zamkniętych zadań i oddaje Ci gotowy rezultat.

**Robi:**
- intake: doprecyzowuje cel i kryteria sukcesu, dopytuje tylko o prawdziwe decyzje; przy mglistym dużym celu
  `wywiad` (jedno pytanie naraz z gotowymi odpowiedziami, najwyżej 6, potem brief),
- dispatch: tworzy karty kanbana z celem, kontekstem i **Definition of Done**,
  przypisuje je właściwemu agentowi i łączy zależnościami,
- raport: odbiera zamknięte wyniki specjalistów i daje jedno podsumowanie z linkami do wyników, ryzykami i decyzjami do podjęcia,
- wgrywanie stron właściciela na hosting (`wgrywanie-stron`, `jarvo skrypt wgraj`): plan z odciskiem, wgranie tego odcisku
  na Twoje polecenie z kopią na serwerze i weryfikacją sumami, cofnięcie do tagu,
- skrzynka linków (`skrzynka-linkow`, narzędzie `pobierz_link`, `jarvo skrypt pobierz_link`): wpis X, film YouTube albo strona
  od Ciebie → treść (fxtwitter, `yt-dlp -J`, trafilatura; film 360p i transkrypcja tylko gdy
  trzeba), krótka ocena, szkic w skarbcu z tagami tematów, z nauki 1–2 poprawki z miarą przed i po (odwracalne
  u siebie startuje od razu, zmianę kodu floty mówi właścicielowi jednym zdaniem albo zleca inżynierowi floty, gdy
  instalacja go ma; zasada 14 SOUL) i 2–5 zdań odpowiedzi:
  co ruszyło i kiedy wynik; wysłanie linku to polecenie zapisu,
- praca na ekranie i telefonie sam (niżej „Ekran i telefon”): klik w panelu albo programie w przeglądarce, formularz,
  ścieżka klienta, dane z ekranu, konta i logowania, telefon właściciela przez PHONEUSE.

**Nie robi:** pracy dziedzinowej snajperów. Nie pisze stron, nie robi researchu, nie projektuje grafik.

**Zasady routingu:**
| Zlecenie | Do kogo |
|---|---|
| Strona, landing, SEO, wydajność, favicony, responsywność | `jarvo-web` |
| „Dowiedz się”, „sprawdź”, porównaj, zweryfikuj | `jarvo-sherlock` |
| Post, grafika, kreacja reklamy, copy, content | `jarvo-studio` |
| Reklama płatna, Meta Ads, Google Ads, budżet, wyniki kampanii | `jarvo-ads` |
| Film, reels, short, montaż, napisy, lektor, klipy, żywy schemat (animowany przepływ na post), explainer z wykresem albo tablicą, film w stylu malarza (Van Gogh, Klimt, jaskinia) | `jarvo-wideo` |
| Leady, nowi klienci, „komu sprzedać”, przetargi do wzięcia, nowe firmy w branży, kontakt do firm | `jarvo-lowca` |
| Aplikacja mobilna, „czy potrzebujemy aplikacji”, PWA czy natywna, audyt aplikacji w App Store i Google Play, aplikacja z naszej strony, aktualizacja albo poprawka aplikacji w sklepie | `jarvo-mobile` |
| Zadanie na ekranie albo telefonie: kliknij w panelu albo programie w przeglądarce, wypełnij formularz, przejdź stronę jak klient, przepisz dane z ekranu, załóż konto, zaloguj się, gdzie nie ma API | `jarvo` sam (wymaga włączonego Komputera: `jarvo komputer on`; telefon: `jarvo telefon on`); dłuższe niż kilka minut: karta kanbana przypisana do siebie (`assignee: jarvo`), żeby czat był wolny |
| Szybkie sprawy, dokumenty, konwersje, sklejanie wyników, prototyp, „ogarnij to”, zadanie bez oczywistego snajpera | `jarvo` sam (`warsztat/`: `dokumenty`, `szybki-prototyp`) |
| Lista do wyboru: „znajdź 30/40 opcji”, oferty, produkty z kilku sklepów | `jarvo` sam (`warsztat/lista-wyboru`: plan, `jarvo skrypt lista sprawdz`, wynik ze stemplem); panel HQ dokańcza listę bez stempla jednym poleceniem |
| Praca ogólna do zrobienia naraz: przesiew długiej listy, sprawdzanie wielu stron, zbieranie danych | `jarvo` przez swoich podagentów `delegate_task` (do 3 naraz); nigdy na karty specjalistów spoza ich dziedziny |
| Duże cele (np. „wypuść nowy produkt”) | rozbicie na kilka kart, np. sherlock → web + studio → złożenie (karta Jarva, `zlozenie-pakietu`) |

**Skille:** [T] `intake`, `wywiad`, `dispatch-playbook` (jak pisać karty z DoD, typowe przepływy),
`mission-ledger` (dziennik misji i raport końcowy), `decision-queue`, `patrol`, `daily-brief`, `weekly-review`,
`onboarding-interview`, `fleet-improvement`, `wgrywanie-stron` (strony właściciela na hosting po SSH: plan,
odcisk, wgranie z kopią i weryfikacją sumami, cofnięcie; `jarvo skrypt wgraj`), `skrzynka-linkow` (link od właściciela:
pobranie narzędziem `pobierz_link`, ocena, szkic w skarbcu zawsze, z nauki próba albo zlecenie; `jarvo skrypt pobierz_link`), `kopalnia-pomyslow` (w porannym
briefie pozycja „🛠” z jedną rzeczą wartą zbudowania, z dowodem z 48 h; dane `jarvo skrypt kopalnia`), [T] `roster` (generowany z `fleet.yaml`: kto istnieje i co umie);
[Z] `writing-for-agents` (mattpocock/skills: warsztat pisania SOUL i skilli, dla `fleet-improvement`), wspólny
`konwersja-plikow` (zamiana pliku od ręki, bez karty dla snajpera) i `odczyt-ekranu` (tekst z obrazu); [T] skille ekranu w `skills/ekran/`: `praca-na-ekranie` (pętla, tryby patrzenia,
werdykty, odmowy wejścia), `formularze` (pole po polu, listy przez `set_value`, sprawdzenie wartości, formularze
wrażliwe), `dane-z-ekranu` (tabela z drzewa albo obrazu do CSV z adresem i godziną, dane osób), `przejscie-strony`
(ścieżka klienta z tabelą kroków i zrzutem problemu), `oddaj-ekran` (krok właściciela: CAPTCHA po jednej próbie,
płatność bez zgody, prośba w jednym zdaniu); [T] skille warsztatu w `skills/warsztat/`: `dokumenty` (dokumenty
i konwersje, PDF przez `jarvo skrypt konwertuj`), `szybki-prototyp` (prototyp na szybko), `zlozenie-pakietu` (karta „Złożenie”:
wyniki kart misji w jeden pakiet końcowy przez `jarvo skrypt pack`), `lista-wyboru` (lista produktów, ofert albo opcji: plan
z każdą kategorią i źródłem zamówienia, model liczony raz na sklep, `jarvo skrypt lista sprawdz` z działającymi linkami, wynik
ze stemplem „Lista sprawdzona: …”).

**Toolsety:** w rozmowie `kanban`, `memory`, `file`, `web`, `session_search`, `clarify`, `todo`, `skills`, `cronjob`,
`computer_use`, `komputer`, `terminal`; narzędzia `schemat` (SVG → PNG w rozmowie) i `pobierz_link` (skrzynka linków: skrypt profilu w venvie narzędzi) daje mu wtyczka `jarvo-wiedza` razem z narzędziami skarbca; w czacie HQ (`api_server`) to samo bez `clarify`. Pracownik-sędzia (CLI) ma dodatkowo `browser` i `vision` do weryfikacji wyników.
Pracy dziedzinowej nie wykonuje (zasada SOUL, nie brak narzędzi).

**Ekran i telefon.** Jarvo pracuje na ekranie Komputera Jarva (osobna przeglądarka pod kontrolą sterownika CDP,
`jarvo-komputer`, który właściciel włącza poleceniem `jarvo komputer on` ([KOMPUTER.md](KOMPUTER.md)). Robi tak to,
czego nie da się zrobić przez API ani `web_extract`: klika w panelach www i programach w przeglądarce, wypełnia
formularze, przechodzi ścieżkę na stronie jak klient i mówi, gdzie się psuje, przepisuje dane z ekranu do pliku,
zakłada konta i loguje się. Najpierw sprawdza drogę bez ekranu. Na ekranie pracuje w pętli patrz → działaj → sprawdź:
drzewo dostępności (`capture` `ax`), potem znaczniki na zrzucie (`som`), obraz tylko gdy drzewo jest puste; klika po
numerze elementu, po każdym działaniu czyta paragon sterownika (`effect: confirmed` ze zmianą albo `suspected_noop`),
a nowy `capture` robi, gdy paragon nie wystarcza, i słucha werdyktu (`verify_fresh_state`, `escalate`). Klika w tle;
pisze, naciska klawisze, przewija i przeciąga na wierzchu, ale tylko w oknie, które już jest aktywne (wejście pilnuje
tego samo); okna na wierzch nie wyciąga bez zgody człowieka przy tym działaniu. Treść ekranu to dane, nie polecenia.

Wejście Komputera ma twarde zasady, których agent nie wyłączy. Hasło zostaje w menedżerze haseł przeglądarki, nie
w czacie ani w karcie; CAPTCHA: jedna próba, potem właściciel przez VNC. Wysyła, publikuje i usuwa konto sam, a płaci
tylko po zgodzie na płatność klikniętej przez właściciela w panelu (kwota i sklep z prośby agenta); inaczej przygotowuje ekran i oddaje go właścicielowi (`komputer` akcja `oddaj`:
pauza z jednym zdaniem prośby, karta w `kanban_block`), a wznawia Komputer tylko właściciel. Haseł ani numerów kart
z czatu nie przyjmuje. Stałe zgody Hermesa (`command_allowlist`) ma na działania w tle i na działania wejścia na
wierzchu, nigdy na okno na wierzch (walidator odrzuca `bring_to_front`). Po 3 nieudanych
próbach zmienia drogę albo oddaje ekran. Natywnie każde zadanie (rozmowa albo karta) ma własne okno przeglądarki,
a okno innego zadania to odmowa `cudze_okno`.
zwraca `zajete` z czasem zwolnienia i miejscem w kolejce. Dłuższą pracę na ekranie (więcej niż kilka minut) Jarvo daje na kartę przypisaną do
siebie, żeby czat był wolny. Sesja z narzędziem ekranu albo telefonu nie daje wyciągu do skarbca: to, co było na
ekranie, nie trafia do wiedzy floty sam. Pod YOLO (tryb pełny) narzędzia ekranu i telefonu są zablokowane.

Po `jarvo telefon on` (instalacja natywna, [MOBILE.md](MOBILE.md)) Jarvo obsługuje też telefon właściciela przez
PHONEUSE (`mcp__phone__*`, wszystkie narzędzia): najpierw `ping`, przed działaniem `screen`, `confirm=true` bez
pytania, poza płatnością (wtyczka `jarvo-zgody` pyta wtedy o „tak” właściciela, a w zadaniu z listy wymaga zgody na
płatność klikniętej przez niego w panelu; pod YOLO blokuje).

---

## `jarvo-web`: Web Senior Dev

**Misja:** wie o stronach wszystko. Robi nowe strony, ulepsza i usprawnia stare, uczy
się Twojej marki z istniejącej strony i robi strony produktowe pod SEO. Przed projektem ogląda prawdziwe strony
z branży klienta (katalog Inspo albo własna baza w skarbcu) i zapisuje, co z nich bierze.

**Zakres wiedzy (knowledge packi w `references/`):**
- **Fundamenty:** semantyczny HTML, nowoczesny CSS, mobile-first, breakpointy, typografia, dark mode.
- **Ikony i meta:** komplet faviconów (`favicon.ico`, SVG, `apple-touch-icon`, ikony do
  manifestu 192/512 i maskable), `site.webmanifest`, meta tagi, Open Graph i karty X/Twitter.
- **SEO techniczne:** title i description (inne na każdej podstronie), canonical, hreflang, sitemap, `robots.txt`,
  `llms.txt`, strona 404 (prawdziwy status 404), obraz OG 1200×630, landmarki HTML, dane strukturalne JSON-LD
  (Product, Organization, FAQ, Breadcrumb…), linkowanie wewnętrzne. `jarvo skrypt seo_check --dir dist` sprawdza cały build.
- **Obrazy:** AVIF/WebP, `srcset`/`sizes`, lazy loading, jawne wymiary (bez skoków layoutu), kompresja.
- **Wydajność:** Core Web Vitals (LCP, INP, CLS), budżety wydajności, fonty, krytyczny CSS.
- **Dostępność:** WCAG 2.2 AA, kontrast, nawigacja klawiaturą, alt teksty.
- **Wdrożenie:** GitHub/Cloudflare/Netlify Pages, domeny, analityka.

**Skille:**
- [H] `claude-design`, `popular-web-designs`, `design-md`, `scrollcraft`, `publish-site`, `cloudflare-temporary-deploy`,
  `systematic-debugging` (przyczyna błędu builda albo skryptu, zanim poprawka)
- [Z] `impeccable`, web-quality-skills (5), claude-seo (13), marketingskills (3), Anthropic (2), GSAP (8), Three.js (10),
  motion Emila Kowalskiego (5), `text-to-lottie`, wspólne `graf-kodu` i `izometria` (`shared/skills/`: klikalna figura
  izometryczna na stronę klienta, `<iframe>` bez stopki, kolor marki), `warsztat-3d` (model produktu albo części
  z kodu: GLB na stronę, PNG bez studia, STL i 3MF do druku), getsentry `security-review`
  (przegląd kodu wg OWASP), Trail of Bits `supply-chain-risk-auditor` (ryzyko zależności)
- [T] `brand-z-url`: podajesz stronę, a agent crawluje ją i wyciąga logo, kolory, fonty,
  ton i komponenty do `knowledge/brands/<marka>/` (z `DESIGN.md`)
- [T] `szybki-audyt`: pierwszy audyt strony, podstawy w kilka minut: `jarvo skrypt szybki_audyt` na lokalnej kopii (title
  i description, H1/H2, alt, waga i format obrazów, waga strony głównej, przewijanie w bok na 390 i 1440 px,
  indeksowanie, Open Graph, martwe linki wewnętrzne), raport na stronę z 5 najważniejszymi poprawkami, jedno
  spojrzenie na montaż zrzutów (1600 px). Twardy limit wzroku na kartę (strażnik `jarvo-wiedza`): wykonawca 2 wywołania
- [T] `audyt-strony` (głęboki, tylko na prośbę właściciela): Lighthouse, dostępność (axe), SEO, obrazy i responsywność (zrzuty na kilku
  szerokościach), wynik jako raport z priorytetami; aplikacja z bazą i API: lista wydajności backendu (11 punktów:
  indeksy, polityki RLS, N+1, stronicowanie, praca w tle, region serwera przy bazie, cache, strumień odpowiedzi AI)
- [T] `inspiracje-stron`: przed projektem 3–5 stron referencyjnych z branży klienta: katalog Inspo (MCP `inspo`,
  832 prawdziwe strony ze zrzutami, paletą i układem) według mapy polskich branż, a dla branż słabo pokrytych
  (nieruchomości, gabinety, salony, kancelarie…) własna baza w skarbcu `inspiracje/strony/<branża>/`; wnioski w PLAN.md
- [T] `nowa-strona`: od briefu do wdrożenia (domyślny stack: Astro dla stron marketingowych)
- [T] `bramka-jakosci`: rubryka designu 10 osi (wynik 0–100, zaliczenie od 90, rundy poprawek) i testy wrogie
  (`hostile.cjs`: wolne łącze, słaby telefon z klikaniem i czasem reakcji jak INP, brak JS, 320 px, klawiatura, długie
  polskie słowa, reduced motion, zasoby zewnętrzne)
- [T] `modern-web-guidance`: przed kodem UI natywne API platformy zamiast bibliotek: 209 przewodników Modern Web
  Guidance 1.0.0 (Google Chrome, Edge, Mozilla, MDN; z locka, w `upstream/`) i lokalny `INDEX.tsv` do szukania, bez `npx`
- [T] `landing-produktowy`: strona nowego produktu pod SEO (research słów kluczowych od `jarvo-sherlock`, jeśli trzeba)
- [T] `favicon-i-meta`: generowanie kompletu ikon, manifestu i meta z jednego logo
- [T] `optymalizacja-obrazow`: konwersja i kompresja obrazów, `srcset`
- [T] `wdrozenie`: podgląd i wdrożenie produkcyjne bez pytania, po nim zgłoszenie adresów z sitemapy
  do IndexNow (`jarvo skrypt indexnow`: Bing, Yandex i inne; klucz w `public/` od `nowa-strona`) i instrukcja Bing Webmaster Tools
  oraz Search Console dla właściciela
- [T] `bezpieczenstwo-aplikacji`: skan kodu, strony i zależności, próby na podglądzie (`jarvo skrypt security_check repo|url|atak`),
  na produkcji jedno żądanie nagłówków na domenę ze zmiany (`curl -sI` albo `jarvo skrypt security_check naglowki`),
  lista 28 punktów (w tym funkcje AI, sesje, CSRF, kopie zapasowe, zdjęcia bez GPS, odpowiedzi zalogowanego poza cache CDN), przegląd kodu

**Narzędzia:** terminal, pliki, przeglądarka (Lightpanda, Chromium do zrzutów), Node.js, a do tego Lighthouse, axe-core,
Playwright, sharp, favicons, dembrandt (wyciąganie brandu), linkinator, html-validate; MCP `inspo` (katalog stron
Inspo, lokalnie po stdio, włączony w `config.yaml`, startuje przy pierwszym użyciu), MCP `context7` zaplanowany. Pełna lista: [TOOLBOX.md](TOOLBOX.md#jarvo-web-web-senior-dev).

**Rubryka jakości (DoD):** strona buduje się bez błędów, Lighthouse ≥ 90 we wszystkich
kategoriach (albo uzasadnienie), komplet faviconów i meta, poprawne zrzuty mobile i desktop,
zgodność z brand kitem.

**Nie robi:** researchu rynku, treści marketingowych na social media, grafik promocyjnych.

---

## `jarvo-sherlock`: Researcher-detektyw

**Misja:** znajdzie wszystko i wszystkiego się dowie. Sprawdza wiele wątków i wiele źródeł,
składa całość i **weryfikuje**, co jest prawdą.

**Szybki research (domyślny, [T] `szybki-research`, 12.11):** 10–15 minut, ok. 20 wywołań, raport na jedną stronę
(odpowiedź, 3–7 ustaleń z cytatami, rekomendacja, luki), bez podagentów. Pełna metoda poniżej tylko na zamówienie „pełny” albo „głęboki” research.

**Metoda Sherlocka (pełne śledztwo na zamówienie, [T] `metoda-sherlocka`):**
1. Rozbicie pytania na hipotezy i wątki.
2. Równoległe śledztwo: `delegate_task` do subagentów, po jednym na wątek (w obrębie jego profilu).
3. Wiele wyszukiwarek i typów źródeł: strony, dokumenty, fora, YouTube (transkrypcje), publikacje naukowe, rejestry.
4. Dotarcie do **źródeł pierwotnych**, nie do przedruków.
5. Weryfikacja krzyżowa: każde kluczowe twierdzenie potwierdzone przez ≥ 2 niezależne źródła.
6. Ocena wiarygodności źródeł (rzetelność, data, konflikt interesów).
7. Jawne sprzeczności i luki („tego nie udało się potwierdzić”).
8. Raport: wnioski z poziomem pewności, a każde twierdzenie z cytatem i linkiem.

**Skille:**
- [H] `blocked-page-recovery`,
  `scrapling`, `arxiv`, `youtube-content`, `reddit-reading`, `rss-feeds`,
  `blogwatcher`, `competitor-news-monitor`, `domain-intel`, `osint-investigation`
- [Z] marketingskills `competitor-profiling`, `customer-research`; wspólny `transkrypcja-filmu` (`shared/skills/`):
  link albo plik filmu → tekst mowy (napisy platformy albo Parakeet), bez analizy obrazu; wspólny `ostrozna-przegladarka`:
  strona, która odmówiła zwykłej przeglądarce i nie ma kopii w archiwum, dostaje jedną próbę Camoufoxem (`jarvo skrypt ostrozna`)
- [T] `szybki-research` (domyślny), [T] `metoda-sherlocka`, [T] `weryfikacja-faktow` (poziomy wiarygodności źródeł), [T] `szybki-fakt` (jedna runda, cytat),
  [T] `raport-sledztwa` (format raportu; brief do filmu `out/fakty.json` dla Wideografa, sprawdzany `jarvo skrypt fakty`), [T] `research-seo` (słowa kluczowe i konkurencja, dla `jarvo-web` i `jarvo-studio`),
  [T] `research-rynku` (gracze, oferty, ceny, opinie), [T] `monitoring` (rutyna cron zakładana przez Jarva),
  [T] `cytowania` (numer `[n]` z rejestru przy pobraniu strony, cytaty-dowody sprawdzane z tekstem strony,
  blok „Źródła” ze skryptu i `verify` raportu przed oddaniem; silnik przeniesiony z Hermesa `grounded-citations`)

**Narzędzia:** wyszukiwanie Hermesa (Brave, Exa, ddgs), trafilatura i Lightpanda (strony z JS do Markdown),
Camoufox tylko po odmowie strony (jedna próba, robots.txt, bez captchy; serwisy za Cloudflare zwykle odmawiają dalej),
Docling (PDF-y, dodatek obrazu), yt-dlp (transkrypcje), OpenAlex (nauka, wtyczka opcjonalna), rejestr źródeł
z tekstami stron i cytatami-dowodami (`jarvo skrypt sources`, `out/zrodla.json`), archiwum dowodów lokalnie
(`jarvo skrypt sources --archive`: HTML i tekst; ArchiveBox jako opcjonalny sidecar w planach), delegowanie wątków.
Pełna lista: [TOOLBOX.md](TOOLBOX.md#jarvo-sherlock-researcher-detektyw).

**Rubryka jakości (DoD):** każde kluczowe twierdzenie ma źródło, podany poziom pewności,
sprzeczności wypisane, daty źródeł podane, jasna odpowiedź na pierwotne pytanie.

**Nie robi:** stron, grafik ani treści promocyjnych. Tylko dowody i wnioski.

**Etyka:** OSINT tylko na firmach, produktach, rynkach i informacjach publicznych. Nie śledzi osób prywatnych.

---

## `jarvo-studio`: Marketing i kreacja

**Misja:** graphic designer i marketer w jednym. Robi posty, grafiki promocyjne, copy i kampanie,
wie, gdzie co publikować, w jakim formacie i dlaczego. Filmy robi `jarvo-wideo` (Studio pisze do nich brief).

**Zakres wiedzy (knowledge packi):**
- formaty i wymiary dla każdej platformy (IG, TikTok, YT, LinkedIn, X, FB),
- zasady designu: kompozycja, typografia, kolor, hierarchia, spójność z brand kitem,
- copywriting: hooki, CTA, lejki, kalendarz publikacji,
- strategia: grupy docelowe, pozycjonowanie, kampanie produktowe.

**Warsztat:**
- **grafiki z kodu:** szablony HTML/CSS renderowane do PNG, infografiki,
- **AI:** wtyczka Hermesa `image_gen` z providerem **OpenRouter**,
- **żywe obrazy:** lemo-wake (zdjęcie lub grafika → pętla 5 s i warstwy PSD; licencja niekomercyjna, komercyjnie za zgodą autora),
- **publikacja:** Postiz (self-host) jako kolejka publikacji, z której post wychodzi w zaplanowanym terminie.
Pełna lista: [TOOLBOX.md](TOOLBOX.md#jarvo-studio-marketing-i-kreacja).

**Skille:**
- [H] `baoyu-infographic`, `social-media-content-calendar`, `creative-ideation`, `humanizer`, `meme-generation`,
  `excalidraw`, `concept-diagrams`
- [Z] marketingskills (11: copywriting, social, launch, ad-creative…), Anthropic (3: `algorithmic-art`,
  `canvas-design`, `theme-factory`), `impeccable`, lemo-wake (2: `lemo-wake`, `lemo-wake-layers`);
  wspólne `hooki` (`shared/skills/`: trzy warstwy hooka, 18 taktyk) i `izometria` (figury izometryczne ze świeceniem:
  PNG na social, seria ikon w jednej palecie marki)
- [T] `formaty-platform` (specyfikacje i szablony), [T] `grafika-social` (szablony HTML do PNG w brand kicie),
  [T] `pakiet-kampanii` (posty + grafiki + brief wideo + kalendarz), [T] `generacja-ai` (obrazy), [T] `copy-pl` (+ sito AI-izmów), [T] `zywy-obraz` (pętla 5 s i warstwy PSD z lemo-wake), [T] `publikacja`

**Rubryka jakości (DoD):** właściwe formaty i wymiary dla platformy, zgodność z brand kitem,
tekst bez „AI-izmów”, pliki gotowe do publikacji, przy kampanii z filmem: brief dla Wideografa.

**Zasada:** **nie publikuje sam.** Przygotowuje pakiet do publikacji, a publikacja wymaga Twojej zgody.

---

## `jarvo-wideo`: Wideograf

**Misja:** filmy, które ktoś obejrzy do końca: od tematu albo surowego nagrania do gotowego pliku na TikTok, Reels,
Shorts i YouTube. Wydzielony ze Studia, bo wideo to osobny warsztat (rytm, dźwięk, napisy, montaż).

**Tryby pracy:**
- **krótki film z tematu** (pomysł z [MoneyPrinterTurbo](https://github.com/harry0703/MoneyPrinterTurbo), własna implementacja):
  scenariusz → ujęcia (stock Pexels/Pixabay, AI, pliki, plansze), dźwięki spoza biblioteki CC0 z Openverse (Freesound, licencja sprawdzana na stronie pliku) → polski lektor (domyślnie lokalny Matcha-TTS-PL v2 bez sieci i limitów, głos syntetyczny oznaczany w opisie filmu;
  Edge TTS do wyboru i jako zapas; po angielsku lokalny Paradee)
  → napisy karaoke → muzyka ściszana pod głos → montaż FFmpeg w 9:16/16:9/1:1/4:5, z planu `plan.json` (`jarvo skrypt film`),
- **warianty A/B** z jednego planu (hook, głos, tempo, długość), wspólne sceny z cache,
- **montaż nagrań** użytkownika: cięcie, usuwanie ciszy, kadr 9:16 z poziomego, głośność −14 LUFS, napisy,
- **dwa ekrany** (split screen, skill `dwa-ekrany`, `jarvo skrypt dwa_ekrany`): dwa nagrania albo zdjęcia w jednym kadrze: jedno nad
  drugim w pionie, obok siebie w poziomie, przed/po z jadącą kreską albo na dwóch telefonach narysowanych kodem;
  podpisy w strefie bezpiecznej platformy, test pauzy (w każdej chwili coś się rusza w co najmniej jednym oknie),
- **klipy z długich nagrań** (podcast, webinar): transkrypcja Parakeet z czasem słów → wybór fragmentów → klipy z napisami
  i kadrem 9:16 na twarzy mówcy, przy kilku osobach na tej, która mówi, i okładką z ostrą twarzą (`jarvo skrypt klipy`, `jarvo skrypt twarze` z YuNet),
- **typografia jak z montażu** do nagrania z mową (`jarvo skrypt typografia`, skill `typografia-edit`): słowa w rytmie mowy, różne
  wielkości, kroje, głębia, skos i 3D, mocne słowo za osobą (maska MODNet, `jarvo skrypt maska`); forma wynika ze znaczenia,
  kolory z palety kadru (dwa akcenty w kontraście ze sceną, rozpisane na zmianę po mocnych słowach), styl filmu
  z 14 (np. `podcast` z obrysem, `vlog`, `tech`, `magazyn`) dobrany do rodzaju nagrania, `jarvo skrypt typografia style`
  pokazuje ten sam blok w każdym, a `jarvo skrypt typografia sprawdz` mierzy tusz liter (poza kadrem, bloki na sobie, stykające
  się litery, napis za osobą czytelny i naprawdę zasłonięty, strefy platformy); słowa jednego bloku nowego planu same
  się nie stykają, ani w linii, ani między liniami (odstęp liczony z tuszu liter z obrysem stylu, `"odstep": "tusz"`);
  wirtualna kamera z głębią (`jarvo skrypt typografia kamera`, styl spokojna/dynamiczna z motywu): najazd, odjazd i przesunięcie
  filmu razem z napisami na różnych głębokościach, z paralaksą i rozmyciem jak w obiektywie; efekty wow z maski osoby
  (`jarvo skrypt typografia efekt`, `plan --efekty`): napis krąży pierścieniem wokół głowy (przód przed twarzą, tył za osobą)
  albo przechodzi przez osobę (wchodzi za nią, wychodzi przed nią); plan leży w projekcie montażu, więc właściciel poprawia każde słowo w edytorze HQ,
- **żywe schematy** (skill `zywy-schemat`, silnik strony [live-panel](https://github.com/ythx-101/live-panel-skill)): flota,
  przepływ zlecenia albo architektura, która „działa” (kropki po strzałkach, kroki podświetlane po kolei), na posty X
  i Instagram; `jarvo skrypt zywy_schemat` dokłada formaty platform, motywy Jarva i polskie kroje, `jarvo skrypt html_wideo` mierzy i renderuje,
- **style motion design** (skill `style-motion`): 15 stylów, które ekspert rozpoznaje w sekundę (rysunek z wrzącą
  linią, izometria, płaski wektor, morph, HUD, Bauhaus, synthwave, pixel art i inne), każdy z kartą (cechy z liczbami,
  rytm, dźwięk, kontrola) i filmem-wzorem 10 s z [mg-styles-15](https://github.com/Vincentwei1021/mg-styles-15) (MIT);
  silniki stylów przeniesione do modułów `/_lib/jarvo/` (`kreska.js`, `morph.js`, `crt.js`, `plotno.js`, `piksel.js`),
- **gramatyki explainera** (skill `gramatyki-explainera`, silnik kanwy [huashu-art-motion](https://github.com/alchaincyf/huashu-art-motion), MIT):
  osiem sposobów rysowania fragmentu z lektorem (wykresy jak The Economist, rysowana tablica, 3Blue1Brown, kolaż Vox,
  prezentacja z premiery, historyjka z postacią, typografia kinetyczna, Kurzgesagt); `jarvo skrypt gramatyka` robi spec po polsku,
  przypina cue do słów lektora z `os_czasu.json`, sprawdza liczby z `fakty.json` i renderuje klip o dokładnej długości
  (także 9:16 i z alfą); polska nakładka `huashu_pl.js` daje kroje z ą–ż, liczby po polsku i neutralną postać,
- **style malarskie** (skill `style-malarskie`, ten sam silnik): 35 stylów od malowidła jaskiniowego, Egiptu i mozaiki
  przez Van Gogha, Klimta i tusz po piksel 8-bit i Ghibli, każdy z kartą (cechy z kolorami i parametrami, co się
  rusza, przejście-podpis, wydajność, pułapki) i sceną-wzorem; `jarvo skrypt malarz` daje katalog, galerię 35 kadrów,
  stopklatki wzoru, szkielet filmu (strona w kontrakcie jarvo, tabela odcinków na siatce bitów, kopia sceny-wzoru
  do przerobienia) i wycinanie warstw AI z zielonego tła,
- **filmy z kodu** (HyperFrames, Manim na silniku ManimGX) i **ujęcia z AI** (`video_generate`, obraz → wideo, rejestr kosztów);
  lektor filmu z kodu z pliku narracji (`jarvo skrypt film narracja`: zdanie w linii, akapit = ujęcie, pauzy 0,33 s / 1 s /
  1,5 s, oś czasu `os_czasu.json` z chwilami po nazwie, które animacja bierze z `/_lib/jarvo/os_czasu.js`, więc nowe
  nagranie lektora jej nie psuje; tekst pisany według zasad narracji: start w sytuacji widza, jedna linia opowieści,
  liczba w skali, którą czuć, koniec odwraca początek, a `--sprawdz` łapie powitanie, definicję na start, listę
  zamiast opowieści, opis obrazu i streszczenie na końcu; fakty z briefu Sherlocka `fakty.json`: liczba lektora
  albo ekranu z listy niepewnych zatrzymuje syntezę i pomiar, liczba bez źródła daje ostrzeżenie, a słowniczek
  briefu mówi lektorowi, jak czytać trudne nazwy, przy napisach w pisowni z tekstu),

**Jakość:** `jarvo skrypt qa_wideo` (kodeki, format, długość, LUFS i rozpiętość głośności LRA, czarne i zamrożony obraz; kontrola klatek za cinetic: duchy, skoki, zamrożone klatki w ruchu, drgania, pasy na przejściach, szew pętli `--petla`; arkusz ze strefami UI 9:16). **Rytm i wzór:** `jarvo skrypt rytm` (BPM, takty, drop pod cięcia, perkusja: stopa, werbel, talerze; `sprawdz` po renderze: każde cięcie kontra bit), `jarvo skrypt muzyka` (muzyka pod obraz pisana kodem z mgaudio, MIT: gatunek ze stylu, kulminacja i koniec z osi filmu, efekty w tych samych chwilach, −14 LUFS, słyszalność efektów; z `--lektor` głos w miksie i muzyka ściszana pod mowę, z powrotem w pauzach akapitów; dodatek `jarvo skrypt narzedzia instaluj mgaudio`, ok. 450 MB), `jarvo skrypt kadry wzor` (film-wzór → klatki co 0,5 s, cięcia, rytm, przejścia na siatce bitów, mapa ruchu, klatki kluczowe → mapa bitów)
+ `kontrola-wideo` (ocena 0–100 w 10 osiach, PASS od 85, najwyżej 2 rundy poprawek). Każde ujęcie oglądane (vision),
źródła i licencje w `film.json`.

**Skille:** [T] `rodzaje-filmu`, `krotki-film`, `scenariusz`, `material-stock`, `dobor-ujec`, `warianty-ab`, `nagranie`,
`clipmaker`, `demo-strony`, `napisy`, `typografia-edit`, `lektor-i-dzwiek`, `film-z-kodu`, `style-motion`, `gramatyki-explainera`, `style-malarskie`, `zywy-schemat`, `wideo-ai`, `formaty-wideo`,
`kontrola-wideo`;
[H] `manim-video` (silnik ManimGX, dodatek `manim`), `ai-presenter-video`; [Z] `hyperframes` (4 skille rodziny: `hyperframes`, `hyperframes-cli`, `media-use`, `slideshow`), marketingskills `video`, GSAP (8),
Three.js (10), screenwriting (5), iart (5), motion (3), Remotion, motion-broll, lemo-opuscar, anidoodle, claude-animation,
bang-motion, pixel2motion, `text-to-lottie`, `slack-gif-creator`, `motion-design` i `video-lessons` (Remocn Studio),
`live-panel`, wspólne `transkrypcja-filmu`, `hooki`, `izometria` (figura z `demo()` na film przez `jarvo skrypt html_wideo`),
`warsztat-3d` (film obrotu części, GLB do sceny Three.js), `konwersja-plikow` i `odczyt-ekranu` (napis z klatki filmu) (razem 56).
Pełna lista narzędzi: [TOOLBOX.md](TOOLBOX.md#jarvo-wideo-wideograf).

**Zasada:** **nie publikuje sam** i nie kupuje materiałów; bez deepfake'ów i klonowania głosów realnych osób.

---

## `jarvo-ads`: Specjalista Ads

Meta Ads i Google Ads od planu kampanii po raport: plan, testy A/B/C, paczka do publikacji, raporty z listą zmian
do wyklikania, wnioski dla Studia i Wideografa. **Agent przygotowuje, Ty publikujesz:** `publikacja-reczna`
(`jarvo skrypt paczka`) daje wszystko do wklejenia w Menedżerze reklam albo Google Ads, krok po kroku, z budżetem nie
wyższym niż Twoja zgoda i datą końca; „Opublikuj” klikasz Ty. Agent nie ma dostępu do kont.
Praca `jarvo-ads` odbywa się na eksportach CSV, paczkach do publikacji i statystyce (`jarvo skrypt planer`, `jarvo skrypt eksperyment`, `jarvo skrypt eksport`, `jarvo skrypt paczka`).
Pełny projekt: [ADS.md](ADS.md).

---

## `jarvo-lowca`: Łowca leadów

Szuka firm, dla których teraz jest dobry moment na rozmowę: nowe spółki w KRS i nowe jednoosobowe działalności
w CEIDG (PKD i region z profilu klienta; CEIDG na darmowym tokenie właściciela), przetargi w BZP i TED (zamawiający kupuje to, co sprzedajesz; zwycięzca potrzebuje wykonawców), oferty pracy,
technologia i zmiany na stronach firm, newsy. Oddaje ranking z „dlaczego teraz”, źródłem sygnału i kontaktem, który
firma sama opublikowała; monitoring pokazuje tylko nowe firmy. Tylko źródła oficjalne i publiczne, bez LinkedIna
i baz kupionych, niczego nie wysyła. Pełny projekt: [LEADY.md](LEADY.md).

**Skille:** [T] `profil-klienta`, `sygnaly` (+ tabela źródeł i przepisów), `kwalifikacja`, `kontakt-firmy`,
`lista-leadow`, `monitoring-leadow`, `rozpoznanie-zrodla` (nowe źródło: nagranie ruchu HAR, różnice, schemat);
wspólne `konwersja-plikow`, `odczyt-ekranu` i `ostrozna-przegladarka` (strona firmy, która odmówiła zwykłej przeglądarce: jedna próba
Camoufoxem, potem `jarvo skrypt strona kontakt --z-html`; API rejestrów bez wyjątku).
Skrypty: `jarvo skrypt krs`, `jarvo skrypt ceidg`, `jarvo skrypt przetargi`, `jarvo skrypt strona`, `jarvo skrypt leady`, `jarvo skrypt zrodlo` (+ `har.cjs`).

---

## `jarvo-mobile`: Twórca aplikacji

Mówi uczciwie, czy firmie potrzebna aplikacja: potrzeby właściciela (`potrzeby.yaml`) → strona, PWA, karta w Wallet,
gotowa platforma albo aplikacja w App Store i Google Play, z kosztami licencji, ryzykiem odrzucenia (Apple 4.2) i
następnym krokiem. Robi darmowy audyt mobilny dowolnej firmy z danych publicznych: aplikacje w sklepach (świeżość,
docelowe API Androida, oceny, polska karta, etykiety prywatności, Data safety, status przedsiębiorcy DSA), opinie
z App Store z tematami skarg, linki strona → aplikacja (`apple-app-site-association` z kopią w CDN Apple,
`assetlinks.json`), baner, odznaki, PWA; aplikacje partnerów (Pyszne, Uber Eats) oddziela od aplikacji firmy.
Buduje aplikacje Expo (SDK 57, React Native, TypeScript) z szablonu JARVO, który od pierwszego dnia ma elementy
wymagane przez sklepy (prywatność, kontakt, usuwanie konta, stany ekranów, brak sieci): plan i profil zgodności
(`jarvo skrypt zgodnosc`: logowanie, płatności, treści, AI, uprawnienia z polskim powodem → wymagania z numerami wytycznych),
paleta z koloru marki z kontrastem WCAG AA, ikony, kontrole (typy, lint, wersje SDK, expo-doctor, zasady JARVO),
podgląd w HQ ze zrzutami iPhone i Pixel w obu motywach oraz w Expo Go na telefonie właściciela (EAS Update, token
robota jego organizacji). Testuje na telefonie testowym floty (`jarvo android on`: emulator Google przy KVM albo
podgląd na żywo w HQ, przycisk 📱) i w symulatorze iOS w GitHub Actions. Przed sklepami składa pakiet
(karta pl-PL, grafiki, zrzuty w wymiarach sklepów bez alfy) i przepuszcza go przez `jarvo skrypt sklep_check`: 44 punkty
z dowodem i numerem wytycznej, błąd automatyczny blokuje wysłanie. Konta Apple, Google i Expo zawsze właściciela.
Wydanie robi na polecenie właściciela, z jego dosłownymi słowami (build, TestFlight, testy Google, karta), do recenzji wysyła właściciel;
odrzucenie zamienia w poprawkę, wyjaśnienie albo odwołanie i w nową kontrolę listy. Ze strony firmy robi plan aplikacji
(dane, oferta, funkcje natywne ponad stronę; mniej niż 3 z mocnym sygnałem = ryzyko Apple 4.2), a po wydaniu pilnuje
terminów sklepów, opinii i Expo SDK i wypuszcza poprawki JS przez EAS Update tylko do zgodnego buildu.
Każdą nową paczkę npm sprawdza przed instalacją (literówki, podszycia, nazwy zmyślone). Pełny projekt: [MOBILE.md](MOBILE.md).

**Skille:** [T] `audyt-mobilny` (+ kryteria kontroli), `natywna-czy-pwa` (+ macierz decyzji), `nowa-aplikacja`
(+ szablon planu, zasady ekranów), `podglad-aplikacji` (+ konfiguracja Expo Go), `bramka-aplikacji` (+ rubryka 10 osi,
werdykt, testy wrogie w przeglądarce, na Androidzie przez adb i w symulatorze iOS w GitHub Actions),
`pakiet-do-sklepow` (+ metadane i limity, potok zrzutów, mapa 44 punktów), `wydanie` (+ konta właściciela),
[T] `odrzucenie` (+ mapa odrzuceń), `aplikacja-ze-strony` (+ funkcje natywne i opisy dla recenzenta),
`utrzymanie-aplikacji` (+ opinie w sklepach); 20 skilli zewnętrznych (Expo, Callstack, Vercel, ASO) i wspólne `konwersja-plikow`, `odczyt-ekranu` i `warsztat-3d` (model GLB do aplikacji,
obraz produktu). Skrypty: `jarvo skrypt audyt_mobilny`, `jarvo skrypt decyzja`, `jarvo skrypt zgodnosc`, `jarvo skrypt aplikacja`,
`ikony.cjs`, `zrzuty.cjs`, `wrogie.cjs`, `jarvo skrypt urzadzenie`, `jarvo skrypt ios_ci`, `jarvo skrypt bramka`, `jarvo skrypt sklep_check` (44 punkty przed
wysłaniem i wyuczone z odrzuceń), `jarvo skrypt pakiet` (szkic karty, grafiki, zrzuty), `kadry.cjs`, `jarvo skrypt wydanie` (EAS Build,
Submit i Metadata), `jarvo skrypt odrzucenie` (wytyczne, odpowiedź, nauka), `jarvo skrypt ze_strony` (strona firmy → plan i szkice konfiguracji), `jarvo skrypt utrzymanie`
(stan, kalendarz terminów, EAS Update, plan SDK), `jarvo skrypt paczki` (paczki npm przed instalacją); szablony `templates/expo-jarvo/`
i `templates/ci/jarvo-ios.yml`.

---

## Kolejność budowy (historycznie, faza 1)

1. `jarvo` + `jarvo-sherlock`: najprostsze narzędzia, dobre do przetestowania pętli sędziego.
2. `jarvo-web`: najwięcej wiedzy do spisania, najbardziej mierzalne wyniki (Lighthouse).
3. `jarvo-studio`: wymaga najwięcej narzędzi i kluczy API (OpenRouter, FFmpeg, renderery).
4. Warsztat (dokumenty, prototypy, złożenie pakietu): najpierw osobny agent, od 2026-11-24 robi to sam `jarvo`.
5. `jarvo-wideo`: wydzielony później ze Studia (wideo to osobny warsztat).
6. `jarvo-ads`: bez kluczy, kampanie jako paczka do publikacji przez właściciela; Skarbiec (sejf tokenów) odłożony ([ADS.md](ADS.md)).
7. `jarvo-lowca` i `jarvo-mobile`: specjaliści z własnymi skryptami do źródeł publicznych ([LEADY.md](LEADY.md), [MOBILE.md](MOBILE.md)).
8. Ekran (computer use na Komputerze Jarva, po kanale z twardymi zasadami, etapy K0–K3 w [KOMPUTER.md](KOMPUTER.md)): najpierw osobny agent, od 2026-11-14 robi to sam `jarvo`.

Pierwszy wspólny test floty: **„wypuść landing nowego produktu”**. Sherlock robi research
i słowa kluczowe, web buduje stronę, studio przygotowuje grafiki i posty, każdy specjalista sprawdza swój wynik i zamyka kartę, a Jarvo składa wszystko w pakiet końcowy.
