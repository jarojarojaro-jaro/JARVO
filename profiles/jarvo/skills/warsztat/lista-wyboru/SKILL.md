---
name: lista-wyboru
description: "Lista do wyboru: plan, różne modele z wielu sklepów, stempel"
version: 1.1.1
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [shopping, offers, list, compare, browser]
    related_skills: [praca-na-ekranie, dane-z-ekranu]
  jarvo:
    agent: jarvo
    autonomy: A1
    reviewed: "2026-11-29"
---

# Lista do wyboru

Dla każdego zamówienia listy produktów, ofert albo opcji („znajdź 30/40 opcji”, „30-40 ofert”, „kilkanaście
propozycji”). Listę prowadzi skrypt, a właściciel dostaje ją dopiero z jego stemplem:
`L="$HERMES_HOME/skills/warsztat/lista-wyboru/scripts/lista.py"`.

## Kroki
1. **Plan przed szukaniem.** Z zamówienia (także z dopisków i poprawek) wypisz każdą kategorię, każde źródło i każdy
   filtr (rozmiar, materiał, płeć, cena). `python3 "$L" start --zlecenie "<słowa właściciela>" --ile 30-40
   --kategorie "longsleeve,koszulka,bluza,spodenki,spodnie" --zrodla "Zalando,Zalando Lounge,inne"`.
   „Inne sklepy” z zamówienia to `inne` w źródłach, a wtedy lista potrzebuje co najmniej 15 różnych sklepów albo
   grup (niższe `--min-zrodel` skrypt odrzuca). Sklepy jednej grupy (LPP: Reserved, House, Cropp, Mohito, Sinsay;
   Inditex: Zara, Pull&Bear, Bershka, Massimo Dutti, Stradivarius; H&M: H&M, COS, Weekday, & Other Stories, Arket)
   liczą się jako jeden sklep, a jedna grupa ma najwyżej 25% pozycji. Zamówienie o bawełnie daje wymóg co najmniej
   95% bawełny (`--material bawelna --min-procent N` zmienia próg).
2. **Najpierw sklepy, potem produkty.** Wyszukiwaniem zbierasz listę co najmniej 15 sklepów z różnych grup: polskie
   i zagraniczne sklepy z wysyłką do Polski, marki basic, multimarkowe. Potem każdy sklep przeglądasz w Komputerze
   (`praca-na-ekranie`): kategoria, filtry rozmiaru i materiału, przewijanie wyników, karta produktu. Dostępność
   rozmiaru i skład z procentami czytasz na karcie produktu, nie z JSON strony. Kilka sklepów naraz dajesz podagentom
   `delegate_task` (do 3), każdy oddaje plik JSONL z pozycjami. W każdym sklepie najpierw jego filtr materiału
   (np. Zalando `upper_material=pure_cotton`, czyli „100% bawełna”), dział promocji i outlet oraz wielopaki
   (np. 7 longsleeve'ów 100% bawełny za 130 zł), a w wyniku cena za sztukę.
3. **Pozycja = model w sklepie.** `python3 "$L" dodaj --kategoria … --sklep … --model … --link … --cena …
   --sklad "95% bawełna, 5% elastan" --rozmiar … --kolor …` albo wiele naraz `dodaj --z-pliku <plik.jsonl>`. Kolor
   i rozmiar to warianty tej samej pozycji: skrypt dopisuje je do modelu, nie liczy osobno. `--model` to nazwa modelu
   bez koloru. `--sklad` przepisujesz z karty produktu dokładnie, z procentami; skład z nazwy kategorii albo filtra
   („bawełna”, „100% bawełna” z kafelka) to zmyślony wynik.
4. **Sprawdzenie.** `python3 "$L" sprawdz` drukuje tabelę: liczba różnych modeli, każda kategoria, każde źródło
   nazwane w zamówieniu, liczba sklepów i grup, jedna grupa najwyżej na 25% pozycji, działający link każdej pozycji,
   skład potwierdzony. Skrypt szuka składu na stronie produktu: inny procent niż wpisany to „skład nie zgadza się ze
   stroną” i ta pozycja odpada. Sklep, który odpowiada skryptom 403 (np. Zalando) albo nie ma składu w kodzie strony,
   otwierasz w Komputerze, czytasz skład na karcie produktu i dodajesz tę pozycję jeszcze raz z `--widziane`. Każde
   BRAK uzupełniasz w sklepach i sprawdzasz znowu.
5. **Wynik.** `python3 "$L" wynik` drukuje listę po kategoriach i stempel „Lista sprawdzona: N pozycji, M sklepów,
   kategorie: …”. Odpowiedź do właściciela to ten wynik w całości, ze stemplem i linkami; dopiero pod nim jedno
   zdanie rekomendacji.

## Źródło niedostępne
Źródło z zamówienia, którego naprawdę nie da się przejrzeć (wymaga zaproszenia, strona nie działa), zapisujesz
`python3 "$L" pomin --zrodlo "<nazwa>" --powod "<co blokuje>"`; powód trafia do wyniku. Liczba kroków, czas ani
długość pracy nie są powodem: skrypt ich nie przyjmie.

## Czego nie robisz
- lista bez `sprawdz` i bez stempla, choćby częściowa „na razie”, i pozycje wypisywane w trakcie pracy (postęp to
  jedno zdanie z liczbami, cała lista przychodzi raz, w wyniku);
- linie na duże rozmiary (Men Plus, plus size, Big & Tall), gdy zamówienie ich nie chce (`dodaj` je odrzuca);
- kolory, rozmiary albo warianty jednego modelu jako osobne pozycje;
- lista z kilku sklepów jednej grupy (np. same LPP) albo bez kategorii i źródła, które właściciel wymienił;
- skład wpisany z nazwy kategorii albo filtra, bez procentów albo bez przeczytania karty produktu;
- dane z JSON strony zamiast oglądania sklepu, link do produktu bez dostępnego rozmiaru z zamówienia.

Panel HQ pilnuje tego sam: odpowiedź z listą bez stempla na zamówienie listy z liczbą opcji dostaje jedno polecenie
dokończenia tym skillem.
