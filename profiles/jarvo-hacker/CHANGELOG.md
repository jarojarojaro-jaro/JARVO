# Changelog: jarvo-hacker

## Niewydane
- Ocena hackathonu od 5/10 wymaga regulaminu organizatora i cytatu warunku (`hackatony.py ocen … --regulamin --cytat`), a starsze oceny bez nich mają dopisek „niesprawdzona w regulaminie”.
- Poza płatnością i zakupem nic nie czeka na zgodę: groźne polecenie dostaje od razu werdykt strażnika smart, a usunięcie pliku w danych Jarva poza katalogami roboczymi to blokada z radą.
- `browser_*` działa na Chrome z trwałym profilem przeglądarki (logowania zostają między zadaniami), nawigacja zwraca zwartą listę elementów z refami i tekstem, klik, klawisz i Wstecz zwracają widok strony po ustaleniu, a blokada antybotowa mówi wprost: telefon floty, potem `kanban_block`.
- Telefon `first` prowadzisz skillem `telefon` narzędziami `mcp__phone__*` (surowe adb do ekranu strażnik odrzuca, gdy ciało PhoneUse odpowiada), a MAPA mówi o nim zgodnie z przydziałem.
- Obraz z narzędzi (zrzut, `shot` telefonu, `vision_analyze`) widzisz od razu jako obraz w wyniku narzędzia, bez osobnego opisu modelu pomocniczego, a wszystkie narzędzia są w zestawie od razu, bez `tool_search`.
- Raport, terminy, eksport i notatka w Mózgu podają godziny w czasie polskim; baza trzyma UTC.
- `agregatory.py` codziennie czyta 13 agregatorów (m.in. Hackathon Radar, AIHackathon.app, WhatDaHack.pl, Zindi, Superteam Earn, AllHackathons, Tatum), łączy powtórki, porównuje z bazą i daje tabelę spoza bazy od 5000 USD z prawami do kodu L1 do L4; liczby dla właściciela Hacker bierze z niego.
- Ocena hackathonu bierze poziom praw do kodu L1 do L4 z `out/ZRODLA.md` jako trop do cytatu z regulaminu, a przy L4 nie używa kodu Enigmy (skill `ocena-hackatonu` 1.1.0).
- Rutyna `hacker-terminy` codziennie szuka nowych hackathonów i raportuje najlepsze do wzięcia; gdy w czymś startujemy, przypomina nasz następny krok.
- Śledzenie udziału i historii (`ustaw`, `notuj`, `historia`), a notatka „kalendarz hackathonów” w Mózgu odświeża się po każdej zmianie bazy i co rano.
- Kalendarz hackathonów: `out/KALENDARZ.md` i `out/hackatony.ics` z etapami i naszymi kamieniami.
- Nowy agent Hacker: radar hackathonów, baza `hackatony.py` z terminami w UTC i zasadami, ocena wartości, plan pod jury, budowa projektu, zgłoszenie i retrospektywa.
