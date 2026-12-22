# Przepis: gadająca głowa

Jedna osoba mówi do widza: explainer, komentarz, vlog przy biurku. Kroki narzędzi są w skillu `nagranie`, tu stoi to,
co ten rodzaj zmienia. Źródło: za Forward-Future/scarlet `skills/talking-head` i `skills/punch-in` (MIT, © 2026
Matthew Berman and Scarlet contributors, commit `80c117b`), trzy traktowania obrazu za iart-ai/motion-skills
`skills/talking-head-b-roll` (MIT, © 2026 iart.ai, commit `eaa7341`); tekst własny po polsku.

## Tempo i mowa
- Pierwsze zdanie ląduje od razu: cisza przed startem, chrząknięcie i falstart wypadają.
- Przejście dialogowe z `--cisza 0.5`, a krótki oddech zostaje między odrębnymi myślami i przed puentą.
- Uwaga mówcy do montażysty („wytnij to”, „powiem jeszcze raz”) wypada razem z pomyłką, której dotyczy.
- Głos ma się zgadzać z ustami w całym filmie, więc po złożeniu `jarvo skrypt ciecie sprawdz` musi dać dryf poniżej pół klatki.

## Dźwięk
- `jarvo skrypt montaz glos` lekko: pogłos, szum wentylatora i dudnienie mają przestać przeszkadzać, a głos nie może brzmieć na przetworzony.
- Każde zdanie stoi na tej samej głośności (`jarvo skrypt montaz glosnosc --lufs -14`), muzyka tylko gdy jest w projekcie albo w zleceniu.

## Zbliżenia (punch-in)
- Na każdym jump cucie kadr się zmienia, żeby cięcie wyglądało jak nowe ujęcie: `jarvo skrypt montaz kadr … --twarz --edl edl.json --zblizenie 1.1`.
- Zbliżenie przez jump cut to około 110% szerokiego kadru, zdanie z wagą około 120%, a dalej tylko zamierzone duże zbliżenie.
- W środku zdania wystarczy łagodny krok w przód, a powrót do szerokiego kadru przychodzi dopiero na końcu myśli.
- Cięcia blisko siebie dzielą jedno ciasne ujęcie, a po wyciętym długim czekaniu zdanie wchodzi w ciaśniejszym kadrze.
- Na puencie, tezie albo odsłonięciu kadr idzie bliżej i wraca, gdy myśl się kończy.
- Każdy kadr trzyma kilka sekund, bo zbliżenie na każdym zdaniu staje się rytmem, który widz zauważa.
- Odcinek kamery bez przebitki dłuższy niż 8…9 s dostaje krok w przód albo w tył na granicy zdania.
- Oczy stoją na około jednej trzeciej wysokości od góry z odrobiną miejsca po stronie, w którą patrzy mówca, a broda i usta są zawsze w kadrze.
- Kadr liczysz z miejsca twarzy przez cały odcinek, nie z jednej klatki, bo pochylenie wyprowadziłoby twarz z kadru.
- Zmiana kadru wypada na cięciu albo w przerwie między zdaniami, nigdy w środku słowa.
- Powolny najazd 1,0 → 1,08 przez 4…7 s tylko na rzadkie refleksyjne albo napięte zdanie do kamery.
- Po powrocie z przebitki kadr trzyma około 3 s przed zbliżeniem, żeby nie mignąć jednym kadrem i od razu drugim.
- Odjazd tylko po to, żeby za chwilę znów najechać, pomijasz: od razu następny kadr albo spokojna chwila między nimi.
- Zbliżenie nie przekracza szczegółów źródła: 1080p wytrzymuje około 120%, 4K do 200%.
- W projekcie edytora pojedyncze zbliżenie poprawiasz na klipie: `jarvo skrypt projekt kadr <film> <id> --wypelnij --fx <x> --fy <y> --zoom 1.2 --powod "…"`.

## Obraz: osoba, nakładka, przykrycie
Każde zdanie dostaje jedno z trzech traktowań, z jednym zdaniem powodu w planie (`out/wideo/<film>/PLAN.md`).
- **Osoba:** sam obraz mówcy, gdy osoba jest treścią: pierwsze zdanie, opinia, historia, emocja, wezwanie do działania i ostatnie zdanie.
- **Nakładka:** obraz mówcy zostaje, a nad nim słowo klucz, liczba, ikona albo krótka lista, poza twarzą, przy krawędziach albo w górnej lub dolnej trzeciej części.
- **Przykrycie:** pełny kadr grafiki albo przebitki, a głos mówi dalej, gdy zdanie lepiej pokazać niż powiedzieć: liczby, porównania, kroki, działanie rzeczy, produkt, ekran, trzy i więcej części.
- Film zaczyna się i kończy na osobie.
- Odcinek samej osoby dłuższy niż około 8 s przerywasz nakładką albo przykryciem.
- Przykrycie trwa 3…8 s, a między dwoma przykryciami wraca osoba, żeby film nie stał się pokazem slajdów z lektorem.
- Zmiana traktowania wypada na granicy zdania, a odsłonięcie nakładki na słowie, które ilustruje.
- Dwie sceny stykają się bez skrawka osoby między nimi, bo skrawek wygląda jak mignięcie.
- Mniej i wyraźniej jest lepsze niż zmiana na każdym zdaniu.
- Nakładki robisz jako typografię (`typografia-edit`) albo panel z przezroczystością (`film-z-kodu`, silnik motion-broll), przykrycia jako przebitki (`dobor-ujec`, `material-stock`) albo grafikę z kodu.
- Grafika czyta się na telefonie, na jasnym tle, chyba że marka albo temat żyje na ciemnym (terminal, noc, kino).
- Nagranie ekranu w filmie prowadzisz jak w przepisie `tutorial.md` (kadr na to, co mówca pokazuje).

## Przejścia i kolor
- Cięcia w mowie i zbliżenia to zwykłe cięcia, a przejście dostaje tylko prawdziwy rozdział.
- Dobrze naświetlone nagranie z jednej kamery bez zamówionego looku zostaje naturalne (`jarvo skrypt kolor auto`, bez looku).

## Przed oddaniem
- Głos zgadza się z ustami, przy żadnym złączu nie ma podwójnego słowa, uciętej sylaby ani resztki dubla.
- Dźwięk czysty i równy także pod muzyką.
- Zbliżenia kadrują mówcę czysto, bez mignięcia jednego kadru przed przebitką albo po niej.
- Każda nakładka i przykrycie czyta się wyraźnie i wchodzi oraz schodzi razem z mową.
