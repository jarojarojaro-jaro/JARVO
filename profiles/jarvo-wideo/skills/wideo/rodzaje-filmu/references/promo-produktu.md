# Promo produktu

Sprzedaje produkt cyfrowy albo fizyczny: premiera, reklama aplikacji, strony, funkcji; keynote, demo UI.
Nie to: jak działa zjawisko → `explainer.md`; samo logo → `logo-intro.md`; nagranie ekranu użytkownika → `nagranie`.

## Wynik
- 15–30 s social (9:16, 1:1, 4:5 naraz), 30–60 s strona i YouTube (16:9); muzyka ~120 BPM, cięcia na bitach.
- Prawdziwe UI i dane produktu, logo i CTA na końcu; opcjonalnie lektor PL + napisy.

## Silnik
| Materiał | Silnik |
|---|---|
| strona albo aplikacja klienta (screenshoty, ruch kamery 2.5D, cięcia na bit, dźwięk) | `video-shotcraft` |
| UI jako jedna forma, która się przekształca (przycisk → loader → karta…) | własny HTML (`kontrakt-html.md`) + spec „jeden kształt” (skill `film-z-kodu`, `jeden-ksztalt.md`) |
| ciemny keynote, wielka liczba, living screencast | `lemo-opuscar` (`dark-keynote`, `living-screencast`) |
| przegląd parametrów produktu z częściami (skan w hologram, ramki celownika, liczby „dokręcają się” do wartości), ekran targowy | `lemo-opuscar` `hologram-hud` |
| miejsce, szlak, wydarzenie, seria plakatów (płaskie farby sitodruku, warstwa po warstwie) | `lemo-opuscar` `silkscreen-poster` |
| szybko, tekst + obrazy produktu | HyperFrames (`hyperframes/references/types/launch.md`; strona: `hyperframes capture <URL> --json`) |
| produkt fizyczny w 3D | `scena-3d.md` |

## Struktura
| 30 s | Scena |
|---|---|
| 0–2 | **Hak:** wynik, liczba albo ból („3 godziny raportu → 30 sekund”) |
| 2–7 | **Problem** w jednym obrazie |
| 7–22 | **3 funkcje = 3 akcje** w prawdziwym UI (kursor klika, pisze, przeciąga); jedna funkcja na 4–5 s |
| 22–27 | **Dowód:** liczba użytkowników, ocena, cytat klienta (tylko prawdziwe, z karty) |
| 27–30 | **Logo + CTA** (adres, „pobierz”), ostatnia klatka czytelna jako miniatura |

## Rzemiosło
- Decyzje ruchu (krzywa, czas, właściwość) wg `animate`; gotowe ujęcia sprawdź wg `review-animations`.
- Siatka BPM: co takt coś się dzieje; ważne zmiany na mocnych bitach, drop = najmocniejsza funkcja.
- „Jedna forma, bez cięć”: kolejne stany UI to ten sam element zmieniający rozmiar, promień i kolor; treść wchodzi
  po rozpoczęciu przemiany i znika przed następną (tekst nigdy się nie nakłada).
- Sprężyny z małym przerzutem (nie gumowe); krótki blur przy zmianie treści; kamera przybliża, żeby stan wypełniał kadr.
- Akcent (kolor marki) przenosi element, a nie przejście z czerni; kursor prowadzi oko. Pętla: ostatnia klatka = pierwsza.
- **Wygląda drogo, gdy:** nic nie zanika, tylko zmienia kształt; każda scena rośnie z poprzedniej (bez cięć);
  coś dzieje się na każdym bicie; ruch w charakterze marki (`ruch-i-kompozycja.md`; „odbój” nie w `zaufanie`),
  ważna rzecz po wylądowaniu stoi ≥ 1 s; kamera robi jeden ruch naraz;
  **dźwięk na każdym kliknięciu i świście**: syntezowany z osi czasu (`sound.mjs`, skill `lektor-i-dzwiek`: click, pop,
  whoosh, tick z wariacją `pitch`) albo biblioteka marki / Mixkit / Pixabay (tylko darmowa licencja sprawdzona
  na stronie pliku; link i licencja w RAPORT, zasady w `lektor-i-dzwiek`).
- **Styl domyślny** (gdy marka nie mówi inaczej): 2D, ciepła biel tła, czarny UI, jeden kolor akcentu, jeden czysty
  font (Geist albo Inter); bez 3D, ciemnego motywu, poświat, cząsteczek i przenikań. Keynote Apple, nie trailer gry.
- **Prawdziwe ekrany, twardo:** najpierw `jarvo skrypt assety <URL> --film [--podstrony /cennik]`:
  zrzuty, logo, fonty, marka (`marka.css`: kolory, kroje, rogi) i strona w 2× z wycinkami (`film-z-kodu`,
  `references/strona-filmowana.md`); w RAPORT co masz i czego brak. Animujesz te zrzuty w kolorach marki. **Nigdy
  nie rysujesz UI z wyobraźni**; aplikacja za logowaniem → zrzuty od klienta. Dane w UI z produktu, nie „Lorem”.

## Brief (`out/wideo/src/BRIEF.md`)
```
Produkt, URL, jedna obietnica (≤ 8 słów):          Odbiorca i platforma:
Stany UI (8–12), które opowiadają historię, i dane w każdym:
Marka: kolory, fonty, akcent, logo (pliki z brand kitu):
Muzyka (BPM, licencja) i siatka: co na którym takcie:
Formaty i długości:                                 CTA:
```

## Pułapki
- Generyczny mockup telefonu z wymyślonymi ekranami; logotypy klientów albo oceny bez prawa i źródła.
- Pięć funkcji w 15 s; tekst mniejszy niż ~4% wysokości kadru; CTA w strefie interfejsu platformy.
- Płatne API (Runway, generatory wideo) bez zgody i limitu z karty.

## Kontrola
- Arkusz: 1 klatka na każdy stan UI; każda funkcja czytelna bez dźwięku; nic nie wchodzi w strefy UI (`jarvo skrypt qa_wideo --arkusz`).
- Liczby i nazwy zgodne z produktem; logo w proporcjach i kolorach z brand kitu; wszystkie formaty wyrenderowane.
- Licencja Remotion (shotcraft) i muzyki w RAPORT.

## Inspiracje
`jarvo skrypt inspiracje promo-produktu --ile 3` (albo `--szukaj keynote`); karty ujęć: `jarvo skrypt inspiracje ujecia --kategoria wejscie-ui`, a karta „u nas: ujecia.js” to ujęcie w HTML (`film-z-kodu/references/ujecia.md`).
