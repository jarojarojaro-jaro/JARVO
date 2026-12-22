---
name: film-z-kodu
description: "Film z kodu: wybór silnika, B-roll, style kina, rysunek."
version: 3.16.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, hyperframes, manim, manimgx, motion-graphics, animation, code]
    related_skills: [rodzaje-filmu, style-motion, gramatyki-explainera, style-malarskie, film-rysowany, pracownia-malarza, voxel-ascii, zywy-schemat, motion-design, video-lessons, claude-animation, motion-broll, lemo-opuscar, anidoodle, hyperframes, hyperframes-cli, remotion-best-practices, bang-motion, pixel2motion, text-to-lottie, kinetic-typography, chart-animation, manim-video, scenariusz, napisy, kontrola-wideo]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-13"
---

# Film z kodu

Animacje, typografia w ruchu, UI, wykresy, rysunek: każda klatka rysowana kodem, ffmpeg składa wideo. Tekst i liczby
są ostre i poprawne, nic nie jest „z AI”. Film z ujęć stock, lektora i napisów bez animacji → `krotki-film`.
Instalacja, środowisko i polski lektor dla silników zewnętrznych: `references/narzedzia.md` (przeczytaj przed
pierwszym użyciem silnika spoza HyperFrames/Manim). Manim (`manim-video`) renderuje u nas ManimGX: przed pierwszą
sceną `references/manimgx.md` (import, kroje z polskimi literami, wzory, stały klatkaż przed sklejaniem, czasy).
Oddanie filmu jako projektu edytora HQ (wszystkie silniki): `references/projekt-edytora.md`.

## Wybór silnika
Najpierw rodzaj filmu (`rodzaje-filmu`): jego plik mówi, który silnik i dlaczego. Ta tabela to pełna lista silników.

**Rysunek, malarstwo, ASCII: cztery podobne silniki, cztery różne rzeczy**

| Skill | Co to jest | Przykład zlecenia |
|---|---|---|
| `film-rysowany` | film objaśniający: ręka rysuje schematy i pisze odręcznie pod lektora (21 stylów: tablica, zeszyt, blueprint, neon…) | „wyjaśnij na tablicy, jak działa agent AI” |
| `pracownia-malarza` | OBRAZ MALOWANY: pociągnięcia pędzla albo kreski kredką, pastelem, węglem, tuszem, akwarelą, kreska po kresce, ze zdjęcia albo motywu z kodu, i film z pracowni, jak powstaje | „namaluj to zdjęcie olejem i pokaż, jak powstaje” |
| `style-malarskie` | RUCH: animowana scena w jednym z 35 stylów historii sztuki (Van Gogh, Egipt, Klimt), obraz się porusza, nikt go nie maluje | „historia marki od jaskini do dziś w stylach epok” |
| `voxel-ascii` | diorama z klocków 3D pokazana znakami ASCII, nastrój bez lektora, rolka 9:16 | „rolka ASCII: latarnia na klifie nocą” |

| Chcę… | Silnik (skill) | Czas pracy |
|---|---|---|
| **własna animacja** w Canvas, SVG, Three.js, GSAP (dowolny pomysł, pełna kontrola) | HTML wg `rodzaje-filmu/references/kontrakt-html.md` + `jarvo skrypt html_wideo --preset jarvo` | 20–60 min |
| **Jarvo mówi**: maskotka marki (robot) z polskim lektorem, oczy i wskaźnik głosu w rytm mowy, napisy karaoke | `jarvo skrypt maskotka "tekst" -o film.mp4 [--format 9x16\|1x1\|16x9]` | 1–3 min |
| **styl motion design** (wrząca linia, izometria, płaski wektor, morph, HUD, kolaż, Bauhaus, synthwave, pixel art, zorza i szkło, płyn, napisy show…): karta stylu z cechami do sprawdzenia, film-wzór 10 s, moduły `/_lib/jarvo/` | **`style-motion`** (HTML + `jarvo skrypt html_wideo --preset jarvo`) | 30–90 min |
| **fragment explainera z lektorem** w jednej z 8 gramatyk (wykresy jak The Economist, rysowana tablica, 3Blue1Brown, kolaż Vox, prezentacja z premiery, historyjka z postacią, typografia kinetyczna, Kurzgesagt): klip z jednego spec, cue na słowach lektora, 16:9, 9:16, alfa | **`gramatyki-explainera`** (`jarvo skrypt gramatyka`, silnik huashu-art-motion) | 15–40 min |
| **żywy obraz w stylu malarza** (35 stylów: jaskinia, Egipt, mozaika, gotyk, Van Gogh, Klimt, tusz, Hopper, Ghibli, Haring, piksel 8-bit…): karta stylu, scena-wzór do przerobienia, przejście-podpis, odcinki na siatce bitów, 16:9 | **`style-malarskie`** (`jarvo skrypt malarz`, silnik huashu-art-motion) | 30–90 min |
| **film rysowany z lektorem**: jedna ręka rysuje schematy, koloruje i pisze odręcznie, rysunek trafia w słowa lektora; 21 stylów, kamera, ścieranie tablicy, rolka 9:16; lint i audyt silnika | **`film-rysowany`** (`jarvo skrypt rysowany`, silnikjava) | 20 do 60 min |
| **obraz malowany** pędzlem albo na papierze (kredki, pastele, węgiel, ołówek, tusz, akwarela) ze zdjęcia albo motywu z kodu i **film z pracowni** (obraz powstaje pociągnięcie po pociągnięciu) | **`pracownia-malarza`** (`maluj.mjs`, `jarvo skrypt pracownia`, silnikjava) | 10 do 40 min |
| **diorama z klocków w ASCII**: świat 3D z cieniami, woda, światła, najazd kamery, filtr znaków; rolka 9:16 bez lektora | **`voxel-ascii`** (`jarvo skrypt voxel`; pełny render na InstaBox) | 20 do 60 min |
| **strona klienta w filmie**: zrzut 2× z mapą elementów i wycinkami, kolory i kroje marki; kamera przewija z postojami, jedzie po elementach, lupa, zakreślacz, uderzenie; wycinek ląduje w swoim miejscu | HTML wg `references/strona-filmowana.md` (zrzut `jarvo skrypt assety --film`, kamera `/_lib/jarvo/strona.js`) | 30–60 min |
| **ujęcie z karty shotcraft w HTML** (karty rozdane z talii, stos z dociskiem, wiersz wpada w tabelę, wyszukiwarka i klik, tytuł w papierze, licznik bębnowy, cięcia na bit, zwolnienie i stop-klatka, głębia, finał zdjęcie grupowe, reflektor na bohaterze) | HTML wg `references/ujecia.md` (`/_lib/jarvo/ujecia.js`: liczby z kart, bez Remotion) | 20–40 min |
| **UI morph**: jeden kontener przechodzi przez 8–12 stanów produktu, kursor klika, zero cięć, pętla | HTML wg spec `references/jeden-ksztalt.md` (zrzuty z `jarvo skrypt assety`) | 30–60 min |
| animowane wstawki (B-roll) do **nagrania użytkownika**, zgrane ze słowami; przebitka albo przezroczysty panel | **motion-broll** | 20–60 min |
| **cały krótki film** 30–75 s w jednym z 43 stylów kina (keynote, screencast, akwarela, anime, 3D, pixel RPG, miedzioryt, hologram…) | **lemo-opuscar** | 30–60 min, dużo tokenów |
| premiera produktu / keynote tech (ciemny ekran, UI, wielka liczba) | **lemo-opuscar** `dark-keynote`, `living-screencast` | 30–60 min |
| **ręcznie rysowana** ilustracja, timelapse rysowania, film rysunkowy, logo rysujące się samo | **anidoodle** | 15–60 min |
| **postać w akcji** (maskotka, bohater gry, zwierzak z anatomią), efekty jak w grze, low-poly pętla, książeczka; **bez przeglądarki** (najlżejsze dla komputera) | **claude-animation** (Node canvas) | 20–60 min |
| animacja na stronę (hero, maskotka za kursorem, GIF, naklejka), plik HTML offline | **anidoodle** (`emit.mjs`) → `jarvo-web` osadza | 15–40 min |
| muzyka **syntezowana kodem** do dowolnego filmu (bez licencji, bez pobierania) | **anidoodle** `music` → plik do `muzyka` w `jarvo skrypt film` | 10–20 min |
| promo z animowanym tekstem, szybki launch, slajdy | **HyperFrames** (`hyperframes`, `hyperframes-cli`, `slideshow`) | 10–30 min |
| matematyka, algorytmy, wykresy w ruchu (wzór krok po kroku, 3D) | **Manim** (`manim-video` + `references/manimgx.md`: silnik ManimGX, dodatek obrazu `manim`) | 15–40 min; render na CPU 2D ~1,5 s na 1 s 720p30, ~4–5 s na 1 s 1080p60, 3D ~25 s na 1 s |
| **kinowy film produktu** ze strony/aplikacji (prawdziwe screenshoty, ruchy kamery 2.5D, cięcia na bit, dźwięk) | **video-shotcraft** (`$SHOTCRAFT/SKILL.md`, Remotion) | 40–90 min |
| film w **React/Remotion** (klient chce Remotion, komponenty, parametryzowane serie) | **Remotion** (`remotion-best-practices`: router do create, markup, render, maps…) | 20–60 min |
| **animowany wykres / infografika** z prawdziwych danych | `chart-animation`, `animated-infographic` (Remotion) | 15–40 min |
| **żywy schemat**: flota, przepływ zlecenia, architektura, która „działa” (układ stoi, kropki po strzałkach, kroki po kolei); post X / Instagram | **`zywy-schemat`** (live-panel + `jarvo skrypt zywy_schemat`, `jarvo skrypt html_wideo --preset livepanel`) | 20–40 min |
| belka z nazwiskiem, odliczanie (dodatki do nagrań) | `lower-thirds`, `countdown-video` (Remotion) | 10–20 min |
| **animowana typografia** (słowo po słowie, cytat, manifest, tytuł) | `kinetic-typography` (HTML + `jarvo skrypt html_wideo --preset iart`) | 15–30 min |
| opener, promo, plansza, explainer **z wyglądem z marki** (brief stylu wymagany) | **bang-motion** (HTML + `jarvo skrypt html_wideo --preset bang`) | 20–45 min |
| **logo z obrazka → animacja SVG** (intro/outro marki) | **pixel2motion** (HTML/SVG + `jarvo skrypt html_wideo --preset pixel2motion`) | 15–30 min |
| animacja **Lottie** (ikona, loader, belka, logo) na stronę/aplikację albo do filmu | `text-to-lottie` (player Skottie) → JSON dla `jarvo-web`, MP4/MOV: `jarvo skrypt html_wideo lottie` | 10–20 min |

Bez dubli: typografia i promo z tekstem najpierw HyperFrames; Remotion (i iart) gdy klient chce Remotion albo
potrzebny wykres/typografia z gotowego przepisu. Napisy zawsze `napisy` (nie captions z Remotion), chyba że film
jest w Remotion. Każda animacja HTML (iart, bang-motion, pixel2motion, własna z uprzężą `?t=`) → klatki, arkusz
i MP4/MOV przez `jarvo skrypt html_wideo`. Licencja Remotion: darmowa dla osoby i firmy do 3 osób;
większa firma → licencja firmowa (zapisz w RAPORT.md).

Zasada kosztu: lemo-opuscar i pełne filmy anidoodle tylko, gdy karta prosi o styl, „premium” albo film markowy.
Film dłuższy niż 30 s, flagowy, z postacią albo historią: bramki z `references/produkcja-etapami.md`
(przewodnik stylu, lista ujęć, stopklatki, animatic 960×540, próbka najtrudniejszych sekund, dziennik krytyki).
Zwykły reels: `krotki-film` (minuty). Wybór silnika z jednym zdaniem uzasadnienia w RAPORT.md.

## Wspólne prawa (wszystkie silniki)
1. **Klatka = czysta funkcja czasu** (`render(t)`, `draw(ctx, frame)`): bez `Math.random` bez ziarna, bez `Date.now()`,
   bez stanu między klatkami. Każdą klatkę da się wyrenderować osobno i równolegle.
2. **Hak od klatki 0** (coś już się dzieje), kamera w ruchu, co takt/sekundę jakaś zmiana, puenta na końcu.
   Krótko: 20–30 s wygrywa z 60 s „ładnymi”.
3. **Kamera w wektorach, nie w bitmapie**: lemo `camera().apply(g)`, anidoodle `g.push(x, y, s)`, motion-broll `cam` w `SH`.
4. **Prawda w treści:** żadnych zmyślonych liczb, cytatów, wyników; względne słupki albo etykiety z transkrypcji.
5. **Czytelność w ruchu:** tekst jadący w złą stronę czyta się na odwrót. Sprawdź kierunek na pasku klatek.
6. **Przed oddaniem:** arkusz stopklatek co 1–1,5 s + paski klatek co 0,1–0,2 s na kluczowych akcjach (vision;
   HTML i Lottie: `jarvo skrypt html_wideo klatki … --arkusz`), animacja HTML: `jarvo skrypt html_wideo pomiar` pełny i aktualny bez
   błędów (`kontrakt-html.md`, tekst z kanwy przez `__teksty`), bramka narzędzia (anidoodle `gate.mjs`), film po
   silniku zewnętrznym przez `jarvo skrypt montaz napraw`, potem `jarvo skrypt qa_wideo` i `kontrola-wideo` (≥ 85).
7. **Prawa:** tylko assety CC0 / CC BY / OFL; żadnych cudzych marek i postaci; licencje w RAPORT.md.
8. **Zero zakazanych chwytów** (lista „zakazane” w skillu `kontrola-wideo`): tytuł na gradiencie,
   wszystko przez fade, rogi i ramki, glow na UI, cząsteczki bez powodu, przejazd liniowy. Zamiast tego ruch z kierunkiem i masą.
10. **HyperFrames: check przed renderem.** Po każdej zmianie kompozycji `hyperframes check` (lint + walidacja
   w przeglądarce, `--snapshots` na klatki) i render dopiero przy czystym wyniku: według HeyGen mediana 1 render zamiast 2
   i ~połowa kosztu tokenów. Promo z marki: `hyperframes capture <URL> --json`
   (`hyperframes/references/types/launch.md`) albo `jarvo skrypt assety`.
   Kompozycja bez GSAP (sam CSS): `data-no-timeline` na elemencie z `data-composition-id`, inaczej render czeka 45 s
   na oś czasu. `npx hyperframes` ze skilli HyperFrames bierze tę samą przypiętą wersję co `hyperframes` z PATH.
   Od HyperFrames 0.9 wiedza siedzi w skillu `hyperframes`: kontrakt i pętla pracy w SKILL.md, rodzaj filmu
   w `hyperframes/references/types/` (launch, explainer, data, vertical…), napisy `hyperframes/references/captions.md`,
   ruch `hyperframes/references/motion.md`;
   dawnych `product-launch-video`, `faceless-explainer`, `motion-graphics`, `embedded-captions` już nie ma. Skille,
   do których odsyła, a których nie mamy (`/hyperframes-registry`: gotowe bloki z sieci, `/reverse-any-video`,
   `/style-sampling`, `/figma`): budujesz sam z references. „Usage beacon” (`hyperframes events`) i `hyperframes usage`
   niczego nie wysyłają (telemetria wyłączona), więc je pomijasz. Aplikacji HyperFrames (desktop app, Framey,
   `hyperframes open`) ani podglądu Studio nie proponujesz: podgląd to `hyperframes snapshot`, poprawki właściciel robi
   w edytorze HQ (reguła 13).
11. **Za wolno?** `jarvo skrypt krytyka tempo` (przestoje i luki obrazu, zasada tempa) i `puls` pokazują, gdzie film zwalnia; poprawiasz na osi czasu przez `jarvo skrypt retime`
   (`references/retime.md`), nie cięciem MP4.
9. **Pętla krytyki przed oddaniem:** `kontrola-wideo` krok 4a (7 osi 1–10, 3 najgorsze problemy, aż wszystko ≥ 8).
12. **Reżyseria ruchu i usterki renderu:** `motion-design` (kierunek, inscenizacja, ciągłość, easing, timing, słownik
   ruchów, wzorce kompozycji) i `video-lessons` (fonty zastępcze, drżenie tekstu, szwy przejść, CSS na zegarze ściennym,
   WebGL; najpierw odtwórz usterkę, potem napraw przyczynę). Pisane dla aplikacji Remocn Studio, u nas: „Studio”
   i „pipeline” = nasz proces (`rodzaje-filmu` → `scenariusz` → ten skill → `kontrola-wideo`); `design_check` =
   `jarvo skrypt html_wideo pomiar` (animacja HTML) + `jarvo skrypt qa_wideo` i `jarvo skrypt krytyka` (MP4); panel właściwości i schematy (`rules/tunable-text.md`) = u nas
   `parametry.json` + `window.__params` (kontrakt HTML, reguła 7; właściciel stroi je w HQ, **◐ Animacja**); szablony w `motion-design` to wzorce kompozycji z rejestru
   remocn, niczego z niego nie instalujesz. Przykłady w Remotion przenosisz na wybrany silnik (Remotion tylko,
   gdy go wybrałeś: firmy powyżej 3 osób potrzebują licencji Remotion).
13. **Film = projekt edytora:** każdy film z kodu oddajesz jako projekt HQ (`jarvo skrypt projekt z-kodu`, `references/projekt-edytora.md`):
   obraz bez wypalonych napisów, głos i efekty przypięte do obrazu, muzyka osobno, napisy tekstem; film to render
   projektu. Właściciel sam wytnie ujęcie, zdejmie muzykę albo poprawi napis. `z-kodu` zawsze z `--ciecia` na ujęcia
   i przy animacji HTML z `--strona <anim.html>` (teksty i kolory planszy z parametrów: kontrakt HTML, reguła 8);
   poprawka po renderze to `jarvo skrypt projekt popraw-ujecie <film> <id>` (render tylko zakresu strony tego ujęcia, podmiana
   w projekcie, film z projektu) albo `jarvo skrypt projekt podmien <film> <id> --plik ujecie.mp4`; całego filmu drugi raz nie renderujesz.
14. **Długi film z odcinków: najpierw szkielet.** Wspólne stałe (linia gruntu, wzrost postaci, prędkość, paleta),
   interfejs odcinka i czas z osi całego filmu, potem odcinki, także równolegle (`delegate_task`: każdy dostaje
   szkielet, wzorcowe ujęcie i samokontrolę). Zdarzenia liczysz od osi filmu albo początku interakcji, nie „sekundę X
   od wejścia w odcinek”. W huashu tak złożone 24 odcinki od 4 grup skleiły się za pierwszym razem.
15. **Szablon i parametry sprawdzasz na nieprzyjaznych danych:** długi tytuł, liczby ujemne i ułamki, pion, brak
   zrzutu, przezroczyste tło (`parametry.json`, spec gramatyki). Dobry film pokazowy to jeszcze nie dobry szablon:
   z 8 gramatyk huashu po sparametryzowaniu tylko 3 nadawały się wprost.
16. **Bez dokładanych gagów:** ozdoba albo gag fabularny, o który właściciel nie prosił, idzie jako propozycja
   (próbka albo zdanie w RAPORT.md), nie do filmu. Uwaga recenzji „czegoś brakuje” to informacja, nie zgoda.
17. **Wybrana wersja jest zamrożona:** gdy właściciel wybrał wersję, kod, oś czasu, miks i napisy zostają jak są;
   kandydaci i wersja wybrana leżą w `out/wideo/src/<film>/`, poprawki idą do nowej wersji, bez potwierdzenia nic
   nie nadpisujesz.

## Kroki
1. **Rodzaj, brief i format** (`rodzaje-filmu`, `formaty-wideo`): plik rodzaju → `out/wideo/src/BRIEF.md`
   (platforma, długość, cel, jedno przesłanie, CTA, brand kit); silnik z pliku rodzaju albo z tabeli.
2. **Scenariusz** (`scenariusz`): hook, beat sheet sekunda po sekundzie; lektor PL najpierw: film z lektorem =
   `jarvo skrypt film narracja` (pauzy z akapitów, `os_czasu.json` z chwilami po nazwie: `rodzaje-filmu/references/kontrakt-html.md`,
   „Film z lektorem”), krótki tekst = `jarvo skrypt film lektor` → czasy słów; animacje pod te chwile, nie pod wpisane sekundy.
3. **Środowisko:** `jarvo skrypt narzedzia instaluj <motion|lemo|anidoodle|remotion|shotcraft|html|lottie|mg|huashu|silnikjava>`
   (raz; dalej z cache), programy silnika przez `jarvo skrypt narzedzia uruchom <narzędzie> -- <polecenie>`.
   Skill silnika każe coś doinstalować, pobrać przeglądarkę (`npx playwright install`, `npm i puppeteer`) albo
   zaktualizować skille lub program (`remotion-upgrade`, `npx skills add`, `hyperframes skills update`,
   `hyperframes upgrade`)? Nie rób tego: wersje są przypięte, `references/narzedzia.md` mówi, czym to zastąpić.
4. **Look:** jedna–trzy klatki stylu renderowane prawdziwym kodem → obejrzyj (vision), popraw, dopiero potem całość.
   Akceptacja użytkownika tylko przy dużych zleceniach (karta mówi) – inaczej decydujesz sam.
5. **Budowa i render** wg SKILL.md wybranego silnika (i w lemo: `$LIB/AGENTS.md`, `DIRECTOR.md`, `TECHNIQUE.md`, `STYLE.md`).
   - **Scenorys przed renderem całości:** `jarvo skrypt film scenorys out/wideo/src/<film>/os_czasu.json
     [--kompozycja <projekt HyperFrames | strona.html>]` robi klatkę w środku każdego ujęcia lektora (HyperFrames:
     `hyperframes snapshot --at`, strona z kontraktem jarvo: `jarvo skrypt html_wideo klatki`) i arkusze `out/wideo/<katalog
     kompozycji>/scenorys-N.jpg` ze zdaniami lektora i czasem pod klatkami; kompozycja bez lektora daje sceny ze swoich sekcji.
   - Przy dużym zleceniu (karta tak mówi, film flagowy albo dłuższy niż 60 s) scenorys idzie do właściciela przed
     renderem i czekasz na jego akceptację, a przy małym oceniasz go sam (`vision_analyze`) i poprawiasz kompozycję.
6. **Dźwięk osobno:** lektor PL (`jarvo skrypt film`: lokalny Matcha albo Edge TTS), efekty, muzyka (`jarvo skrypt muzyka zrob` zostawia warstwy miksu, lemo `mix.py`
   zapisuje `out/sciezki/`, biblioteka); każda warstwa to osobny plik, nie jeden wypalony miks.
7. **Projekt i napisy:** `jarvo skrypt projekt z-kodu <film> --obraz <obraz bez napisów> --ciecia … --glos/--efekty/--muzyka
   (albo --z-muzyki) --slowa lektor.slowa.json|--napisy film.srt --render` (`references/projekt-edytora.md`); napisy
   lektora nie są wypalane w obraz, tylko leżą w projekcie jako tekst. −14 LUFS liczy `z-kodu`.
8. **Kontrola** (`kontrola-wideo`, `jarvo skrypt kadry obejrzyj <film> --z-kodu`, który woła `jarvo skrypt qa_wideo --z-kodu`), oddanie: link `jarvo skrypt jarvo_link`, miniatura, źródła
   projektu w `out/wideo/src/`, w RAPORT.md „projekt do poprawek: HQ → Wideograf → Wyniki → Edytuj”.

## Definition of Done
- [ ] silnik dobrany do celu i uzasadniony; bramka narzędzia (gdy jest) zaliczona,
- [ ] hak w pierwszych 2 s, zmiana co sekundę, puenta; tekst czytelny w ruchu,
- [ ] zero zmyślonych liczb; assety z licencją w RAPORT.md,
- [ ] film = render projektu edytora (`jarvo skrypt projekt z-kodu`): czysty obraz w ujęciach, dźwięki osobno, napisy tekstem,
- [ ] `jarvo skrypt qa_wideo --z-kodu` bez błędów, `kontrola.json` ≥ 85, źródła projektu w `out/wideo/src/`.
