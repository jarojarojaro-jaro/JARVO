---
typ: blad
tagi: [rutyny, przypomnienia, narzedzia, pulpit, telefon]
utworzono: 2026-12-23
zmieniono: 2026-12-23
status: aktualna
zrodlo: "przypomnienie cee562548743 23.12 19:55 do 20:22, wykonanie 7243bf42fbf440e489670e0359c0eec0; X-leady 21.12, 22.12 i 23.12"
sygnatury: [does not exist in this session, no delivery target resolved for deliver=all, ta sesja nie ma terminala]
wystapienia: 4
---
# Rutyna bez narzędzia kończy się jednym zdaniem, nie obejściem

**Gdy rutynie brakuje narzędzia potrzebnego do zadania, ostatnią odpowiedzią jest jedno zdanie do właściciela, czego zabrakło.**

**Objaw:** 23.12 przypomnienie „sprawdź DM” ruszyło punktualnie, ale bez terminala i telefonów; przez 25 minut i 116 wywołań uruchamiało skrypty makrem LibreOffice na pulpicie serwera. X-leady trzy dni z rzędu oddały „brak leadów”, bo sesja nie miała telefonu.

**Przyczyna:** rutyny Jarva miały krótszą listę narzędzi niż rozmowa, a Hermes 1.0.8 po uśpieniu bezczynnego serwera telefonów zabierał sesji jego narzędzia. Cel `all` nie miał podłączonego kanału, więc Hermes zapisał `delivery_failed`, choć panel wpisał wynik do rozmowy.

**Jak poprawnie:** rutyna założona w rozmowie dostaje narzędzia tej rozmowy i oddaje w niej wynik, więc przy zakładaniu podajesz tylko polecenie, nazwę i termin. Gdy wynik zakładania ma `uwaga`, od razu zmieniasz polecenie przez `cronjob_manage` update albo mówisz właścicielowi, czego brakuje. Pulpitem steruje tylko sesja, która ma terminal.

## Powiązane
- hub: [[bledy/_hub-bledy|Księga błędów]]
- [[bledy/ekran komputera zajęty przez inną kartę|Ekran Komputera zajęty przez inną kartę]]
- [[bledy/nie proś właściciela o to, co zrobisz sam|Nie proś właściciela o to, co zrobisz sam]]
- [[fleet/lekcje|Księga lekcji floty]]
