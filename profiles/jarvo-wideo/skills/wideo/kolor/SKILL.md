---
name: kolor
description: "Kolor nagrań: pomiar, auto, dopasowanie ujęć, look, arkusz."
version: 1.1.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, color, grading, lut, scopes, skin-tones]
    related_skills: [kontrola-wideo, nagranie]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-04"
---

# Kolor

Zwykłe nagranie z telefonu ma po korekcji wyglądać jak zrobione przez kolorystę: najpierw poprawny fundament, potem
jeden look dla całej sceny. Kolor opisuje jeden słownik JSON (grade), który leży w projekcie edytora HQ w polu
`color` klipu i który eksport, podgląd i `jarvo skrypt kolor` liczą tym samym LUT 3D.

## Kiedy użyć
- Każde nagranie z kamery albo telefonu przed oddaniem filmu.
- Ujęcia z różnych chwil, kamer albo światła, które mają wyglądać jak jedna scena.
- Właściciel prosi o „klimat”, „look”, „jak w tym filmie” albo pokazuje wzorzec.

## Kolejność kroków
1. **Rozpoznanie:** `jarvo skrypt kolor pomiar <plik> --od <s> --do <s>`.
   Mierzy jasność (mediana, p10, p90), kontrast, przepalenia i czernie w %, dominantę, nasycenie i skórę twarzy.
   Model twarzy (YuNet, 230 KB) pobiera się sam przy pierwszym `pomiar` albo `auto`.
   Pole `skora_uwaga` w wyniku znaczy, że skóra nie została zmierzona, i podaje powód.
   HDR (HLG, PQ, Dolby Vision) przelicza się sam; materiał Apple Log dostaje w grade `"wejscie": "log"`.
2. **Auto na każde ujęcie:** `jarvo skrypt kolor auto <plik> --od --do -o out/wideo/<film>/kolor/<ujecie>.json`.
   Kroki idą w stałej kolejności: ekspozycja, środek, balans (wzmocnienie kanałów), kontrast wokół szarości 18%, gęstość.
   Środek (CDL power, najwyżej do 0,75) podnosi twarz poniżej 0,40, gdy ekspozycja wraca przez przepalenia.
   Każdy krok zostaje tylko, gdy poprawia swoją liczbę i nie dokłada przepaleń ani czerni; wynik ma pole `kroki`
   z decyzją „zostaje” albo „wraca”.
3. **Dopasowanie do ujęcia bohatera:** `jarvo skrypt kolor dopasuj <bohater> <ujecie>… -o out/wideo/<film>/kolor`.
   Bohater to ujęcie, na którym najlepiej widać osobę; reszta dostaje ekspozycję, balans, kontrast i gęstość
   w stronę jego liczb.
4. **Selektywne nasycenie przed lookiem:** pole `odcienie` (np. `{"zielen": -25, "zolc": -15}`), bo look doda soku.
5. **Look na końcu, jeden dla sceny:** `jarvo skrypt kolor look lista`, potem `jarvo skrypt kolor look <nazwa> --grade <ujecie>.json`.
   Look bierze siłę i wykończenie ze swojego przepisu (siła 0,6…0,7, `czb-film` 1).
   `--sila` służy tylko do korekty po obejrzeniu arkusza.
6. **Wykończenie:** przychodzi z przepisu looku; własne pole `wykonczenie` w grade zastępuje je w całości.
7. **Arkusz dla recenzenta:** `jarvo skrypt kolor arkusz <plik>@<s>… --auto --look <nazwa> -o out/wideo/<film>/kolor/arkusz.jpg`
   (albo `--grade <g.json>`).
   Arkusz pokazuje przed i po obok siebie z liczbami pomiaru; oglądasz go zawsze, zanim grade trafi do projektu.
8. **Grade do projektu edytora:** `jarvo skrypt projekt kolor <film> <id>|--wszystkie` z jednym z wariantów:
   `--grade <g.json>` (wynik `auto`, `dopasuj` albo `look` zastępuje kolor klipu), `--auto` (auto na klatkach klipu,
   look i wykończenie klipu zostają), `--look <nazwa> [--sila x]` (look z biblioteki z siłą i wykończeniem przepisu).
   Pola `color` w projekcie nie edytujesz ręcznie.
9. **Kontrola:** `jarvo skrypt qa_wideo` na gotowym filmie zgłasza kolor (progi niżej); „skóra niezmierzona” znaczy brak modelu
   twarzy: `jarvo skrypt twarze model`, potem kontrola jeszcze raz.

`jarvo skrypt kolor naloz <plik> --grade g.json -o wynik.mp4` daje plik bez edytora, tym samym łańcuchem co eksport.

## Zasady
- Jeśli look musi ratować obraz, fundament jest zepsuty: wróć do kroku 2.
- Materiał 8 bit z telefonu dostaje małe ruchy: auto zmienia ekspozycję najwyżej o 0,7 EV, a zysk kanału o 15%.
- Scena nocna zostaje w dolnej 1/3 jasności i nie jest centrowana na wektoroskopie.
- Zamierzone ciepło (zachód, złota godzina, lampy) zostaje: auto koryguje ciepłą dominantę w 30%.
- Ciężką dominantę koryguje `balans` (wzmocnienie), nie `cienie` (przesunięcie).
- Nasycony kolec (sweter, neon) gasi `gestosc` w dół, nie samo nasycenie.
- Zakresy odcienia są szerokie (±45°, miękki spadek); wąskich masek nie robisz.
- Skórę mierzysz na twarzy (pomiar sam bierze wnętrze ramki twarzy), nie na całym kadrze.
- Skóra ma stać na linii skóry wektoroskopu albo tuż nad nią i być taka sama w sąsiednich ujęciach.
- Ochrona skóry (`skora`, domyślnie 0,6, w pełni od 0,6) obejmuje odcień, nasycenie i jasność: po krokach twórczych
  i looku odcień skóry wraca w stronę wejścia, chroma rośnie najwyżej o 12% (w pomiarze Lab ok. 15%), a jasność
  spada najwyżej o 0,02.
- Wykończenie (poświata, winieta) działa na całym kadrze, więc ochrona skóry go nie obejmuje: na twarzy pod jasnym
  oknem poświata rozjaśnia i odbarwia skórę, co widać w liczbach arkusza.
- Ziarna nie dajesz w filmach na telefon i platformy społecznościowe.
- Zmiana bez lepszej liczby wraca, także Twoja ręczna.

## Progi (kolor.PROGI, te same w auto i w jarvo skrypt qa_wideo)
| liczba | dobrze |
|---|---|
| mediana jasności (scena dzienna) | 0,36…0,55 |
| mediana jasności (noc: mediana < 0,22 i p90 < 0,55) | 0,06…0,30 |
| jasność skóry twarzy | 0,40…0,70 |
| kontrast p90 − p10 | 0,45…0,85 |
| przepalenia (kanał ≥ 0,985) | ≤ 2% kadru |
| zalane czernie (jasność ≤ 0,02) | ≤ 5% kadru poza nocą |
| dominanta (Lab a, b obszarów prawie szarych) | ≤ 4 |
| nasycenie (średnia chroma Lab) | 14…45, p95 ≤ 75 |
| skóra na wektoroskopie | 105…138° (linia skóry 123°) |
| skok między sąsiednimi ujęciami | jasność ≤ 0,12, barwa ≤ 6 |

## Grade: pola i zakresy
| pole | zakres | co robi |
|---|---|---|
| `wejscie` | `rec709`, `hlg`, `pq`, `log` | brak = rozpoznanie z pliku; `log` = Apple Log |
| `ekspozycja` | −3…3 EV | światło liniowe, biel zostaje bielą (miękkie światła) |
| `balans` | [R, G, B] 0,5…2 | wzmocnienie kanałów w świetle liniowym |
| `temperature`, `odcien` | −100…100 | cieplej/chłodniej, magenta/zieleń |
| `brightness`, `contrast`, `saturation` | −100…100 | suwaki edytora; `pivot` 0,2…0,8 to punkt obrotu kontrastu |
| `look` (napis) | `naturalny`, `cieply`, `chlodny`, `kinowy`, `zywy`, `czb`, `wyblakly` | style edytora |
| `cienie`, `srodek`, `swiatla` | [R, G, B]: offset −0,2…0,2, power 0,5…2, slope 0,5…2 | koła ASC CDL |
| `krzywe` | `master`, `r`, `g`, `b`: 2…16 punktów [x, y] 0…1 | krzywa monotoniczna przez punkty |
| `odcienie` | `czerwien`, `pomarancz`, `zolc`, `zielen`, `turkus`, `niebieski`, `fiolet`, `magenta`: −100…100 | nasycenie pasma |
| `gestosc` | −100…100 | zysk nasycenia HSV przy stałej jasności (+10 = 1,10) |
| `vibrance` | −100…100 | słabo nasycone barwy mocniej, skóra połowę |
| `look` (słownik) | `{"nazwa": "…", "sila": 0…1}` | look z biblioteki albo ścieżka do `.json`/`.cube` |
| `skora` | 0…1 | ochrona skóry: odcień, nasycenie, jasność |
| `wykonczenie` | `poswiata`, `deband`, `winieta`, `ziarno` 0…1, `ostrosc` −1…1 | filtry po LUT |

Wykończenie w liczbach (jak w przepisach looków): `poswiata` 0,1…0,3 (tylko partie powyżej 0,75, duży promień,
Screen), `winieta` 0,2…0,45 (maska w proporcjach kadru, środek na 42% wysokości, więc niebo ciemnieje najmniej;
dolny róg przy 0,45 traci 25%), `deband` 0,5 (mieszany pół na pół z oryginałem, na niebo z pasami), `ziarno`
0,25…0,3 tylko poza platformami, `ostrosc` 0,2…0,4.

## Biblioteka looków
`jarvo skrypt kolor look lista` wypisuje 8 looków i do czego każdy jest: `naturalny-plus`, `cieply-film`, `chlodny-czysty`,
`teal-pomarancz`, `analog`, `dokument`, `czb-film`, `zlota-godzina`. Przepis looku to czytelny plik
`scripts/looki/<nazwa>.json` (grade), a `jarvo skrypt kolor look wypiecz` robi z niego `<nazwa>.cube` do innych programów.

## Look ze wzorca
- Gotowy film twórcy: `jarvo skrypt kolor naucz <wzorzec> --nazwa <nazwa> [--zrodlo <surowe>]` daje przepis grade'u
  (barwa cieni i świateł, gęstość, krzywa z percentyli, gdy jest źródło) i jego `.cube`.
- Para surowe i gotowe z tej samej sceny: `jarvo skrypt kolor naucz <gotowe> --zrodlo <surowe> --para --nazwa <nazwa>` daje LUT
  uśredniony z par pikseli.
- Look nauczony wpisujesz przez `jarvo skrypt kolor look <pełna ścieżka .json albo .cube> --sila 0.35 --grade <g.json>`.
- Mgła zostaje mgłą: look nie doda głębi, której w klatce nie ma.

## Scopes i LUT
- `jarvo skrypt kolor scopes <plik> --chwila <s> [--grade g.json] -o scopes.png`: klatka, waveform jasności, parade RGB
  i wektoroskop z linią skóry.
- Waveform czytasz do ekspozycji i kontrastu, parade do balansu, wektoroskop do nasycenia i skóry.
- `jarvo skrypt kolor lut --grade g.json -o grade.cube` zapisuje LUT 3D (33 punkty), `-o grade.png` pasek do podglądu.
