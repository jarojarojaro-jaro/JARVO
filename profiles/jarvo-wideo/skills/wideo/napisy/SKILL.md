---
name: napisy
description: "Napisy PL: z lektora albo transkrypcji, korekta, wypalenie."
version: 1.2.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, captions, subtitles, srt, ass, karaoke]
    related_skills: [krotki-film, nagranie, clipmaker, hyperframes, formaty-wideo]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-13"
---

# Napisy PL

Większość krótkich filmów oglądana jest bez dźwięku, więc napisy są częścią obrazu, nie dodatkiem.
Źródła czasu słów: lektor w `jarvo skrypt film` automatycznie (Edge TTS co do słowa z usługi, lokalny Matcha i Paradee z
Parakeeta) albo transkrypcja Parakeet (`jarvo-stt`).

## Kiedy użyć
- Każdy film z mową. Film z `jarvo skrypt film` ma napisy od razu (`napisy.styl` w planie); ten skill służy nagraniom
  użytkownika, klipom i poprawkom.

## Style
| Styl | Wygląd | Kiedy |
|---|---|---|
| `karaoke` | jedna linia (w pionie do 16 WIELKICH liter), aktywne słowo w kolorze akcentu | TikTok/Reels/Shorts (domyślny) |
| `zwykle` | do 2 linii | LinkedIn, YouTube 16:9, treści eksperckie |
| SRT „miękkie” | plik `.srt` wgrywany na platformę | YouTube, LinkedIn, FB (dostępność, SEO) |

Pozycja domyślna: dół poza strefą opisu i przycisków (9:16: 26% od dołu, nad opisem TikToka; szerszy margines z prawej).
Tekst ekranowy (hook) jest u góry i nie koliduje z napisami.

Zasada: SRT, napisy wypalane i napisy edytora układa jedna funkcja wg zasad Netflix (najwyżej 42 znaki w linii i 2 linie, karaoke jedna, łamanie po znaczeniu bez przyimka ani spójnika na końcu linii, wejście najwyżej 0,25 s od początku słów i wyjście najwyżej 0,5 s po mowie, tempo do 17 znaków/s, co najmniej 0,83 s, przerwa od 2 klatek, a karaoke jeden za drugim bez przerwy, bez przechodzenia przez cięcie), a `jarvo skrypt napisy sprawdz` ma pokazać najwyżej 2% napisów z błędami, przy czym szybsza niż 17 znaków/s mowa jest ostrzeżeniem `szybka_mowa`, nie błędem.

## Kroki
1. **Transkrypcja:** `jarvo skrypt napisy <wideo>` → `<wideo>.srt` (+ `.ass`).
2. **Korekta SRT** (obowiązkowa): nazwy własne i marki (z brand kitu), liczby i jednostki, polskie znaki, wulgaryzmy
   (wyciąć albo wygwiazdkować wg karty), podział na sensowne frazy. Czasów nie ruszam, chyba że linia jest pusta.
3. **Wypalenie:** `jarvo skrypt napisy <wideo> --srt <poprawiony.srt> --wypal [--styl zwykle] [--akcent "#FFD400"]
   [--font-plik <font marki>] [--pozycja srodek] [--male]` → `<wideo>.napisy.mp4`.
   Czasy słów z lektora (`jarvo skrypt film lektor` albo `jarvo skrypt film narracja` → `.slowa.json`): `--slowa <plik>` zamiast `--srt`
   (karaoke co do słowa; podziały `|` z narracji zostają granicami napisów).
4. **Kontrola:** `jarvo skrypt napisy sprawdz <wideo>.srt [--edl edl.json]` (po `jarvo skrypt ciecie`: `jarvo skrypt napisy sprawdz edl.json -o
   <film>.srt` układa i sprawdza napisy gotowego filmu) → odsetek i powody błędów; potem `jarvo skrypt qa_wideo <wynik>
   --arkusz out/wideo/qa-napisy.jpg` → `vision_analyze`: czytelność na telefonie, brak kolizji ze strefami UI
   (czerwone pola na arkuszu), polskie znaki renderują się poprawnie.
5. **Przekład:** `jarvo skrypt napisy tlumaczenie <oryginał.srt> <przekład.txt> --glosariusz terminy.json -o <przekład.srt>`
   (przekład napis po napisie, terminy z glosariusza w odpowiedniku ustalonym raz na projekt).

## Wyjścia
- `<wideo>.napisy.mp4`, poprawiony `.srt` (do wgrania na platformę), `.ass` (styl, do poprawek).

## Definition of Done
- [ ] SRT poprawiony ręcznie: zero błędów w nazwach własnych, liczbach i polskich znakach,
- [ ] napisy czytelne na telefonie (kontrast, obrys), poza strefami UI, bez emoji,
- [ ] zsynchronizowane z mową (przesunięcie < 0,3 s na arkuszu i w szkicu).
