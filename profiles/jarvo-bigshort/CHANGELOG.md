# Changelog: jarvo-bigshort

## Niewydane
- Ocena okazji od 5/10 wymaga regulaminu organizatora i cytatu warunku (`okazje.py ocen … --regulamin --cytat`), a starsze oceny bez nich mają dopisek „niesprawdzona w regulaminie”.
- Rutyna `bigshort-terminy` czyta też trackery finansowania (`trackery.py`) i wypisuje do `out/trackery-kandydaci.md` kandydatów spoza bazy z datą sprawdzenia, a programów z listy zamkniętej krajów siedziby nie czytam ponownie.
- Poza płatnością i zakupem nic nie czeka na zgodę: groźne polecenie dostaje od razu werdykt strażnika smart, a usunięcie pliku w danych Jarva poza katalogami roboczymi to blokada z radą.
- `browser_*` działa na Chrome z trwałym profilem przeglądarki (logowania zostają między zadaniami), nawigacja zwraca zwartą listę elementów z refami i tekstem, klik, klawisz i Wstecz zwracają widok strony po ustaleniu, a blokada antybotowa mówi wprost: telefon floty, potem `kanban_block`.
- Obraz z narzędzi (zrzut, `shot` telefonu, `vision_analyze`) widzisz od razu jako obraz w wyniku narzędzia, bez osobnego opisu modelu pomocniczego, a wszystkie narzędzia są w zestawie od razu, bez `tool_search`.
- Historia okazji w terminalu i w Mózgu podaje godziny w czasie polskim; baza trzyma UTC.
- Raport dnia `bigshort-terminy`: najlepsze okazje do wzięcia dla każdego projektu i nasze aplikacje w toku.
- Śledzenie aplikacji (`aplikuj`, `etap`, `ustaw`, `notuj`, `historia`), kalendarz `KALENDARZ.md` i `finansowanie.ics`, notatka „kalendarz finansowania” w Mózgu po każdej zmianie bazy i rutyna `bigshort-terminy` o 8:35.
- Nowy agent Bigshort: mapa finansowania, baza okazji `okazje.py` z terminami i oceną dopasowania, inwestorzy, ocena okazji, szkice aplikacji i przegląd terminów.
