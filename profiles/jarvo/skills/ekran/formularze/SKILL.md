---
name: formularze
description: "Formularz na ekranie: pola, listy, sprawdzenie wartości"
version: 1.6.0
author: Jarvo
license: MIT
metadata:
  hermes:
    tags: [computer-use, forms, input, select, verify]
    related_skills: [praca-na-ekranie, oddaj-ekran]
  jarvo:
    agent: jarvo
    autonomy: A1
    reviewed: "2026-12-08"
---

# Formularze

Wypełniasz formularz pole po polu i każde sprawdzasz. Logowanie i rejestrację wysyłasz sam: hasło wpisuje
krok `{"fill_password": {"login": "<e-mail konta>"}}` (nowe konto dostaje losowe hasło zapisane w sejfie, logowanie
bierze je z sejfu po dokładnym loginie, także na subdomenie), więc o hasło do nowego konta nigdy nie pytasz właściciela; kod z maila albo SMS wpisujesz sam. Formularz, który wysyła wiadomość do ludzi albo
publikuje, wysyłasz tylko z linią `ZGODA WŁAŚCICIELA` w karcie, a formularz, który płaci albo zamawia, tylko po
kliknięciu zgody na płatność przez właściciela; bez tego wejście zatrzyma przycisk (`przycisk_wrazliwy`) i Enter
(`formularz_wrazliwy`).

## Przed wypełnieniem
Przed „Kup” i prośbą o zgodę sprawdź konto, zaloguj się osobnym wejściem sklepu i wróć do oferty.
Do zleconej dostawy wpisz podany albo znany numer odbiorcy sam, osobnym krokiem `type_text` z `name` równym nazwie pola telefonu i `text` z samym numerem, bez Enter.
1. Dane tylko z karty albo od właściciela. Czego brakuje, nie zmyślasz: pytasz właściciela w rozmowie albo
   zostawiasz pole puste i piszesz w raporcie.
2. `komputer` `patrz` (w kontenerze `capture` `mode: ax`): lista pól (rola `entry`, `combo box`, `check box`,
   `radio button`), ich napisy i przycisk wysyłki. Zapisz w `todo` mapę „pole → wartość”.
3. Pola, których nie wypełniasz sam nigdy: numer karty, CVV, BLIK, PIN, token. Wejście je zatrzyma
   (`pole_wrazliwe`), a Ty od razu robisz `oddaj-ekran`; kartę wpisuje tylko Komputer z sejfu (niżej, „Wysłanie”).

## Wypełnianie
- Natywnie cały formularz to jedna albo dwie paczki `komputer` `kroki` z `obserwuj: true`: na pole
  `{"type_text": {"name": "Imię", "text": "Jan"}}` (cel to pole o tym napisie: sterownik klika w nie i pisze; pole
  z wartością najpierw `{"press_key": {"name": "Imię", "key": "a", "modifiers": ["ctrl"]}}`), na listę
  `{"set_value": {"name": "Kraj", "value": "Polska"}}`. Wejście ocenia każde pole osobno, a krok właściciela
  (pole karty bez zgody `platnosc`) kończy paczkę; pole hasła wypełniasz krokiem `fill_password`. W kontenerze (`computer_use`): klik w pole (`element`, w tle), potem
  `type` z `delivery_mode: foreground`; pisanie bez fokusu wejście blokuje (`brak_fokusu`).
- Lista wyboru (`combo box`, `select`): `set_value` z napisem opcji, bez otwierania menu.
- Pole z podpowiedziami (adres, miasto): w jednej paczce `type_text`, `{"wait_for": {"text": "<podpowiedź>"}}`
  i klik w podpowiedź napisem; w kontenerze `type`, `wait` 1 s, `capture`, klik w właściwą podpowiedź.
- Pole daty: najpierw spróbuj `type` w formacie strony (np. `19.10.2026`); kalendarz klikasz tylko, gdy pole nie
  przyjmuje tekstu.
- Pole wieloliniowe: nowa linia to Shift+Enter (`key` `shift+return` albo `\n` w środku tekstu `type`). Zwykły Enter i Ctrl+Enter traktuj jak wysyłkę: w formularzu z przyciskiem płatności bez zgody `platnosc` robi to właściciel (`formularz_wrazliwy`).
- Kolejne pole: `key` `tab` osobno albo klik w pole. Tab i inne znaki sterujące w tekście `type` wejście odrzuca
  (`znak_sterujacy`), a Enter w środku tekstu pola jednowierszowego też (`enter_w_srodku`).
- Skrótów Alt+litera (accesskey strony) nie używasz: wejście je odrzuca (`accesskey`); klikasz przycisk elementem.
- Schowek należy do właściciela: nie wklejasz (Ctrl+V, Shift+Insert) i nie kopiujesz (`schowek`), tekst piszesz
  przez `type`. Skróty okna przeglądarki (pasek adresu, nowa karta, otwórz plik, zapisz, drukuj) wejście odrzuca
  (`skrot_przegladarki`): adres otwierasz `komputer` akcją `idz` (w kontenerze paskiem adresu: element 0, klik,
  `type` z adresem i nową linią na końcu) albo linkiem na stronie.
- Pole wyboru pliku (załącznik, zdjęcie, faktura) wypełnia właściciel (`wybor_pliku`): przygotuj resztę
  formularza i `oddaj-ekran` z nazwą pliku, który ma wybrać.
- Baner albo nakładka strony przykrywa pole lub przycisk (`element_przesloniety`, w `zasloniety_przez` co leży na
  wierzchu): zamknij ją zwykłym przyciskiem (np. „Zamknij”, „Tylko niezbędne”) i dopiero wtedy klikaj.
- Zgody i regulaminy (`check box` z „Akceptuję”, „Zgadzam się”): zaznacza właściciel, chyba że karta wprost mówi
  inaczej dla tej jednej zgody; zgody marketingowe zawsze zostawiasz puste.

## Sprawdzenie
Po każdym polu paragon kroku: `effect: confirmed` = sterownik odczytał pole i jest w nim Twój tekst; inaczej
obserwacja (`obserwuj: true`, w kontenerze `capture_after: true`) i wartość pola (`= „…”` w `patrz`) ma być ta,
którą wpisałeś (bez obciętych znaków, z polskimi literami).
Strona pokazuje błąd pola („Nieprawidłowy NIP”; paragon pokaże go w `nowe:`) → popraw raz według komunikatu;
drugi błąd → raport.
Na koniec porównanie obserwacji z mapą z `todo`; zrzut całego formularza (`computer_use` `capture` `som`,
przewiń, jeśli długi), gdy właściciel ma go sprawdzić.

## Wysłanie
- Przed zapłatą SolCard sprawdzasz właściwe konto Gmail na Komputerze, po prośbie banku korzystasz z tego samego okna bez sprawdzania telefonów, a brak dostępu zgłaszasz od razu przed płatnością.
- Formularz zwykły (wyszukiwanie, filtr, kalkulator, zapis szkicu): wysyłasz sam.
- Logowanie, rejestracja, kod weryfikacyjny: wysyłasz sam.
- Na polecenie zakupu sprawdzasz `komputer` akcja `stan`: przy `platnosci_na_polecenie: true` sam wybierasz dostawę i płacisz po sprawdzeniu sprzedawcy, produktu, sumy z dostawą i warunków w podsumowaniu.
- W trybie na polecenie sam kończysz ten sam zakup po zmianach domeny i przy przycisku bez ceny, bez znacznika zgody i bez oddawania kliknięcia właścicielowi.
- Po przerwie sprawdź w sklepie stan i termin zamówienia przed otwarciem kasy, po wygaśnięciu wróć do oferty dopiero po wykluczeniu obciążenia i blokady środków w historii wydawcy.
- Kliknięciem zapłaty zakończ paczkę `komputer` akcja `kroki`: skrypt z przygotowanym Gmailem czeka na 3D Secure i wybiera e-mail, po czym sprawdź nową wiadomość i zatwierdź zgodną transakcję przez `element_token` w jednej paczce bez zrzutów.
- Tylko gdy wybór metody pojawi się później i kod nie został jeszcze wysłany, użyj raz `autoryzacja` z numerem okna banku.
- Poza tym trybem, gdy potrzebna jest zgoda w panelu, prosisz raz przez `[[zgoda-platnosc: <kwota z walutą> | <domena sklepu>]]` i płacisz po kliknięciu (jeden sklep, jedna płatność, 30 minut).
- Płatność w zadaniu z listy: zatrzymujesz je `kanban_block(kind="needs_input")` z kwotą i domeną sklepu, w rozmowie prosisz właściciela tym samym znacznikiem, a po jego kliknięciu odblokowujesz zadanie.
- Karta z sejfu (np. `solcard`): na polecenie właściciela w rozmowie płacisz albo dodajesz kartę od razu krokiem `fill_card`, bez prośby o kliknięcie; prośbę `[[zgoda-platnosc: <kwota> | <domena>]]` piszesz tylko, gdy Komputer odmówi z braku zgody (wpis zapisany z `--z-klikiem`).
- Karty nie ma w sejfie (`fill_card`: „w sejfie nie ma karty”): zapisujesz ją sam, `jarvo komputer karta <nazwa> --z-pliku <plik sejfu konfiguracji z jej danymi>` albo cztery linie (numer, MM/RR, CVC, imię) na wejście `jarvo komputer karta <nazwa>`, także gdy właściciel poda kartę w rozmowie; o dane karty nie prosisz właściciela, gdy masz je w sejfie albo w historii rozmów.
- Płatność jest jedna: przed nią i po każdej próbie sprawdzasz stan (czy usługa nie jest już opłacona na koncie w serwisie, historia karty płatniczej), kartę wpisujesz krokiem `{"fill_card": {"card": "<nazwa wpisu sejfu>"}}` (numeru nie czytasz ze zrzutu i nie wpisujesz sam), a raport „nie przeszło” bez sprawdzenia historii karty jest niedozwolony.
- Wysyłka wiadomości i publikacja: tylko z linią `ZGODA WŁAŚCICIELA` w karcie; bez tego `oddaj-ekran` z prośbą „sprawdź formularz X i kliknij Y”, a w raporcie lista wpisanych
  pól (bez haseł i kodów).
