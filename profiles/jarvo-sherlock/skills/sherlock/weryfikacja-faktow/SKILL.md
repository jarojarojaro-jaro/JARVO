---
name: weryfikacja-faktow
description: "Fact-check: twierdzenie → źródła pierwotne → werdykt."
version: 1.1.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [research, fact-checking, verification, sources]
    related_skills: [metoda-sherlocka, cytowania, raport-sledztwa]
  jarvo:
    agent: jarvo-sherlock
    autonomy: A1
    reviewed: "2026-10-03"
---

# Weryfikacja faktów

Dla każdego **kluczowego** twierdzenia (od którego zależy odpowiedź albo decyzja użytkownika).

## Tabela twierdzeń
Prowadź `notes/twierdzenia.md`:

| # | Twierdzenie (dosłownie) | Źródła [n] z rejestru | Pierwotne? | Data | Werdykt | Pewność |
|---|---|---|---|---|---|---|

Werdykty: **potwierdzone** · **częściowo** (z doprecyzowaniem) · **niepotwierdzone** (brak dowodów) ·
**fałszywe** (dowód przeciw) · **nieaktualne** (było prawdą do <data>).

## Procedura dla jednego twierdzenia
1. **Rozbij** na sprawdzalne elementy: kto, co, kiedy, ile, gdzie.
2. **Źródło pierwotne:** gdzie to pierwszy raz ogłoszono (dokument, rejestr, dane, oficjalny komunikat)?
   Czytaj oryginał (`jarvo skrypt extract`, który od razu rejestruje źródło; PDF → `read_file` albo Docling, jeśli jest;
   wideo → `youtube-content`). Tekst przeczytany poza `jarvo skrypt extract` zapisz i dołącz: `jarvo skrypt sources add <url> --tekst plik.txt`.
3. **Czytanie lateralne:** zamiast wierzyć stronie, sprawdź, co **inni** mówią o niej i o twierdzeniu.
4. **Drugie niezależne źródło:** niezależne = nie cytuje pierwszego i nie jest przedrukiem.
5. **Liczby:** przelicz (procenty, sumy, waluty, jednostki). Sprawdź, czy porównywane okresy są porównywalne.
6. **Cytaty:** znajdź dokładne brzmienie w oryginale, z kontekstem, i dołącz je jako dowód:
   `jarvo skrypt sources quote <n> --text "dokładne słowa"` (odrzuci słowa, których nie ma w zapisanym tekście strony).
   Raport z weryfikacji przechodzi `verify --dowody`, a blok źródeł ma `--styl dowody`.
7. **Aktualność:** data źródła vs data zdarzenia; czy od tego czasu coś się zmieniło?
8. **Zdjęcia/dokumenty:** metadane (`exiftool`), wyszukiwanie obrazem (przeglądarka), archiwum (Wayback) dla zmian na stronach.

## Skala wiarygodności źródeł (tier)
| Tier | Źródła | Waga |
|---|---|---|
| **A** | oficjalne rejestry, akty prawne, dane statystyczne, dokumenty pierwotne firm, recenzowane badania | wysoka |
| **B** | renomowane media i media branżowe z redakcją, raporty z opisaną metodologią | średnio-wysoka |
| **C** | blogi ekspertów z nazwiskiem, fora branżowe, wywiady | niska–średnia, wymaga potwierdzenia |
| **D** | anonimowe, afiliacyjne rankingi, farmy treści, media społecznościowe bez weryfikacji | tylko jako sygnał |

Konflikt interesów (źródło zarabia na twierdzeniu) obniża tier o jeden poziom.
Tier i typ zapisujesz w rejestrze: `jarvo skrypt extract <url> --tier A --type pierwotne` albo `jarvo skrypt sources add <url> --tier … --type …`.
`verify` nie przepuści raportu, który cytuje źródło bez oceny.

## Pewność
- **wysoka:** ≥ 2 niezależne źródła A/B, w tym pierwotne; brak wiarygodnych zaprzeczeń,
- **średnia:** 1 źródło A albo 2 źródła B/C; drobne rozbieżności,
- **niska:** tylko C/D, sprzeczności albo brak źródła pierwotnego.

## Sprzeczności
Nie wybieraj po cichu. Opisz: kto twierdzi co, na jakiej podstawie, komu ufasz bardziej i dlaczego.
