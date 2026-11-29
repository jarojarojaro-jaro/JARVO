---
name: lista-wyboru
description: "Lista do wyboru: plan, różne modele z wielu sklepów, stempel"
version: 1.0.0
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
   --kategorie "longsleeve,koszulka,bluza,spodenki,spodnie" --zrodla "Zalando,Zalando Lounge,inne" --min-zrodel 5`.
   „Inne sklepy” z zamówienia to `inne` w źródłach i więcej sklepów w `--min-zrodel`.
2. **Sklepy jak człowiek.** Każdy sklep przeglądasz w Komputerze (`praca-na-ekranie`): kategoria, filtry rozmiaru
   i materiału, przewijanie wyników, karta produktu. Dostępność rozmiaru i skład czytasz na karcie produktu, nie
   z JSON strony. Kilka sklepów naraz dajesz podagentom `delegate_task` (do 3), każdy oddaje plik JSONL z pozycjami.
3. **Pozycja = model w sklepie.** `python3 "$L" dodaj --kategoria … --sklep … --model … --link … --cena … --sklad …
   --rozmiar … --kolor …` albo wiele naraz `dodaj --z-pliku <plik.jsonl>`. Kolor i rozmiar to warianty tej samej
   pozycji: skrypt dopisuje je do modelu, nie liczy osobno. `--model` to nazwa modelu bez koloru.
4. **Sprawdzenie.** `python3 "$L" sprawdz` drukuje tabelę: liczba różnych modeli, każda kategoria, każde źródło
   nazwane w zamówieniu, liczba sklepów, jeden sklep najwyżej na połowie pozycji, działający link każdej pozycji.
   Każde BRAK uzupełniasz w sklepach i sprawdzasz znowu. Sklep, który odpowiada skryptom 403 (np. Zalando), otwierasz
   w Komputerze i dodajesz tę pozycję jeszcze raz z `--widziane`.
5. **Wynik.** `python3 "$L" wynik` drukuje listę po kategoriach i stempel „Lista sprawdzona: N pozycji, M sklepów,
   kategorie: …”. Odpowiedź do właściciela to ten wynik w całości, ze stemplem i linkami; dopiero pod nim jedno
   zdanie rekomendacji.

## Źródło niedostępne
Źródło z zamówienia, którego naprawdę nie da się przejrzeć (wymaga zaproszenia, strona nie działa), zapisujesz
`python3 "$L" pomin --zrodlo "<nazwa>" --powod "<co blokuje>"`; powód trafia do wyniku. Liczba kroków, czas ani
długość pracy nie są powodem: skrypt ich nie przyjmie.

## Czego nie robisz
- lista bez `sprawdz` i bez stempla, choćby częściowa „na razie”;
- kolory, rozmiary albo warianty jednego modelu jako osobne pozycje;
- lista prawie z jednego sklepu albo bez kategorii i źródła, które właściciel wymienił;
- dane z JSON strony zamiast oglądania sklepu, link do produktu bez dostępnego rozmiaru z zamówienia.

Panel HQ pilnuje tego sam: odpowiedź z listą bez stempla na zamówienie listy z liczbą opcji dostaje jedno polecenie
dokończenia tym skillem.
