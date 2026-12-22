---
name: przejscie-dialogowe
description: "Przejście dialogowe: falstarty, duble, wypełniacze, cisza."
version: 1.0.0
author: "Jarvo (reguły za Forward-Future/scarlet dialogue-pass, MIT)"
license: MIT
metadata:
  hermes:
    tags: [video, editing, dialogue, transcript, retakes, filler, pauses, edl]
    related_skills: [nagranie, przepisy-montazu, clipmaker, kontrola-wideo]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-13"
---

# Przejście dialogowe

Pierwsze cięcie mowy samymi prostymi cięciami: wypowiedź łatwo śledzić, a mówca dalej brzmi jak on sam.
Sens i kolejność wypowiedzi zostają, a dźwięk, kolor, kadr, przebitki i napisy robią kolejne kroki przepisu.
Narzędzie: `jarvo skrypt ciecie` (`plan`, `tekst`, `usun`, `przywroc`, `zloz`, `sprawdz`), a przypadki
trudniejsze i przykłady są w [`references/reguly.md`](references/reguly.md).

## Kiedy użyć
- Każde nagranie mowy przed resztą montażu: krok 4 i 5 skilla `nagranie` oraz pierwszy krok każdego przepisu z `przepisy-montazu`.
- „Wytnij wpadki”, „zostaw czyste podejścia”, „skróć pauzy”, drugie przejście po poprawkach właściciela w zakładce „Mowa” edytora HQ.

## Kiedy NIE używać
- Wybór najlepszych fragmentów z długiego nagrania → `clipmaker` (tu tniesz w obrębie materiału, który zostaje).
- Film z lektora syntetycznego bez nagrania → `krotki-film` (lektor nie ma dubli).

## Kroki
1. **Plan:** `jarvo skrypt ciecie plan <nagranie> -o out/wideo/<film>/edl.json --cisza <próg>
   --wypelniacze`, z progiem ciszy z tabeli tempa niżej.
2. **Cały tekst:** `jarvo skrypt ciecie tekst out/wideo/<film>/edl.json` czytasz od początku do końca, zanim ruszysz pierwszą decyzję.
3. **Decyzje:** każdą decyzję planu i każde miejsce, którego plan nie znalazł, rozstrzygasz według reguł niżej
   (`jarvo skrypt ciecie usun … --slowa A-B --powod "…"`, `jarvo skrypt ciecie przywroc … --decyzja N`).
4. **Złącza:** każdą linię `⚠` audytu złączy na końcu `tekst` rozstrzygasz przed złożeniem.
5. **Spójność:** czytasz tekst po cięciu jeszcze raz jako widz (sekcja „Spójność”).
6. **Złożenie i kontrola:** `jarvo skrypt ciecie zloz` i `jarvo skrypt ciecie sprawdz` jak w skillu `nagranie` (kroki 6 i 7).
7. **Do decyzji:** wątpliwe miejsca wpisujesz do `out/RAPORT.md` w sekcji „Do decyzji” (sekcja „Kiedy pytać właściciela”).

## Tempo według rodzaju
| Rodzaj | `--cisza` | Co zostaje |
|---|---|---|
| gadająca głowa, explainer | 0.5 | oddech 250…400 ms między zdaniami, zmiana tematu bez dodatkowej ciszy |
| podcast, wywiad | 0.8 | 0,2…0,5 s przy zmianie mówcy i po puencie, śmiech, „no”, „jasne” słuchacza |
| tutorial | 0.5 | 0,5…1,5 s po wyniku na ekranie, czekanie bez mowy przyspieszone (`przepisy-montazu`) |
| short, rolka | 0.3 | żadna pauza poza chwilą przed odsłonięciem albo wynikiem |

## Reguły: falstarty i duble
- Porzucony początek wycinasz, gdy następne podejście kończy tę samą myśl.
- Zdanie odwołane i powiedziane jeszcze raz to dubel także po „a nie, czekaj”, więc zostaje wersja poprawiona, a wypada błędna razem z chwilą zauważenia.
- Gdy mówca od razu powtarza całe zdanie, żeby je dokończyć albo doprecyzować, wypada pierwsza próba, a zostaje jej słowo wprowadzające, którego druga nie ma („i tak”, „na przykład”).
- Po „powtórzę to” cofasz się do początku porzuconego podejścia i wycinasz je całe, nie tylko gadanie przed powtórką.
- Z dwóch podejść zwykle wypada pierwsze, chyba że jest wyraźnie lepiej zagrane, a czystsze krawędzie cięcia nie są powodem wyboru.
- Przed złączeniem przez restart w środku zdania sprawdzasz, czy słowa przed nim łączą się gramatycznie z tym, co po nim.
- Powtórzenie dla emfazy, pytanie retoryczne, paralelizm i dwa jednakowe słowa, które należą do zdania, zostają.
- Gdy czystego złącza nie ma, lepsze jest cięcie w ciągłej mowie niż zostawiony kawałek dubla.

## Reguły: wypełniacze, dźwięki i uwagi
- „Yyy” i „eee” wycinasz, gdy zdanie płynie lepiej bez nich, a wypełniacz, który niesie namysł albo trzyma kolejkę w rozmowie, zostaje.
- Westchnienie, kaszel, mlaśnięcie, chrząknięcie i obcy dźwięk (powiadomienie, głos spoza mikrofonu) między zdaniami wypadają razem z ciszą wokół.
- Mruknięcie albo ciche zdanie do siebie lub do montażysty wycinasz z ciszą wokół, a jego treść cytujesz w RAPORT, z prośbą do wykonania, gdy o coś prosi.
- Polecenie do ekipy wycinasz, a zdanie do widza powiedziane pełnym głosem zostaje, nawet gdy zwraca się do montażysty, i robisz to, o co prosi.
- Gotowy hook, powtórzony wstęp albo zapowiedź sponsora powiedziane pełnym głosem między gadaniem przy ustawianiu nigdy nie wypadają bez decyzji właściciela.

## Reguły: cisza i oddech
- Pauza zostaje, gdy coś robi: chwila przed odsłonięciem, reakcja, oddech między dwiema myślami, czas na przeczytanie ekranu.
- Krótkie pauzy mówcy to jego sposób mówienia i zostają takie, jak je powiedział.
- Pauza około sekundy i dłuższa, w której nic się nie dzieje, to martwe powietrze i schodzi do oddechu, który zostawia `plan`.
- Cisza po obu stronach złącza brzmi jak jedna pauza, więc oceniasz ją razem.
- Na kamerze zmiana tematu nie dostaje dodatkowej ciszy, bo jump cut już ją zaznacza.
- Kawałek krótszy niż 1 s między dwoma cięciami brzmi jak jąkanie, więc poszerzasz go w sąsiednią ciszę (`przywroc` pauzy obok) albo wycinasz razem z cięciami, gdy to sam wypełniacz.
- Pisanie, ładowanie i czekanie bez mowy tniesz do chwili, w której pojawia się wynik.

## Spójność
- Obietnice z otwarcia mają w cięciu swoje historie i przykłady, a brakujący kawałek zgłaszasz właścicielowi.
- Pytanie ma swoją odpowiedź, a słowa każdego mówcy grają w całości.
- Kawałek między cięciami jest pełną myślą, bez osieroconego słowa i zdania bez końca.
- Ucięte słowo albo przypadkowy restart zostawiony przez cięcia to praca niedokończona.

## Kiedy pytać właściciela
Pracy nie wstrzymujesz: kończysz cięcie w wersji bezpieczniejszej (słowa zostają), a miejsce z numerami słów,
cytatem i Twoją propozycją wpisujesz do RAPORT w sekcji „Do decyzji”, bo właściciel rozstrzyga je jednym dotknięciem
w zakładce „Mowa”.
- Nie wiesz, czy przeformułowanie to potknięcie, czy zamierzony zwrot.
- Pomyłka może być treścią (historia o błędzie, pokaz naprawy w tutorialu).
- Hook, wstęp albo sponsor nagrany poza kolejnością czeka na miejsce.
- Cięcie zmieniłoby sens: ironia, zastrzeżenie przy tezie, pytanie brzmiące jak teza.
- Wypadłby cały wątek, historia albo przykład, a nie samo potknięcie.
- Brakuje kawałka, który trzeba dograć.

## Wyjścia
- `out/wideo/<film>/edl.json` z powodem przy każdej decyzji, sekcja „Do decyzji” i cytaty uwag mówcy w `out/RAPORT.md`.

## Definition of Done
- [ ] cały tekst przeczytany przed decyzjami i po nich, każdy dubel i każda linia `⚠` rozstrzygnięte,
- [ ] żadne porzucone podejście ani jego kawałek nie zostało przy złączu, żadne zdanie nie straciło sensu,
- [ ] pauzy według tabeli tempa, żaden kawałek krótszy niż 1 s między cięciami bez powodu,
- [ ] `jarvo skrypt ciecie sprawdz`: 0 cięć w słowie i 0 pyknięć, wątpliwości w „Do decyzji”.
