---
name: oddaj-ekran
description: "Krok właściciela w Komputerze: płatność, CAPTCHA po próbie"
version: 1.4.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [computer-use, handoff, login, payment, captcha, human-in-the-loop]
    related_skills: [praca-na-ekranie, formularze]
  jarvo:
    agent: jarvo
    autonomy: A1
    reviewed: "2026-11-17"
---

# Oddaj ekran właścicielowi

Kroki właściciela: płatność wymagająca kliknięcia zgody w panelu; wysłanie wiadomości do ludzi,
publikacja i usunięcie konta bez linii `ZGODA WŁAŚCICIELA` w karcie (w rozmowie: bez polecenia właściciela na tę
akcję); okienko „jestem człowiekiem”, które
nie przeszło ani w Komputerze, ani na telefonie floty; wybór pliku z jego dysku. Logowanie, rejestrację, hasło i kod
SMS robisz sam (Ty, Jarvo).
Przygotowujesz wszystko do kroku właściciela i prosisz go dokładnie o ten jeden krok. Właściciel robi go w oknie
Komputera Jarva, a z daleka przyciskiem „Przejmij” (po angielsku „Take over”) w podglądzie Komputera w panelu; potem
klika „Oddaj” („Hand back”). Nie odsyłasz go do innych programów: może ich nie mieć.

## Kiedy
- Wejście Komputera odmówiło z `code: wymaga_czlowieka` (`next_step: ask_owner`).
- Widzisz na ekranie krok z listy wyżej, zanim w niego klikniesz (nie czekaj na odmowę).
- Serwis odmówił automatowi po Twojej próbie (CAPTCHA nie przeszła, „We couldn't verify you're human”, blokada).
  Okienko „jestem człowiekiem” (odmowa `weryfikacja_czlowieka`): najpierw ten sam krok na telefonie floty (MCP
  `phone`, Chrome, to samo konto); dopiero gdy i tam nie przejdzie, krok właściciela, a na
  karcie od razu `kanban_block` z `kind: needs_input` i jednym zdaniem („DataAnnotation: Cloudflare nie przepuszcza
  Komputera ani telefonu, kliknij raz w oknie Komputera (Przejmij w panelu) albo na telefonie”). Nie klikasz okienka drugi raz w Komputerze.
- Przeglądarka Jarva (Komputer natywnie) dokłada kroki właściciela: wybór pliku z jego dysku (`wybor_pliku`)
  i OK w oknie potwierdzenia płatności, zakupu albo wysyłki bez zgody w karcie (`okno_wrazliwe`; Anuluj klikasz
  sam). Prośba jak zawsze: gdzie i co kliknąć albo który plik wybrać (nazwa, nie zawartość).

## Jak
1. `capture` `mode: som`: ekran w stanie gotowym do kroku właściciela (formularz wypełniony, koszyk z sumą).
2. `komputer` akcja `oddaj`, `prosba`: jedno zdanie, gdzie i co kliknąć, bez haseł i danych osobowych.
   Dobrze: „Kliknij Przejmij w podglądzie Komputera w panelu, rozwiąż CAPTCHA na proton.me i kliknij Oddaj”. „Sprawdź koszyk
   (2 produkty, 318 zł) i kliknij Zapłać”. Źle: „Coś się zablokowało”.
3. Okno wraca do Ciebie, gdy właściciel kliknie „Oddaj” albo napisze do Ciebie nową wiadomość.
4. Karta kanbana: `kanban_block` z tym samym zdaniem i `screenshot_path`. Rozmowa w panelu: napisz prośbę
   i dołącz zrzut linią `MEDIA:<pełna ścieżka>`.
5. Po wznowieniu: najpierw `capture` (właściciel mógł zmienić ekran), dopiero potem dalsza praca.

## Nigdy
- Hasła i kodu nie powtarzasz w czacie, pliku ani raporcie. Hasło od właściciela wpisujesz w pole i zapisujesz
  w menedżerze haseł przeglądarki; kod SMS czytasz z telefonu.
- Nie szukasz drogi obok odmowy (punkt zamiast elementu, klawiatura zamiast kliknięcia, inna strona tego samego
  serwisu).
- Z zalogowanej sesji właściciela korzystasz tylko w zakresie zadania.
