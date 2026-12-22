---
name: scenariusz
description: "Scenariusz krótkiego wideo: hook, rytm, tekst lektora."
version: 1.2.1
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [video, script, hook, storytelling, retention]
    related_skills: [hooki, krotki-film, warianty-ab, video, formaty-wideo, sw-premise-theme, sw-scene-craft, sw-dialogue, sw-character-conflict]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-10-05"
---

# Scenariusz krótkiego wideo

Film krótki wygrywa w pierwszych 2 sekundach i przegrywa na każdej zbędnej. Wzorce hooków i struktur z polskimi
przykładami: `references/hooki.md`; metoda (trzy warstwy, 18 taktyk, korpus słów klientów): skill `hooki`.
Film, który coś wyjaśnia (explainer, „wyjaśnij mi filmem”, film z kodu z lektorem): zasady narracji, budżet słów
i kontrola w `references/narracja.md`, tekst w pliku `narracja.txt` dla `jarvo skrypt film narracja`.

## Kiedy użyć
- Przed każdym filmem z lektorem albo tekstem na ekranie (`krotki-film`, `film-z-kodu`, `warianty-ab`).
- Gdy karta daje temat, a nie gotowy tekst.

## Kiedy NIE używać
- Użytkownik dał gotowy tekst: tylko przycięcie do limitu słów i podział na sceny.
- Fakty, liczby, porównania bez źródła: najpierw dane od `jarvo-sherlock` (przez Jarva) albo z karty.

## Wejścia
| Wejście | Wymagane | Jeśli brak |
|---|---|---|
| temat i jedno przesłanie | tak | z karty; kilka przesłań = kilka filmów |
| odbiorca i platforma | tak | 9:16, odbiorca z brand kitu |
| długość | nie | 20–40 s |
| CTA | nie | „zapisz/obserwuj” albo cel z karty |
| brief Sherlocka `fakty.json` | przy explainerze | liczby tylko z WEJŚĆ karty; kopiujesz go do `out/wideo/src/` (sprawdza liczby i daje wymowę) |

## Warsztat (gdy film ma fabułę, postać albo dialog)
Wiedza z `screenwriting/` (McKee, Egri): premisa i jedno przesłanie → `sw-premise-theme`; scena jako zwrot wartości
→ `sw-scene-craft`; dialog, podtekst → `sw-dialogue`; bohater i przeciwnik → `sw-character-conflict`. W krótkiej
formie bierz tylko zasady (hak = zwrot wartości, jedna scena = jedna zmiana), nie pełny proces pisania serialu.

## Kroki
1. **Jedno zdanie przesłania** („Widz ma wyjść z przekonaniem, że…”). Nie da się → temat za szeroki, zawęź.
2. **Budżet słów:** krótki film (`jarvo skrypt film render`) długość × 2,5 słowa/s (lektor +0%), 30 s ≈ 70 słów;
   film z narracją (`jarvo skrypt film narracja`, pauzy z akapitów) × 2, 60 s ≈ 120 słów. Hook ≤ 12 słów, scena ≤ 22.
3. **Hook (0–2 s):** wzorzec z `references/hooki.md`, taktyka ze skilla `hooki`; konkret, liczba, konflikt albo
   obietnica; bez „Cześć, dziś…”. Wypisz **trzy warstwy**: obraz pierwszej sekundy, zdanie lektora, tekst ekranowy
   (≤ 5 słów, zrozumiały bez dźwięku). Tekst ekranowy nie powtarza lektora: dokłada stawkę albo wywołuje odbiorcę.
   Są słowa klientów (recenzje, komentarze w karcie, raport Sherlocka)? Hook z ich dosłownego zdania.
4. **Struktura** dobrana do celu (lista, mit→fakt, problem→rozwiązanie, przed→po, historia); 4–8 scen, jedna myśl na scenę,
   każda scena kończy się powodem, żeby oglądać dalej. Sceny 2–3 (do ~15 s) rozwijają przesłankę hooka, nie zaczynają
   listy funkcji.
5. **Obraz do każdej sceny:** co widać (konkretny obiekt i kadr, nie „coś o kawie”), zapytanie stock po angielsku.
6. **CTA** jedno, na końcu (i opcjonalnie wpleciony w połowie przy > 40 s).
7. **Czytanie na głos:** zdania krótkie, bez nawiasów, skrótów i cyfr rzymskich; liczby tak, jak mają być czytane
   („dwa razy”, „30 procent”). Test: `jarvo skrypt film lektor "<hook>" -o out/hook.mp3` → czas hooka ≤ 2,5 s.

## Wyjścia
- `out/wideo/SCENARIUSZ.md`: przesłanie, odbiorca, długość, tabela scen (nr, tekst lektora, tekst ekranowy, obraz,
  zapytanie stock, czas szacowany), CTA, źródła faktów.
- Film z narracją: `out/wideo/src/narracja.txt` (zdanie w linii, akapit = ujęcie) i wynik
  `jarvo skrypt film narracja --sprawdz` bez ostrzeżeń albo z powodem w RAPORT.

## Definition of Done
- [ ] jedno przesłanie; hook ≤ 12 słów i ≤ 2,5 s czytania, trzy warstwy hooka bez powtórzeń,
- [ ] suma słów w budżecie długości; żadna scena > 22 słów,
- [ ] każda scena ma konkretny obraz; liczby i fakty mają źródło,
- [ ] tekst naturalny po polsku (bez kalk i „AI-izmów”), CTA na końcu.
