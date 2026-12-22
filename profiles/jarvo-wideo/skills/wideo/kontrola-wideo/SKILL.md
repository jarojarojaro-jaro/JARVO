---
name: kontrola-wideo
description: "Przed oddaniem filmu: kontrola techniczna i ocena 0–100."
version: 1.11.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, qa, quality-gate, rubric, loudness, safe-zones]
    related_skills: [krotki-film, nagranie, clipmaker, napisy, formaty-wideo, dobor-ujec, film-rysowany]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-13"
---

# Kontrola wideo (bramka jakości)

Dwie części: technika mierzona skryptem (musi być czysta) i ocena redakcyjna 0–100 według rubryki
`references/rubryka.md`. Film przechodzi przy **zero błędów technicznych i wyniku ≥ 85**.

## Kiedy użyć
- Przed oddaniem każdego filmu, klipu i wariantu. Także na szkicu, gdy rytm budzi wątpliwości.

## Kroki
1. **Technika i pakiet do obejrzenia jednym poleceniem:** `jarvo skrypt kadry obejrzyj <film.mp4>
   --platforma <tiktok|ig-reel|…> --lektor [--z-kodu] --kontrola out/wideo/<film>/kontrola.json`.
   Polecenie woła `jarvo skrypt qa_wideo` (wynik pod `qa` w `obejrzyj.json` i w `kontrola.json`, kod 1 przy błędzie) i kładzie
   pakiet do kroku 2 w `out/wideo/<film>/qa/<film>-obejrzyj/`; sam `jarvo skrypt qa_wideo` zostaje do opcji `--petla`, `--ciecia`
   i `--arkusz` (stopklatki ze strefami UI wypełnionymi na czerwono).
   Sprawdza też klatki: **duch** (jedna klatka z plamą, której nie ma obok: zgubiony stan, słowo napisów na 1 klatkę)
   i **szew pętli** (`--petla`) to błąd, **zamrożona klatka w ruchu** błąd w filmie z kodu (`--z-kodu`); **skok**
   (element przeskakuje zamiast wejść), **drgania** (powolny ruch schodkami całych pikseli: przesuwaj przez
   `transform`) i **pasy** na gładkim przejściu (dodaj ziarno 1–2%) to ostrzeżenia. Zamierzone cięcie albo błysk:
   `--ciecia 3.2,7.5-7.8`. Obejrzyj podane chwile (`jarvo skrypt html_wideo klatki --czasy`) i popraw scenę.
   Błąd (`bledy`) = poprawka przed oceną; typowe: głośność → `jarvo skrypt montaz glosnosc`, format → ponowny render,
   czarny początek → pierwsza scena z obrazem, film w HDR → `jarvo skrypt montaz napraw` (przelicza na zwykły obraz).
   - ✅ Punkt kontrolny: `qa` z `ok: true`.
1a. **Tempo (każdy film):** `jarvo skrypt krytyka tempo <film.mp4> [--mowa <lektor>.srt]` (`.srt`
   obok filmu bierze sam; film bez lektora: bez opcji). Zasada tempa (`rodzaje-filmu`, `ruch-i-kompozycja.md` rozdz. 2):
   nigdy ≥ 2 s bez mowy i bez nowej rzeczy na ekranie, pod mową nowa rzecz najdalej co 6 s. `przestoje` i `luki_obrazu`
   z poziomem „błąd” poprawiasz przed oceną: zagęść (powtarzalne po 2–3 naraz, krótsze rysowanie), dołóż zdanie lektora
   albo skróć ujęcie (film z kodu: `jarvo skrypt retime`). Ostrzeżenia oglądasz w tych sekundach.
   - ✅ Punkt kontrolny: `ok: true`.
1b. **Animacja HTML (nasz kontrakt, `--preset jarvo`):** `jarvo skrypt html_wideo pomiar <strona>
   --preset jarvo --dlugosc <s> --platforma <…>` mierzy z DOM i klatek: czas czytania, tekst poza kadrem i pod UI
   platformy, kontrast, dwa napisy na sobie, tekst w pasie napisów lektora (przy lektorze, `--napisy`), kroje zastępcze, czarne przerwy, martwe odcinki, rytm, pusta scena, brak oddechu przed
   cięciem i na końcu, uderzenia całego kadru, błędy JS i zasobów (`pomiar.md` obok
   strony). Ustalenia to fakty, nie opinie: poprawiasz albo zapisujesz świadomy wyjątek z powodem (`--wyjatek`).
   **„Gotowe” tylko z pełnym i aktualnym raportem** (`jarvo skrypt html_wideo aktualny <strona>` = 0); po każdej zmianie
   pliku animacji raport jest nieaktualny. Ostrzeżenia (martwy odcinek, rytm, kompozycja) sprawdzasz okiem w kroku 4a.
1b'. **Film rysowany (silnikjava, skill `film-rysowany`):** `jarvo skrypt rysowany sprawdz <katalog
   strony>` to lint i audyt silnika (zasady rysownika i płynność): fizyka ręki, obiekt w całości, kotwice lektora,
   przestoje, strefa rolki (lint), skoki ręki i czas klatki (audyt). Dla tego silnika zastępuje pomiar HTML z kroku 1b.
   Błędy i uwagi lintu poprawiasz w `scena.js` (uwaga ze świadomym powodem idzie do raportu), wynik w `sprawdzenie.json`.
   - ✅ Punkt kontrolny: `✓ zasady rysownika i płynność OK` (kod 0).
1c. **Cięcia** (każdy film z cięciami: montaż nagrania, rolka, projekt edytora): `jarvo skrypt krytyka
   ciecia <film.mp4> --projekt <oryginał>` (film z `jarvo skrypt projekt render`; rolka clipmakera ma projekt obok i nie
   potrzebuje opcji), `--czasy` z listy `ciecia` z `jarvo skrypt montaz`, bez nich cięcia z obrazu. Na każde cięcie jeden obraz:
   4 klatki przed i 4 za czerwonym paskiem, fala dźwięku z cieniem ciszy, słowa, linia cięcia. Każdy obraz
   `vision_analyze`: przeskok w pół gestu, czarna albo pusta klatka, napis zasłonięty albo urwany na cięciu, kolec
   fali na linii (trzask), słowo przecięte linią.
   - `problemy` (trzask, cięcie w pół słowa) poprawiasz przed oceną: granica klipu za koniec słowa albo przed jego
     początek, z zapasem 40–200 ms. `uwagi` (cięcie tuż przy słowie, przeskok w tym samym kadrze) słuchasz i oglądasz;
     przeskok gasi przybliżenie drugiej części (`jarvo skrypt projekt kadr <id> --wypelnij --zoom 1.15`) albo przebitka.
   - Po poprawce i renderze sprawdzasz tylko poprawione cięcia: `--tylko 2,5`.
   - Cięcia pod muzykę: `jarvo skrypt rytm sprawdz <film.mp4> [--plan cues.json | --projekt
     <oryginał>]` liczy bity z dźwięku gotowego filmu; ✗ (ponad 3 klatki od bitu) poprawiasz, a wspólne przesunięcie
     wszystkich cięć poprawiasz jednym przesunięciem muzyki i efektów (zasady w `lektor-i-dzwiek`).
   - Efekty dźwiękowe: `jarvo skrypt projekt slychac <oryginał>` (projekt) albo
     `jarvo skrypt projekt slychac final.mp4 --cues cues.json --bed glos.wav` (film z kodu): „Wynik: OK”, czyli żaden efekt bez
     dźwięku, zagłuszonych najwyżej połowa, dość czysto słyszalnych; poprawki według rad przy efektach.
     Muzyka z `jarvo skrypt muzyka` sprawdza to sama przy renderze (`kontrola.ok` w `*.muzyka.json`, „Wynik: OK”).
   - ✅ Punkt kontrolny: `ok: true` i każdy obraz obejrzany.
2. **Oglądanie:** `vision_analyze` na każdym arkuszu `klatki-N.jpg` z kroku 1, z `transkrypcja.txt` obok: klatka na
   każdym cięciu ujęcia (czas na czerwono) i co kilka sekund, pod klatką słowa słyszane przy niej, na kadrze 9:16
   czerwona ramka strefy bezpiecznej platformy. Pytania: czy hook jest czytelny w pierwszych klatkach? czy napisy, tekst
   albo logo wychodzą poza czerwoną ramkę? czy obraz pasuje do słów w tej chwili? czarna, pusta albo zamrożona klatka,
   tekst urwany na cięciu, artefakty, znaki wodne, obcy tekst? Dodatkowo `SCENARIUSZ.md` i `.srt` (błędy w słowach).
   Film z liczbami i mechanizmem: czy logika się zgadza, nie tylko obraz (oś od 0 albo podpisana, jednostka, źródło,
   „o 9 razy” kontra „do 9-krotności”, ten sam koniec serii na dwóch wykresach, strzałka w dobrą stronę).
3. **Ocena** wg `references/rubryka.md`: start 100, odejmowanie za każdą różnicę; każda różnica ma
   **najmniejszą poprawkę** (konkretna scena, konkretne pole planu albo polecenie).
4. **Werdykt** `out/wideo/<film>/kontrola.json`:
   ```json
   {"runda": 1, "film": "out/wideo/kawa/kawa-9x16.mp4", "technika_ok": true, "wynik": 88, "werdykt": "PASS",
    "roznice": [{"os": "rytm", "roznica": "scena 3 stoi 5 s bez zmiany obrazu", "poprawka": "scena 3: dodaj tekst_ekranowy albo podziel"}],
    "osie": {"hook": 8, "telefon": 7, "ruch": 8, "roznorodnosc": 9, "kompozycja": 6, "marka": 9, "dzwiek": 8},
    "problemy": [{"t": 4.2, "problem": "tytuł na gradiencie", "poprawka": "scena 2: kadr asymetryczny, tło płaskie z kitu"}]}
   ```
   `werdykt`: PASS (≥ 85 i technika czysta), REVISE (< 85), BLOCK (błąd blokujący z rubryki: prawa, twarz, publikacja).
   Wynik i werdykt liczy `jarvo skrypt krytyka ocena out/wideo/<film>/kontrola.json` z listy `roznice` (pole `os` to nazwa albo numer osi z rubryki, pozycja blokująca ma `"blokujaca": true`), a niezgodność z wpisanym `wynik` albo `werdykt` zgłasza jako błąd.
4a. **Krytyka reżyserska** (filmy z kodu, motion graphics, reelsy z animacją; film ze stocku: tylko punkty 2–4):
   bądź surowym motion directorem, nie dumnym autorem. Narzędzia (`jarvo skrypt krytyka`):
   - `telefon <film>`: 1 klatka/s w 360 px szerokości (czy każdy tekst da się przeczytać na telefonie?),
   - `pasek <film> --t <s>`: 12 kolejnych klatek wokół każdej szybkiej akcji i każdej zmiany stanu,
   - `martwe <film>`: odcinki bez zmiany obrazu > 2,5 s (martwy takt; tempo z mową liczy krok 1a),
   - `petla <film>`: szew pętli (tylko gdy film ma się zapętlać), `determinizm <anim.html> --czasy …` (HTML).
   Oceń 7 osi w skali 1–10: hook (2 s), telefon (360 px), ruch (sprężyny, wyhamowanie), różnorodność (nowość
   co 2–4 s), kompozycja (zero chwytów z `references/zakazane.md`), marka, dźwięk (zdarzenia na bitach).
   Poluj konkretnie na: tekst nachodzący na siebie przy zmianie, przejazd zamiast wyhamowania, napisy w rogach
   i ramki, tytuł na gradiencie, rozmyty skalowany tekst, martwy takt, szarpnięcie na szwie pętli.
   **Katalog tanich chwytów** `references/tanie-chwyty.md` (12 grup: pomysł, tekst, litery, kolor, kadr, ruch,
   przejścia, kamera, interfejs, dźwięk, tempo, wykończenie; za cinetic, bez zakazów kolorów i krojów): najpierw
   oglądasz arkusze i zapisujesz wrażenia, potem najsłabsze 3 sekundy, potem szukasz w katalogu. Problem pasujący
   do chwytu zaczyna się od jego ID (`"F4: wyjście tytułu na E.out"`), z priorytetem P0 (kluczowa chwila albo
   historia), P1 (widać przy oglądaniu), P2 (tylko na pauzie).
   Zapisz w `kontrola.json` pola `osie` (7 liczb) i `problemy` (3 najgorsze, każdy z `t` w sekundach i poprawką).
   Popraw 3 najgorsze, wyrenderuj ponownie tylko te sekundy (gdy silnik pozwala), nowa runda.
   - **Niezależny recenzent:** film z wielu odcinków albo dłuższy niż 60 s ogląda też podagent (`delegate_task`),
     który dostaje tylko gotowy film, arkusze i brief, bez kodu. Autor nie widzi własnych błędów: w huashu recenzja
     złapała „dwie głowy”, „pięć razy podnosi filiżankę” i spóźnione przejścia po 3 rundach autora.
   - **Dziennik problemów** w `krytyka.md`: każdy problem z czasem, przyczyną, zmianą i ponownym sprawdzeniem; powrót
     starego problemu zapisujesz osobno od nowego. Ten sam typ problemu trzy rundy z rzędu i dwie różne poprawki
     nie działają → wracasz do materiału albo możliwości silnika, nie łatasz trzeci raz.
   - **Własną kontrolę też sprawdzasz:** bramkę albo skrypt sprawdzający, który napisałeś do filmu, raz celowo
     zepsuj (usuń scenę, brakujący znak) i zobacz, że świeci na czerwono.
   `jarvo skrypt krytyka ocena kontrola.json` = 0 dopiero, gdy **każda oś ≥ 8**. Najwyżej 2 rundy poprawek; potem oddajesz
   z uczciwie nazwanymi brakami. Historia rund (osie + problemy) w `out/wideo/<film>/krytyka.md`.
5. **Poprawki:** REVISE → popraw plan/pliki wg `roznice`, render, nowa runda (`runda` + 1). Najwyżej 2 rundy poprawek;
   potem oddaję z wynikiem i nazwanymi brakami w `metadata.risks` (bez podbijania wyniku). Film z kodu poprawiasz
   ujęciem (`jarvo skrypt projekt popraw-ujecie`, `film-z-kodu` krok 13).
6. **Dowód do oddania karty:** w `dod_check` wynik `qa` z `obejrzyj.json` (liczby: sek, LUFS, rozdzielczość), `kontrola.json`
   i przy animacji HTML `pomiar.json` (werdykt i odcisk).

## Wyjścia
- `out/wideo/<film>/qa/<film>-obejrzyj/` (`klatki-N.jpg`, `transkrypcja.txt`, `obejrzyj.json`), `out/wideo/<film>/kontrola.json`
  (ostatnia runda), historia rund w RAPORT.md.
- Inne pliki robocze kontroli (arkusze, klatki, zrzuty, `qa-*.jpg`) tylko w podkatalogu `qa/` (`out/wideo/qa/` albo
  `out/wideo/<film>/qa/`, tam piszą `jarvo skrypt kadry obejrzyj` i `jarvo skrypt krytyka`): katalog filmu to lista mediów edytora HQ.

## Definition of Done
- [ ] `jarvo skrypt kadry obejrzyj` bez błędów `qa` (JSON w raporcie), każdy arkusz `klatki-N.jpg` obejrzany obok transkrypcji,
- [ ] film z kodu: projekt edytora (`jarvo skrypt projekt z-kodu`) i `jarvo skrypt qa_wideo --z-kodu` bez błędów (film = render projektu),
- [ ] `jarvo skrypt krytyka tempo` z `ok: true` (zero przestojów ≥ 2 s, zero luk obrazu > 6 s pod mową),
- [ ] film z cięciami: `jarvo skrypt krytyka ciecia` bez problemów (trzask, słowo w pół), każdy obraz cięcia obejrzany,
- [ ] cięcia pod muzykę: `jarvo skrypt rytm sprawdz` bez ✗ (siatka „niepewna”: sprawdzone uchem),
- [ ] film z efektami: `jarvo skrypt projekt slychac` z wynikiem OK (muzyka z `jarvo skrypt muzyka`: jej „Wynik: OK”),
- [ ] animacja HTML: `jarvo skrypt html_wideo aktualny` = 0 (pomiar pełny, aktualny, bez błędów; wyjątki z powodem w raporcie),
- [ ] film rysowany: `jarvo skrypt rysowany sprawdz` = 0 (lint bez błędów, uwagi poprawione albo z powodem, audyt bez skoków),
- [ ] `kontrola.json` z wynikiem ≥ 85 i PASS albo nazwane braki po 2 rundach,
- [ ] każda różnica ma najmniejszą poprawkę; wynik nie jest zawyżany,
- [ ] film z kodu / animacja: `jarvo skrypt krytyka ocena` = 0 (7 osi ≥ 8) albo nazwane braki po 2 rundach, zero chwytów z `zakazane.md` bez uzasadnienia,
- [ ] problemy krytyki z ID z `tanie-chwyty.md`, gdy pasują do chwytu (powtórki tego samego ID widać w `krytyka.md`).
