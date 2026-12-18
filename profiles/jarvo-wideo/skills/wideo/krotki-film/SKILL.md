---
name: krotki-film
description: "Krótki film z tematu: plan, ujęcia, lektor, napisy, montaż."
version: 1.1.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, shorts, reels, tiktok, faceless, pipeline]
    related_skills: [rodzaje-filmu, scenariusz, material-stock, dobor-ujec, warianty-ab, lektor-i-dzwiek, napisy, wideo-ai, kontrola-wideo, formaty-wideo]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-13"
---

# Krótki film z tematu

Temat albo brief → gotowy film na TikTok, Reels, Shorts (i 16:9, 1:1, 4:5). Pomysł pipeline'u za MoneyPrinterTurbo
(temat → scenariusz → ujęcia → lektor → napisy → muzyka → montaż), implementacja własna: `"$HERMES_HOME/scripts/film.py"`
na FFmpeg i darmowym lektorze (domyślnie lokalny Matcha, głos syntetyczny; Edge TTS do wyboru). Plik planu opisuje
`references/plan.md`.

## Kiedy użyć
- „zrób reelsa / tiktoka / shorta o…”, film promocyjny z tekstem i lektorem, explainer bez nagrań, film z listą faktów.
- Seria filmów z jednego szablonu (ten sam plan, inne teksty).

## Kiedy NIE używać
- Jest surowe nagranie do obróbki → `nagranie`; długi materiał do pocięcia na rolki → `clipmaker`.
- Animacja interfejsu, typografia w ruchu, wykresy, 3D, explainer z animacją → rodzaj z `rodzaje-filmu`
  (plik rodzaju wskazuje silnik z `film-z-kodu`).

## Wejścia
| Wejście | Wymagane | Jeśli brak |
|---|---|---|
| temat, cel, odbiorca, CTA | tak | cel i CTA z karty; brak → rozsądna domyślna nazwana w RAPORT |
| platforma / format | tak | 9:16 dla TikTok/Reels/Shorts (domyślnie) |
| długość | nie | 20–40 s |
| marka (kit), logo, font | dla marki tak | `@@KNOWLEDGE_DIR@@/brands/<marka>/`; `marka.nazwa: Jarvo` nakłada oryginalny znak jarvo.pl i sprawdza jego zgodność w każdym wariancie |
| materiały użytkownika (📎) | nie | stock → AI → plansze |
| głos, muzyka, warianty | nie | Marek, bez muzyki (albo „losowa” z biblioteki), 1 wariant |

## Kroki
1. **Scenariusz** (`scenariusz`): hook ≤ 2 s, 4–8 scen, jedna myśl na scenę, CTA. Zapis `out/wideo/SCENARIUSZ.md`.
   - ✅ Punkt kontrolny: suma słów ≈ długość × 2,5; hook ≤ 12 słów; fakty mają źródło z karty.
2. **Materiał na każdą scenę**, w tej kolejności: pliki użytkownika i kit marki → stock (`material-stock`) →
   generacja AI (`wideo-ai`, płatna) → plansza (`"kolor"` + `tekst_ekranowy`).
3. **Ujęcia obejrzane** (`dobor-ujec`): arkusz kandydatów → `vision_analyze` → wybrane id wpisane jako `stock_id`.
   - ✅ Punkt kontrolny: każde ujęcie pasuje do zdania sceny; zero znaków wodnych, obcych logo i tekstu w kadrze.
4. **Plan** `out/wideo/src/plan.json` (`references/plan.md`), potem `@@PY@@ "$HERMES_HOME/scripts/film.py" sprawdz out/wideo/src/plan.json`.
   - ✅ Punkt kontrolny: `ok: true`; ostrzeżenia o hooku i długości scen rozważone.
5. **Scenorys przed renderem:** `@@PY@@ "$HERMES_HOME/scripts/film.py" scenorys out/wideo/src/plan.json` w kilka sekund,
   bez syntezy lektora i bez kodowania wideo, daje arkusze `out/wideo/<film>/scenorys-N.jpg` (klatka ze środka sceny
   albo z jej `chwila`, pod nią czas, kwestia lektora, tekst ekranowy, źródło ujęcia i uwagi `sprawdz`) oraz `scenorys.json`.
   Przy dużym zleceniu (karta tak mówi, film flagowy albo dłuższy niż 60 s, płatne ujęcia AI) scenorys idzie do
   właściciela (linia `MEDIA:<arkusz>` na arkusz) przed finalnym renderem i czekasz na jego akceptację.
   Przy małym zleceniu oceniasz scenorys sam (`vision_analyze` na każdym arkuszu) i poprawiasz plan przed renderem.
   Scena, na którą płatne ujęcie AI ma dopiero powstać, stoi w scenorysie jako plansza (`kolor`, opis ujęcia w
   `tekst_ekranowy`), a ujęcie generujesz po akceptacji scenorysu.
   - ✅ Punkt kontrolny: każda klatka pasuje do swojej kwestii, hook widać w scenie 1, uwagi pod klatkami poprawione.
6. **Szkic:** `film.py render out/wideo/src/plan.json --szkic`, potem `@@PY@@ "$HERMES_HOME/scripts/kadry.py" obejrzyj
   <szkic> --bez-qa` i `vision_analyze` na jego arkuszach: rytm, czytelność napisów, napisy w czerwonej ramce strefy bezpiecznej.
7. **Finał:** `film.py render out/wideo/src/plan.json` (albo `--format 9:16,16:9`, warianty: `warianty-ab`).
8. **Kontrola** (`kontrola-wideo`, `kadry.py obejrzyj`): `qa` bez błędów, ocena ≥ 85 w `kontrola.json`; poniżej:
   poprawki, najwyżej 2 rundy.
9. **Oddanie:** link do obejrzenia `@@PY@@ "@@REPO_DIR@@/scripts/jarvo_link.py" out/wideo/<film>/`, miniatura linią
   `MEDIA:<ścieżka>`, `out/INDEX.md`, `out/RAPORT.md` (koncepcja, sceny, źródła i licencje z `film.json`, koszty AI).
   Opis posta i hashtagi tylko jako szkic; copy kampanii robi `jarvo-studio`.

## Wyjścia
- `out/wideo/<film>/<film>[-wariant]-<format>.mp4`, `.srt`, `-miniatura.jpg`, `film[-wariant].json`
- `out/wideo/<film>/scenorys[-wariant]-N.jpg` i `scenorys[-wariant].json` (scenorys przed renderem)
- `out/wideo/SCENARIUSZ.md`, `out/wideo/src/plan.json`, `out/wideo/<film>/kontrola.json`, `out/RAPORT.md`

## Definition of Done
- [ ] hook w pierwszych 2 s, jedna myśl na scenę, CTA na końcu (jeśli karta go wymaga),
- [ ] scenorys obejrzany przed finalnym renderem (duże zlecenie: zaakceptowany przez właściciela),
- [ ] każde ujęcie obejrzane i pasujące; źródło i licencja każdego w `film.json`,
- [ ] napisy poprawne (nazwy, liczby, polskie znaki), poza strefami UI,
- [ ] `kadry.py obejrzyj` bez błędów `qa`, −14 LUFS ±2, ocena `kontrola-wideo` ≥ 85,
- [ ] link do obejrzenia i miniatura w raporcie; nic nie opublikowane.

## Wydajność
Cache (`@@JARVO_DIR@@/cache/wideo`): lektor, pobrane ujęcia, sceny po normalizacji. Poprawka jednej sceny renderuje
tylko ją i montaż; warianty współdzielą ujęcia. Porządek na dysku: `film.py cache --starsze-niz 14`.
