---
name: daily-brief
description: "Poranny brief: co w toku, co gotowe, jakie decyzje."
version: 1.4.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [fleet, brief, cron, report]
    related_skills: [decision-queue, mission-ledger]
  jarvo:
    agent: jarvo
    autonomy: A0
    reviewed: "2026-11-15"
---

# Poranny brief

Rutyna cron (codziennie, rano). Skrypt `fleet_report.py --mode daily` dał Ci dane z ostatnich 24 h, `numer` briefu
(`B-RRRR-MM-DD`) i `otwarte_decyzje` (pozycje z wcześniejszych briefów bez odpowiedzi właściciela, z numerem i liczbą dni).
Pole `agenci_biznesowi` to po jednej linii na agenta biznesowego (lejek, rutyny, telefon, brand kit) i linia
sesji Kernel, a `szkice_do_zgody` ({agent: numery szkiców}) budzi brief nawet w cichy dzień. Pole `kopalnia` to materiał do jednej rzeczy wartej zbudowania (skill `kopalnia-pomyslow`). Jeśli nic się nie dzieje,
nic nie czeka i właściciel nic nie pisał, skrypt nie budzi modelu. Po wysłaniu briefu skrypt `briefy.py` zapisuje go
w skarbcu (`@@KNOWLEDGE_DIR@@/briefy/<numer>.md`, z tabelą decyzji), więc numeracja pozycji musi być czysta: 1., 2., 3.

## Format
Pisz w języku właściciela. Zacznij od `SEDNO: Brief B-RRRR-MM-DD` i jednego zdania, potem najwyżej 3 punkty `• etykieta: wartość`, a na końcu ponumerowane pytania pod `Czeka na Ciebie:`, jeśli są. Po angielsku użyj `SUMMARY: Brief B-YYYY-MM-DD` i `Waiting for you:`. W obu językach wstaw faktyczny `numer` z danych.

## Zasady
- Najpierw `otwarte_decyzje` (najstarsze na górze), potem nowe z kolejki (skill `decision-queue`). W briefie nie obowiązuje limit pięciu pozycji z pojedynczej wiadomości. Wypisz wszystkie sprawy wymagające decyzji, po jednej na numer;
  pomysły z kopalni pomysłów nie trafiają do briefu (robisz je sam albo zostają w kopalni). Bez decyzji sekcji „Czeka na Ciebie” nie ma.
  Nowa pozycja tylko o sprawie, która nas dotyczy, sprawdzonej w konfigu, kodzie albo skarbcu (skill `decision-queue`).
  Pozycja z wcześniejszego briefu dostaje na końcu jego numer w nawiasie, dokładnie „(z B-RRRR-MM-DD/n)” albo „(from B-YYYY-MM-DD/n)”: skrypt
  zamyka wtedy starą pozycję, a odpowiedź trafi do nowej. Pozycja otwarta ≥ 3 dni: zapytaj, czy jest jeszcze aktualna.
- W „Czeka na Ciebie” tylko sprawy, które może rozstrzygnąć wyłącznie właściciel (płatność, zakup, jego gust albo cel biznesu); własne zasady pracy, poprawki floty i narzędzi oraz pomysły z rekomendacją „tak” robisz sam od razu i wpisujesz jako zrobione w punkt „gotowe”.
- **Agenci biznesowi** (`agenci_biznesowi`, `szkice_do_zgody`): jedno-dwa zdania. Najpierw szkice czekające na zgodę
  z numerami lejka („Sklep: 3 szkice do zgody, L-0002, L-0004, L-0007”); każdy szkic to pozycja w „Czeka na Ciebie”.
  Potem czego brakuje do startu: telefon („brak przydziału”), brand kit, wstrzymana rutyna, lejek nie założony, z jednym
  krokiem dla właściciela. Nic nowego i niczego nie brakuje → bez linii. Linię Kernela podaj tylko, gdy zwiad coś znalazł
  albo jest starszy niż 2 dni.
- Liczby tylko, gdy coś znaczą („3 posty gotowe”, nie „2 karty w statusie running”).
- Bez żargonu tablicy. Bez powtarzania wczorajszego briefu, jeśli nic się nie zmieniło.
- Pisz prosto (po polsku skill `prosty-polski`): tylko potrzebne informacje, strona czynna, zwykłe słowa, ostrzeżenie: najpierw co zrobić.
- Jeśli dane pokazują problem (zablokowane > 1 dnia, awarie), zacznij od niego.
- Skrypt zgłosił błąd → jedna linia: „Nie mogę odczytać tablicy: <błąd>. Sprawdź serwer.” albo „I can’t read the board: <error>. Check the server.”
