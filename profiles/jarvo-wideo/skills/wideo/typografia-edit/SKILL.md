---
name: typografia-edit
description: "Typografia z montażu do mowy: za osobą, kamera, efekty wow."
version: 1.5.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, typography, kinetic-typography, captions, edit, talking-head]
    related_skills: [napisy, nagranie, clipmaker, formaty-wideo, kontrola-wideo]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-10-11"
---

# Typografia jak z montażu

Osoba mówi do kamery, a słowa pojawiają się w rytmie mowy: różne wielkości, kroje, głębia (bliżej, dalej, za osobą),
skos, perspektywa 3D. Ekran żyje, ale **każda zmiana formy ma powód w treści**. Zmiana bez powodu to szum, nie styl.
Plan (`typo` w `<film>.edycja.json`) rysuje ten sam renderer w edytorze HQ, w eksporcie i w moim renderze, więc
właściciel poprawia na osi każde słowo i blok (pas „Typografia”).

## Kiedy użyć
- Nagranie osoby mówiącej (talking head, rolka z `clipmaker`, wywiad w pionie), prośba o „napisy jak u montażysty”,
  „dynamiczne”, „kinetyczne”, „jak w tym przykładzie”, albo prośba z edytora HQ („Ułóż typografię słowo po słowie”,
  „Policz sylwetkę osoby dla bloku…”).
- Nie: film z lektorem i stockiem (tam karaoke z `napisy`), film z samego tekstu bez osoby (`rodzaje-filmu` → typografia).

## Kroki
1. **Plan** (0 tokenów, reżyser z reguł): `jarvo skrypt typografia plan <film> --motyw <styl>
   [--akcent <kolor marki>] [--tempo spokojne|normalne|ostre]`; styl z tabeli „Styl filmu”, kamera ze stylu (sekcja
   „Kamera i głębia”; `--efekty` = 1–2 efekty wow, sekcja „Efekty wow”). Projekt powstaje sam z filmu, a zwykłe napisy znikają
   (zostają z `--zostaw-napisy`). Kolory dobiera sam z kadru (sekcja „Kolor”). **Gdy plan już jest, nie układam go
   od nowa:** mógł go poprawić właściciel. `--nowy` tylko na jego wyraźną prośbę; same kolory zmienia
   `jarvo skrypt typografia paleta <film>` (układ i poprawki zostają).
2. **Czytam** `jarvo skrypt typografia pokaz <film>`: każdy blok z czasem, układem i słowami `numer:[waga]tekst`. Numery i `id`
   bloków czytam za każdym razem od nowa (cięcie w HQ robi nowe bloki, np. `b04b`).
3. **Reżyseruję znaczeniem** (tabela niżej): `zmiany.json` → `jarvo skrypt typografia popraw <film> zmiany.json`. Poprawiam tylko
   bloki, które tego potrzebują; poprawek właściciela nie cofam.
4. **Sprawdzam miarą:** `jarvo skrypt typografia sprawdz <film> --arkusz` (kadr pionowy: `--strefa` platformy, domyślnie
   TikTok). Mierzy tusz liter tym samym rendererem: napis poza kadrem, bloki na sobie, słowa stykające się literami,
   napis za osobą nieczytelny albo niczym niezasłonięty, a z kamerą blok wypchnięty z kadru ruchem kamery
   (`poza-kadrem-kamera`: słabsza siła, blok bliżej środka, większe `z` albo ruch `brak`) i słowo rozmyte głębią
   ostrości ponad czytelność (`rozmyte`: mniejsza przysłona, ostrość na napisie, `z` bliżej ostrości), a przy efektach
   pierścień za szybki albo nieczytelny, przejście za szybkie i efekt bez sylwetek (błędy, kod 1), blok pod
   interfejsem platformy, za małe słowo, uderzenie poza ostrością i efekt obok osoby (uwagi). Każdy błąd poprawiam (`popraw`) i sprawdzam znowu; uwagę poprawiam albo uzasadniam w odpowiedzi.
   Słowa jednego bloku same się nie stykają: nowy plan ma `"odstep": "tusz"`, więc renderer rozsuwa słowa w linii
   i linie, gdy tusz liter z obrysem stylu (ogonki, kreski nad Ż, Ś, Ć, pochylony krój, obrys, cień 3D) wszedłby
   w sąsiednie słowo. Najmniejszy odstęp to 12% mniejszego słowa. Starych planów nie poprawiam
   (bez tego pola rysują się jak dawniej); poprawiam je tylko na prośbę właściciela.
5. **Oglądam:** `jarvo skrypt typografia arkusz <film> -o out/wideo/typografia.jpg` → `vision_analyze` (lista „Kontrola”).
   Najwyżej dwie rundy poprawek. Gdy styl nie jest oczywisty albo właściciel pyta o inne: `jarvo skrypt typografia style <film>`
   (ten sam blok filmu w każdym stylu, linia MEDIA:) i polecam jeden albo dwa z powodem.
6. **Render:** `jarvo skrypt projekt render <film>` → linia MEDIA:, a w odpowiedzi jedno zdanie, że
   wszystko poprawi się w edytorze HQ (pas „Typografia”).

Prośba z HQ o sylwetkę (blok ustawiony „za osobą”): `jarvo skrypt typografia sylwetki <film>` → arkusz tego miejsca → odpowiedź.
Kod 1 = model maski niedostępny (RUNBOOK); wtedy napis jest widoczny w całości i mówię to wprost.

## Znaczenie → forma
| Co mówi osoba | Forma |
|---|---|
| puenta, obietnica, liczba, nazwa produktu | waga 3 (uderzenie): największe, w kolorze z palety; jedno na blok, mniej więcej co trzeci blok |
| ważne słowo, ale nie puenta | waga 2 |
| spójniki, przyimki, zaimki | waga 0 (małe, lekki krój motywu) |
| przeczenie, które zmienia sens („nie”, „nigdy”, „bez”) | co najmniej waga 2, nigdy 0 |
| kwota, procent, liczba z jednostką | liczba i jednostka razem w jednej linii; liczebnik wolno zapisać cyfrą („pięć” → „5”), nic więcej w tekście nie zmieniam |
| wyliczenie, kroki | `kolumna` albo `schodki`, każdy element w swojej linii |
| kontrast „nie X, tylko Y” | X i Y w dwóch liniach albo blokach; Y waga 3, X waga 1–2 |
| myśl, cytat, wspomnienie, ironia | `glebia: -1` (dalej, mniejsze) i kursywa (`playfairI`) |
| zwrot do widza („ty”, „zobacz”, wezwanie) | `glebia: 1` (bliżej), układ `srodek` |
| emocja, energia, krzyk | `skos` albo `rozrzut`, wejście `pop` |
| spokojne wyjaśnienie | `kolumna` albo `srodek`, wejście `maska` albo `ciecie`, bez obrotu |
| ruch, kierunek, przestrzeń („w górę”, „daleko”, „przed nami”) | `3d` (`tilt`) albo `rot` w stronę sensu |
| krótkie mocne hasło (do 14 znaków) przy osobie | `za` (za osobą): osoba zasłania część słowa, głębia jak w kinie |

Rytm robi zmiana, nie dekoracja: ten sam układ najwyżej dwa razy z rzędu; po głośnym bloku cichszy.
Bloki krótsze niż 0,5 s łączę z sąsiednim (`polacz`), długie zdanie dzielę na pauzie (`podziel`).

## Styl filmu (motyw)
Styl to decyzja o całym filmie: kroje, styl słów i uderzenia, wejście, wyjście, skos. Wybieram go z rodzaju nagrania
i kadru, nie z gustu; jeden styl na film. Zmiana stylu (`{"motyw": "…"}` w `zmiany.json` albo karta stylu w HQ)
nie rusza układu, kolorów ani poprawek.

| Rodzaj nagrania | Styl | Wygląd |
|---|---|---|
| zwykła rolka, poradnik, nie wiadomo | `czysty` | Bricolage, pełne litery z cieniem |
| podcast, wywiad, ekspert, biznes | `podcast` | Montserrat Black WIELKIMI, gruby obrys, wejście pop |
| vlog, lifestyle, podróż, jedzenie | `vlog` | Titan One z obrysem, uderzenie 3D |
| humor, reakcja, gaming, dzieci | `komiks` | Bangers z obrysem, uderzenie 3D, większy skos |
| moda, uroda, sztuka, spokojna opowieść | `magazyn` | Instrument Serif, kursywa w małych słowach |
| premium, luksus, nieruchomości | `elegancki` | Playfair, wejście maską |
| technologia, AI, kod, SaaS | `tech` | Space Grotesk, małe słowa Mono, pisanie, uderzenie na płytce |
| startup, produkt, design | `nowoczesny` | Unbounded szeroki WIELKIMI, wejście konturem |
| retro, muzyka lat 70–90, kawiarnia | `retro` | Shrikhand i Pacifico, uderzenie 3D |
| noc, impreza, klub, ciemny kadr | `neon` | Tilt Neon, uderzenie świeci; na jasnym kadrze nie |
| historia, dramat, trailer | `kino` | Barlow kursywa WIELKIMI, smuga, uderzenie 3D |
| ulica, rap, sport, bunt | `ulica` | Anton z teksturą zdartej farby |
| motywacja, energia, sprzedaż na żywo | `energia` | Bebas i odręczny, uderzenie świeci |
| reakcje, humor, kulisy, „show” na social | `show` | Titan One, biały i kolorowy obrys, wyciągnięcie, wejście skokiem |

Na jasnym, pstrym tle (plaża, miasto w dzień) wygrywają style z obrysem (`podcast`, `vlog`, `komiks`) albo płytką
(`tech`); cienkie szeryfy (`magazyn`, `elegancki`) potrzebują spokojnego tła. Właściciel wybrał styl w HQ: nie zmieniam go.

## Kolor
Kolor bierze się z materiału, nie z motywu. Jeden kolor na wszystkie mocne słowa to błąd (uwaga właściciela).
- **Paleta z kadru** (`plan` i `paleta` liczą ją same, `pokaz` ją wypisuje): dwa akcenty w kontraście z barwami
  sceny, czyli barwy dopełniające rozszczepione. Niebieskie niebo i morze → ciemna czerwień i złoto, zieleń → róż
  i fiolet, ciepłe drewno i skóra → turkus i niebieski, czerwone wnętrze → zieleń i niebieski. Bonus ma kolor, który
  już mocno świeci w kadrze (czerwona czapka); pomarańczowe i złote słowa przy dużej ilości skóry i piasku przegrywają.
- **Wariant z tła:** na jasnym tle (niebo, ściana) ciemny wariant, na ciemnym jasny. Słowo, które nie odcina się
  od tła pod blokiem, dostaje znacznik `plyta`: płytka w swoim kolorze (napis na niej czarny albo biały z kontrastu),
  a w stylu z obrysem sam obrys.
- **Rozpisanie:** akcenty na zmianę (A, B, A, B…) po mocnych słowach: uderzenie w każdym bloku, który je ma,
  i najważniejsze słowo (waga 2) w co drugim bloku bez uderzenia. Reszta biała. Najwyżej dwa akcenty i biel,
  plus jeden kolor znaczenia, gdy treść go niesie (zielony przy zysku, czerwony przy stracie). Trzeci akcent to chaos.
- Kolor marki: `--akcent` z `@@KNOWLEDGE_DIR@@/brands/<marka>/` (kolory marki są prawem). Marka idzie pierwsza,
  drugi akcent i tak dobieram z kadru.
- Właściciel mówi, jakie kolory chce: `--paleta "#RRGGBB,#RRGGBB"` w `plan` albo `paleta`, albo `"paleta": [...]`
  w `zmiany.json`. Słowa w starych kolorach palety idą za nową, kolory ustawione ręcznie zostają.
- Czerwień nie jest domyślna: wolno ją wtedy, gdy kontrastuje z kadrem (scena chłodna: niebo, morze, zieleń) albo
  jest kolorem marki. Na scenie czerwonej, pomarańczowej i przy dużej ilości skóry nie.

## Krój, głębia, ruch
- Krój zostawiam ze stylu („Auto”). W bloku najwyżej dwa kroje, w filmie trzy (główny, lekki, kursywa).
  Odręczne (`caveat`, `pacifico`) tylko w stylach `energia` i `retro` albo jako dopisek; `grunge` tylko w `ulica`;
  `neon` tylko w `neon`; `mono` do kodu i danych.
- Obrót do ±12°, `tilt` do ±35°: dalej słowo przestaje być czytelne na telefonie.
- Czasów słów (`t`, `k`) nie ruszam bez powodu: słowo ma wejść z dźwiękiem. Na cięciu ujęcia wyjście `ciecie`.
- **Za osobą** najwyżej co szósty blok, jedna linia, do 14 znaków; głowa nie może zasłonić najważniejszych liter.
  Plan liczy sylwetkę sam; blok przestawiony w HQ dostaje ją przez `sylwetki`.

## Kamera i głębia
Plan ma wirtualną kamerę: film, osoba i napisy jadą jednym ruchem, a napisy stoją na różnych głębokościach
(paralaksa) z rozmyciem jak w obiektywie. Osoba stoi na `z` = 1; blok przed nią bliżej (mocny 0,65, zwykły 0,75,
spokojny 0,85), blok za osobą 1,3. `pokaz` wypisuje `z` i ruch każdego bloku („(styl)” = dobrany ze stylu).
- **Styl kamery** dobiera `plan` z motywu (`--kamera auto`): `dynamiczna` dla `energia`, `komiks`, `ulica`, `show`,
  `neon`, reszta `spokojna`. Zmiana na gotowym planie (układ i poprawki zostają): `jarvo skrypt typografia kamera <film>
  --styl spokojna|dynamiczna|brak|auto [--przyslona 0–1] [--ostrosc napis|osoba]`; `--bez` usuwa kamerę (film stoi).
  Wywiad, poradnik, spokojna opowieść: `spokojna`; energia, humor, sprzedaż: `dynamiczna`; właściciel nie chce ruchu,
  ujęcie z ekranu albo kadr ciasny na twarzy: `brak`.
- **Ruchy ze stylu:** blok za osobą = najazd (osoba rośnie, napis za nią zostaje w głębi); uderzenie (waga 3) = najazd
  (`dynamiczna`: szybki, od słowa uderzenia); po najeździe odjazd (`spokojna` trzyma najazd co najmniej 2,5 s);
  spokojny blok = przesunięcie w stronę bloku (`spokojna` co trzeci). Blok krótszy niż 0,6 s nie dostaje ruchu.
- **Ruch własny bloku** wygrywa ze stylem: `"kamera": {"ruch": "najazd"|"odjazd"|"przesuniecie"|"brak", "sila": 0.05–1,
  "krzywa": "plynnie"|"uderzenie", "kierunek": "lewo"|"prawo"|"gora"|"dol", "slowo": <numer słowa startu>}`.
  Najazd na puentę, która nie ma wagi 3; `brak` na bloku, który ma stać (lista, liczby do przeczytania).
- **Głębia** (`z` bloku 0,3–3, `z` słowa): mniejsze = bliżej kamery, większe przy ruchu i mocniej rozmyte, gdy ostrość
  jest gdzie indziej. Ostrość (`ostrosc: napis`) idzie za najnowszym napisem, `osoba` trzyma ją na osobie.
  `przyslona` 0 = wszystko ostre, 0,5 domyślnie, 1 = mocny bokeh; słowo do przeczytania nie może być rozmyte w papkę.
- Bez kamery (`kamera: null`, plan sprzed kamery) film stoi, a napisy rysują się jak dawniej.
- Właściciel ustawia to samo w HQ (sekcja „Kamera” w panelu typografii, „Ruch kamery” i „Głębia z” w panelu bloku);
  jego kamery i ruchów nie cofam. Cięcie i łączenie bloków (`podziel`, `polacz`) przenoszą ruch same.

## Efekty wow
Dwa efekty z maską osoby (MODNet): **pierścień** (`pierscien`: napis krąży wokół głowy, przód koła przed twarzą, tył
za osobą, zasłonięty jej sylwetką) i **przejście** (`przejscie`: napis jedzie poziomo przez osobę, wchodzi za nią
i wychodzi przed nią, `kolejnosc` `za-przod`, albo odwrotnie, `przod-za`; warstwa zmienia się na szwie w osi ciała).
- **Kiedy:** efekt to akcent filmu, nie styl: 1–2 na rolkę, na krótkiej frazie (do 18 znaków) z uderzeniem, z której
  widz ma zapamiętać jedną rzecz (nazwa, liczba, puenta). Pierścień na blok ≥ 1 s, przejście ≥ 1,1 s. Nie obok bloku
  za osobą, nie na liście ani zdaniu do przeczytania, nie gdy głowy nie ma w kadrze.
- **Jak:** `jarvo skrypt typografia efekt <film> --blok ID --rodzaj pierscien|przejscie [--predkosc 5–180] [--nachylenie ±40]
  [--kierunek lewo|prawo] [--kolejnosc za-przod|przod-za]` liczy miejsce z maski (koło na czole, średnica ~1,9
  szerokości głowy, w kadrze; szew przejścia w osi ciała na wysokości piersi, nad opisem platformy), ślad głowy
  (`sledz`, co 0,25 s) i sylwetki. `--rodzaj brak` zdejmuje efekt. `plan --efekty` wybiera bloki sam (najmocniejsza
  krótka fraza: pierścień, następna: przejście; po jednym na 20 bloków). Kod 1 = brak maski: efektu nie oddaję.
- **Pierścień:** prędkość domyślnie 40°/s i najwyżej tyle, żeby przód jechał ≤ 6 wysokości liter na sekundę; najdłuższe
  słowo mieści się na przodzie koła (łuk 120°), inaczej mniejsze litery (`rozmiar`) albo krótszy tekst. `kierunek`
  `lewo` czyta się jak pasek, nachylenie 14° (przód niżej) daje głębię; `"powtorz": false` = napis raz.
- **Przejście:** `x` bloku = szew, napis jedzie w pierwszych 70% bloku i stoi do czytania; szerokość taka, żeby jechał
  najwyżej 0,85 kadru na sekundę (krótki blok = węższy napis, ewentualnie uwaga o małym słowie).
- Blok z efektem nie dostaje ruchu kamery ze stylu (`efekt` ustawia `"kamera": {"ruch": "brak"}`): efekt sam jest ruchem.
  Ruch ustawiony przez właściciela zostaje.
- Parametry poprawiam w `zmiany.json` (`"efekt": {"predkosc": 30}` łączy się z efektem bloku, `null` go zdejmuje);
  miejsce (`x`, `y`, `w`) ustawiam przez `efekt`, nie ręcznie, bo ślad i sylwetki idą z maski. W arkuszu sprawdzam
  2–3 chwile bloku: tył naprawdę chowa się za głową, przód czytelny, nic nie wychodzi z kadru.
- Właściciel ustawia to samo w HQ (sekcja „Efekt” w panelu bloku, przycisk „Poproś Wideografa: efekt na osobie”
  = moje polecenie `efekt`); cięcie i łączenie bloków przenoszą efekt ze śladem.

## Format `zmiany.json`
Pola bloku: `uklad`, `x`, `y` (kotwica 0–1), `w`, `rot`, `tilt`, `warstwa` (`przod`/`tyl`), `rozmiar`, `wejscie`,
`wyjscie`, `start`, `end`, `z` (głębia), `kamera` (ruch bloku, sekcja wyżej), `efekt` (sekcja „Efekty wow”). Pola słowa: `tekst`, `waga` 0–3, `linia`, `glebia` −1/0/1, `kolor`, `kroj`, `styl`
(`wypelnij`, `kontur`, `3d`, `blask`, `tlo`, `obrys`), `plyta` (`true`: płytka przy słabym kontraście), `wejscie`,
`wielkie`, `skala`, `z`; `null` przywraca wartość ze stylu. Na górze `"motyw"` zmienia styl całego filmu,
a `"kamera": {"styl", "przyslona", "ostrosc"}` kamerę (`null` = bez kamery).
```json
{"bloki": [
  {"blok": "b03", "uklad": "kolumna", "slowa": {"0": {"waga": 2}, "3": {"waga": 3, "tekst": "5 MIN"}}},
  {"blok": "b05", "slowa": {"1": {"glebia": -1, "kroj": "playfairI"}}},
  {"polacz": ["b06", "b07"]},
  {"blok": "b09", "podziel": 2},
  {"blok": "b11", "kamera": {"ruch": "najazd", "sila": 0.8, "krzywa": "uderzenie", "slowo": 2}, "z": 0.7}
],
 "kamera": {"styl": "spokojna", "przyslona": 0.4}}
```
`popraw` ostrzega, gdy blok ma więcej niż jedno uderzenie, gdy blok za osobą nie ma sylwetki, gdy ruch kamery
jest błędny (odrzuca go), gdy efekt jest błędny (odrzuca go) albo stoi bez miejsca z maski (`efekt`) i gdy `z`
bloku przeczy warstwie (przód za osobą albo tył przed nią).

## Kontrola (arkusz, `vision_analyze`)
Miarę (kadr, stykanie, za osobą, strefy) robi `sprawdz`; okiem oceniam to, czego miara nie widzi:
- Najmniejsze słowo czytelne na telefonie, polskie znaki i liczby poprawne, tekst zgodny z mową.
- Żaden napis nie zakrywa twarzy (poza świadomym „za osobą”) ani stref UI platformy (`formaty-wideo`).
- Kolory z palety kadru, rozpisane na zmianę; żaden akcent nie ginie na tle; nie jeden kolor na wszystko i nie
  więcej niż dwa akcenty poza bielą (plus kolor znaczenia).
- Bloki różnią się układem i wielkością, ale każda różnica ma powód w treści.
- Styl pasuje do rodzaju nagrania (tabela „Styl filmu”), a cienkie litery nie stoją na pstrym tle.

## Definition of Done
- [ ] plan w projekcie (`typo`), poprawki właściciela z HQ nienaruszone, `popraw` bez ostrzeżeń albo z wyjaśnieniem,
- [ ] `jarvo skrypt typografia sprawdz` bez błędów (uwagi poprawione albo uzasadnione), także z kamerą: żaden ruch nie wypycha
      napisu z kadru, żadne słowo do przeczytania nie jest rozmyte w papkę,
- [ ] efekty (gdy są): najwyżej 1–2 na rolkę, z miejscem i sylwetkami z `efekt`, w arkuszu tył chowa się za osobą,
      a przód jest czytelny,
- [ ] arkusz obejrzany: lista „Kontrola” spełniona,
- [ ] render z linią MEDIA: i informacją, że całość poprawi się w edytorze HQ.
