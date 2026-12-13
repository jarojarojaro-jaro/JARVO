---
name: nagranie
description: "Nagranie mowy → film: cięcie po słowach, kolor, napisy."
version: 1.0.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, editing, transcript, cut, edl, stabilization, reframe, audio, captions]
    related_skills: [przejscie-dialogowe, przepisy-montazu, kolor, napisy, lektor-i-dzwiek, clipmaker, kontrola-wideo, formaty-wideo, dobor-ujec]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-04"
---

# Nagranie → film

Surowe nagranie (telefon, kamera, ekran) staje się gotowym filmem w stałej kolejności kroków.
Cięcie opisuje lista decyzji `edl.json` zbudowana z transkrypcji słowo po słowie: każde wycięcie ma powód, tekst
i numery słów, więc cofasz je jednym poleceniem.
Narzędzia: `"$HERMES_HOME/scripts/ciecie.py"` (cięcie) i `"$HERMES_HOME/scripts/montaz.py"` (stabilizacja, kadr,
dźwięk). Pliki od użytkownika leżą w `@@INBOX_DIR@@/`, pośrednie w `out/wideo/<film>/`.

## Kiedy użyć
- „Obrób to nagranie”, „wytnij wpadki i ciszę”, „zrób pion z poziomego”, „dodaj napisy”, „ustabilizuj”.
- Gadająca głowa, wywiad, nagranie ekranu z komentarzem, relacja z telefonu.

## Kiedy NIE używać
- Nagranie dłuższe niż 3 min, z którego mają powstać krótkie rolki → `clipmaker`.
- Brak nagrania, jest tylko temat → `krotki-film`.

## Kolejność kroków
1. **Przegląd:** `@@PY@@ "$HERMES_HOME/scripts/qa_wideo.py" <nagranie>` (rozdzielczość, fps, głośność) i
   `@@PY@@ "$HERMES_HOME/scripts/kadry.py" arkusz <nagranie> --klatek 6` → `vision_analyze`: gdzie jest osoba w kadrze,
   jakość, wpadki widoczne w obrazie.
   Nagranie HDR z telefonu przeliczają na zwykły obraz same `ciecie.py zloz`, `montaz.py` (kadr, stabilizuj, napraw),
   `kolor.py` i `napisy.py`.
2. **Drżenie:** nagranie z ręki mierzysz `montaz.py stabilizuj <nagranie> --tylko-pomiar` → `drzenie_proc`
   (% szerokości kadru) i `rada`; statyw daje 0, z ręki 0,8, w marszu 2,3.
3. **Stabilizacja przed cięciem** (gdy `rada` każe): `montaz.py stabilizuj <nagranie> -o out/wideo/<film>/stabilne.mp4
   --sila lekka|srednia|mocna`; dalej pracujesz na `stabilne.mp4`.
   - Stabilizujesz całe nagranie przed cięciem, bo cięcie w środku psuje wygładzanie.
   - Kamera ma stać (rozmowa): `--statyw`.
   - Kadr wychodzi powiększony bez czarnych brzegów, 4K zmniejszone do 1080p.
   - Czas: 1080p to 2,5× długości nagrania, 4K to 5× (minuta 4K trwa 5 min: najpierw powiedz właścicielowi).
   - ✅ `drzenie_po_proc` niższe od `drzenie_przed_proc`; `uwaga` w wyniku znaczy, że drży osoba, nie kamera:
     `--sila mocna` albo oryginał. Arkusz klatek przez `vision_analyze`: brzegi bez pasów, twarz nie ucięta.
4. **Transkrypcja i plan cięcia:** `@@PY@@ "$HERMES_HOME/scripts/ciecie.py" plan <nagranie> -o out/wideo/<film>/edl.json`.
   - Parakeet daje słowa z czasem i zapisuje `<nagranie>.mowa.json` (ten sam plik czyta zakładka „Mowa” edytora HQ).
   - W polskiej mowie czasy słów wyrównuje model CTC, więc granica słowa trafia w dźwięk z dokładnością ok. 10 ms (za pierwszym razem pobiera się model ok. 0,36 GB).
   - Granice słów dociągają się do ciszy w dźwięku (próg −35 dB), a plan i krawędzie liczy ta sama funkcja co zakładka „Mowa” edytora HQ.
   - Wycinana jest cisza dłuższa niż 0,5 s (`--cisza`), zostaje oddech 250…400 ms.
   - Dubel to fraza, której początek powtarza następna fraza; zostaje ostatnie podejście.
   - „Yyy”, „eee”, „mmm” wycina `--wypelniacze`; bez tej flagi zostają.
   - Krótkie wtrącenie bez pauzy wśród pojedynczych liter albo liczebników (literowana nazwa jak „Z V E ten” = ZV-E10)
     zostaje w planie jako decyzja wyłączona z powodem, którą `tekst` pokazuje jako `⟨#id wypelniacz wstrzymany: …⟩`.
   - Każda krawędź leży między słowami, 30…200 ms od zostającego słowa; słowa stykające się dostają krawędź na środku
     przerwy i uwagę „ciasno”.
5. **Przegląd tekstu:** `ciecie.py tekst out/wideo/<film>/edl.json` → każde słowo jako `N:słowo`, wycięte w
   `[-#id rodzaj … -]`, cisza jako `⟨#id cisza X s⟩`.
   - Czytasz cały tekst i sprawdzasz każdy dubel: czy wycięte podejście naprawdę jest gorsze (reguły falstartów, dubli, wypełniaczy, ciszy i pytań do właściciela: `przejscie-dialogowe`).
   - Wpadka, której plan nie znalazł: `ciecie.py usun edl.json --slowa 120-134 --powod "przejęzyczenie"`.
   - Złe wycięcie: `ciecie.py przywroc edl.json --decyzja 3` albo `--slowa 120-125`.
   - Decyzja z uwagą „ciasno” tnie w ciągłej mowie: odsłuchasz ją w kroku 7.
   - Linie `⚠` na końcu to audyt złączy: słowo zagrane dwa razy przez złącze, kawałek krótszy niż 1 s między cięciami
     (brzmi jak jąkanie) i cisza ponad 1,5 s, która została; każdą rozstrzygasz (`usun`, `przywroc`) przed złożeniem.
6. **Złożenie:** `ciecie.py zloz out/wideo/<film>/edl.json -o out/wideo/<film>/ciecie.mp4`.
   - Granice każdego kawałka leżą na siatce klatek, więc obraz, dźwięk i `ciecie.slowa.json` idą razem bez dryfu, a dźwięk ma wyciszenie 30 ms na każdej krawędzi.
   - Wynik ma `ciecia` (chwile cięć w gotowym pliku), obok leżą `ciecie.slowa.json` (słowa w czasie filmu, do napisów)
     i `ciecie.mowa.json`.
7. **Kontrola cięć:** `ciecie.py sprawdz out/wideo/<film>/edl.json --kontrola out/wideo/<film>/kontrola.json`
   (kod 1 = cięcie w słowie, pyk albo dryf dźwięku ponad pół klatki; wynik ląduje w `kontrola.json` pod `ciecie`).
   - `w_slowie` i `pykniecia` muszą być 0; naprawiasz w `edl.json` i składasz od nowa.
   - Jump cut (ten sam kadr po obu stronach) przykrywasz zbliżeniem albo przebitką (`dobor-ujec`).
   - Obraz każdego cięcia: polecenie z pola `obejrzyj` (`krytyka.py ciecia … --czasy …`) i każdy obraz przez
     `vision_analyze`.
8. **Kolor:** skill `kolor` na `ciecie.mp4` (`kolor.py auto`, `kolor.py look`, arkusz przed i po, `kolor.py naloz`
   → `kolor.mp4`). Kolor idzie po cięciu i przed napisami.
9. **Kadr pod format:** `montaz.py kadr kolor.mp4 -o out/wideo/<film>/pion.mp4 --format 9:16 --twarz --x 0.45
   --edl out/wideo/<film>/edl.json --zblizenie` (x = środek osoby z przeglądu, kadr dla chwil bez twarzy).
   - `--twarz` prowadzi kadr za twarzą z twarzą w górnej trzeciej części, `--zblizenie` przybliża co drugi kawałek między cięciami (jump cut) o 1,15, a `twarz.ucieta_proc` w wyniku musi wyjść 0.
   - `--tryb rozmyte` bierzesz tylko dla nagrania ekranu i dwóch osób.
10. **Czysty głos i głośność:** szum, dudnienie albo syczenie → `montaz.py glos <plik> -o <wynik>` (poziom z tła).
    - Muzyka leży 12…15 dB pod mową (`lektor-i-dzwiek`).
    - Na końcu `montaz.py glosnosc <plik> -o <wynik> --lufs -14` (true peak ≤ −1 dBTP).
11. **Napisy na końcu łańcucha:** popraw pisownię w polu `text` w `ciecie.slowa.json` (nazwy własne, liczby),
    czasy zostają; potem `@@PY@@ "$HERMES_HOME/scripts/napisy.py" <plik> --slowa out/wideo/<film>/ciecie.slowa.json
    --wypal` (skill `napisy`). Kolor, kadr i dźwięk nie zmieniają czasu, więc słowa z `zloz` pasują do filmu.
    - W pionie napisy same stają nad najciaśniejszą strefą interfejsu (dół Reels), a `--platforma tiktok` daje strefę jednej platformy.
12. **Kontrola:** `kontrola-wideo` na gotowym pliku: pierwsze i ostatnie 2 s, obie strony każdego cięcia,
    najmniejszy tekst, `qa_wideo.py <plik> --nagranie --platforma <platforma> --ciecia <lista „ciecia” z zloz>
    --kontrola out/wideo/<film>/kontrola.json`.
    - Wynik `qa_wideo.py` ląduje w `kontrola.json` pod `qa`, obok wyniku `ciecie.py sprawdz` z kroku 7.
    - Napis w strefie interfejsu platformy to błąd z liczbami y w px.
    - Lżejszą wersję do wysyłki robisz `montaz.py zmniejsz <plik> -o <plik>-maly.mp4 --mb <limit>` (albo `--mbps`), które koduje na karcie z obniżonym priorytetem, nigdy surowym `ffmpeg`.
13. **Projekt edytora:** `ciecie.py projekt out/wideo/<film>/edl.json --format 9:16 --x 0.45 --napisy` (ten sam kadr
    co film) → `ciecie.edycja.json` obok `ciecie.mp4`, każdy zostający kawałek nagrania jako klip na osi, napisy
    karaoke z poprawionego `ciecie.slowa.json` nad strefą interfejsu, decyzje z `edl.json` w polu `ciecia_tekstu`.
    - Gotowy film to wynik toru, a projekt edytora idzie obok bez renderu, bo do jego odbioru wystarcza `projekt.py sprawdz ciecie.mp4`.
    - W zakładce „Mowa” edytora właściciel widzi te wycięcia w tekście: przekreślone słowo wraca dotknięciem, a zaznaczone słowa „Usuń” wycina z osi.
    - Potem `projekt.py kolor ciecie.mp4 --wszystkie --grade <grade.json>`, żeby właściciel ciął dalej w HQ z tym samym kolorem.

## Wypalone napisy w nagraniu
Nagranie z wypalonymi napisami (także własny film z `film.py`) po zmianie kadru ma ucięte stare napisy, a nowe na
nie nachodzą. Własny film w innym formacie: `film.py render --format <nowy>` z planu; cudzy z napisami: zostaw jego
napisy albo zapytaj o wersję bez nich.

## edl.json
| pole | co to jest |
|---|---|
| `zrodlo`, `dlugosc`, `fps` | nagranie, z którego tniesz |
| `slowa` | `[start, koniec, tekst]` w czasie nagrania, granice dociągnięte do ciszy; numer słowa = miejsce na liście |
| `decyzje` | `id`, `rodzaj` (`cisza`, `dubel`, `wypelniacz`, `reczne`), `slowa` [od, do] albo `po_slowie`, `od`, `do`, `tekst`, `powod`, `aktywna`, `uwaga`, `wstrzymana` (powód, dla którego plan nie wyciął wtrącenia) |
| `segmenty` | zostające kawałki `[od, do]`, liczone z aktywnych decyzji po każdej zmianie |
| `wynik` | `przed_s`, `po_s`, `wyciete_s`, `ciec`, `krawedzie_w_slowie`, `ciasno` |
| `wyjscie` | po `zloz`: plik, `fps`, `segmenty` (granice na siatce klatek) i `ciecia` gotowego filmu |

Pola `edl.json` zmieniasz tylko poleceniami `usun` i `przywroc`.

## Wyjścia
- `out/wideo/<film>-<format>.mp4` z napisami, `edl.json`, `ciecie.edycja.json`, `kontrola.json` i lista cięć w RAPORT.md.

## Definition of Done
- [ ] nagranie z ręki ustabilizowane przed cięciem, gdy drżało (drżenie po niższe, brzegi i twarz obejrzane),
- [ ] tekst po cięciu przeczytany w całości, każdy dubel sprawdzony,
- [ ] `ciecie.py sprawdz`: 0 cięć w słowie, 0 pyknięć, dryf poniżej pół klatki, jump cuty przykryte, każde cięcie obejrzane,
- [ ] kolor ze skilla `kolor` z arkuszem przed i po,
- [ ] osoba w kadrze po zmianie formatu, format i długość zgodne z platformą,
- [ ] −14 LUFS ±2, muzyka 12…15 dB pod mową, napisy z poprawioną pisownią nad strefą interfejsu, `qa_wideo.py` bez błędów,
- [ ] `kontrola.json` obok filmu z wynikiem `ciecie.py sprawdz` (`ciecie`) i `qa_wideo.py` (`qa`),
- [ ] projekt edytora obok filmu bez drugiego renderu (`projekt.py sprawdz`), oryginał nietknięty.
