# Przepis: podcast i wywiad

Rozmowa dwóch i więcej osób z jednej albo kilku kamer i mikrofonów. Źródło: za Forward-Future/scarlet
`skills/podcast`, `skills/multi-cam` i `skills/split-edits` (MIT, © 2026 Matthew Berman and Scarlet contributors,
commit `80c117b`); tekst własny po polsku, narzędzia nasze.

## Kolejność
1. Synchronizacja kamer i mikrofonów, zanim cokolwiek wytniesz.
2. Przejście dialogowe w rytmie rozmowy (`przejscie-dialogowe`, `--cisza 0.8`).
3. Dźwięk osobno dla każdego mikrofonu, potem jedna głośność dla wszystkich.
4. Kamera za myślą rozmowy z cięciami J i L.
5. Belki z nazwiskiem przy pierwszym pojawieniu się, przebitki tylko tam, gdzie mówcy o czymś konkretnym mówią.
6. Dopasowanie koloru kamer, przejścia tylko na zmianie części, rozdziału albo przy sponsorze.

## Synchronizacja
- Każda kamera i każdy mikrofon dostaje transkrypcję (`jarvo skrypt montaz transkrypcja <plik>`), a przesunięcie pliku to różnica czasu tego samego wyraźnego słowa (najlepiej klaśnięcia albo pierwszego słowa po ciszy) w obu plikach.
- Przesunięcie sprawdzasz w trzech miejscach, na początku, w środku i na końcu, bo różnica rosnąca w czasie znaczy dryf zegara kamery i trzeba ją rozbić na odcinki.
- Kamera bez dźwięku i bez wspólnego punktu potrzebuje od właściciela chwili synchronizacji (klaps, gest), więc wpisujesz ją do „Do decyzji”.
- Słychać tylko czyste mikrofony: dźwięk kamer wyciszasz (`jarvo skrypt projekt dodaj-audio <film> <mikrofon> --od <przesunięcie> --wycisz-film`, a pojedynczy klip `jarvo skrypt projekt dzwiek <film> <id> --wycisz`).
- Usta zgadzają się z głosem na każdej kamerze w trzech miejscach, a dryf ponad pół klatki poprawiasz przed cięciem.
- Która kamera i który mikrofon należy do którego mówcy, ustalasz z ruchu ust (`jarvo skrypt twarze usta <kamera> --odcinki od-do`) i z arkusza klatek, gdy dwie kamery wyglądają podobnie albo twarz jest z profilu.
- Nagranie z jednej kamery albo jednego planu ogólnego to wywiad z jednej kamery: bez przełączania kamer, z zbliżeniami jak w `gadajaca-glowa.md`.

## Rytm rozmowy
- Podcast ma brzmieć jak ludzie, którzy rozmawiają, nigdy jak pocięty monolog.
- Zostają prawdziwe śmiechy, krótkie chwile namysłu, przytaknięcia („tak”, „jasne”) i reakcja jednej osoby, gdy druga kończy zdanie.
- Wypadają gadanie przed startem, próba mikrofonu, klaśnięcie, długie niezręczne zawieszenia, falstarty, powtórzone pytania i dygresje, które mówcy sami restartują albo każą wyciąć.
- Między mówcami i po puencie zostaje 0,2…0,5 s, a zdań nie dosuwasz krawędź w krawędź.
- Przy kilku otwartych mikrofonach w jednym pokoju cięcie jednego mówcy nie ucina końcówki śmiechu albo słowa drugiego.

## Dźwięk wielu mówców
- `jarvo skrypt montaz glos` osobno dla każdego mikrofonu z jego własnym poziomem tła, bo goście nagrywają na różnym sprzęcie i w różnych pokojach.
- Potem jedna głośność dla wszystkich: nikt nie wymaga podgłaśniania i żaden śmiech nie wymaga ściszania (`jarvo skrypt montaz glosnosc --lufs -14`, a w projekcie `jarvo skrypt projekt glos <film> --wszystkie`).
- Muzyka wstępu i zakończenia gra pełno, gdy nikt nie mówi, i cichnie pod mową (`jarvo skrypt projekt sciszanie <film>`).

## Kamera za myślą
- Na otwarciu, po przerwie, przy przekrzykiwaniu i wspólnym śmiechu stoi plan ogólny albo ujęcie dwóch osób.
- Kamera zostaje na mówiącym przez całą jego myśl i nie skacze na jednowyrazowe wtrącenia słuchacza.
- Większość ujęć trzyma 4…12 s (krócej w szybkiej wymianie, dłużej w historii), a ujęcie krótsze niż sekunda nie istnieje.
- W długiej odpowiedzi od czasu do czasu wchodzi reakcja słuchacza (kiwnięcie, uśmiech), bez odbierania uwagi mówcy.
- Plan ogólny wraca przy zmianie tematu, przy wstępie i zakończeniu i gdy ktoś wskazuje drugą osobę.
- Szybka debata i klip na social tną szybciej, spokojny długi wywiad trzyma dłużej i częściej zostaje na reakcji.
- Przełączenie kamery robisz w projekcie edytora: `jarvo skrypt projekt tnij <film> <id> --w <chwila>` i ujęcie drugiej kamery `jarvo skrypt projekt dodaj-klip <film> <kamera> --od <czas źródła> --do <czas źródła> --pozycja <N>` z wyciszonym dźwiękiem.
- W pionie dwie osoby w szybkiej wymianie stoją jedna nad drugą (`jarvo skrypt dwa_ekrany A.mp4 B.mp4 -o out/wideo/<film>/wymiana.mp4 --uklad gora-dol --format 9:16`), a historia albo puenta jednej osoby idzie na pełny kadr.

## Cięcia J i L
- Cięcie J: głos następnego mówcy zaczyna się około 0,25 s (6…8 klatek) przed jego obrazem, więc widz słyszy, a potem widzi, kto mówi.
- Cięcie L: zdanie gra dalej 0,5…1 s na twarzy słuchacza, żeby widz zobaczył, jak puenta albo zaskoczenie do niego dociera.
- J i L działają dlatego, że głos leży na osobnych elementach audio mikrofonów, a obraz przełączasz w innym miejscu niż zmianę mówcy.
- Krawędź przesuniętego dźwięku leży zawsze w przerwie między słowami, nigdy w słowie.
- Prosty zostaje jump cut w ujęciu jednej osoby, cięcie na mocnym uderzeniu albo puencie oraz cięcie, w którym przesunięty dźwięk przywróciłby wycięte słowa.
- J i L dajesz tam, gdzie pomagają, a nie na każdym złączu, bo montaż z samych przesunięć rozmywa każdą zmianę ujęcia.
- W nagraniu z jednej kamery, w którym dźwięk jest w klipie, przesunięcie robisz po `jarvo skrypt projekt wyodrebnij <film> <id>` (dźwięk klipu jako osobne audio).

## Belki z nazwiskiem i przebitki
- Przy pierwszym pojawieniu się każdej osoby belka z imieniem i nazwiskiem, a rola tylko z wstępu albo notatek właściciela: `jarvo skrypt projekt dodaj-tekst <film> "Imię Nazwisko" --start S --koniec S+4.5 --styl box --y 0.82`.
- Belka stoi 4…5 s, daleko od twarzy, a pisownię sprawdzasz z transkrypcją i notatkami.
- Przebitka tylko wtedy, gdy mówcy mówią o konkretnym klipie, zdjęciu, wykresie, artykule albo produkcie, który widz zyskuje, widząc go, a brakujący materiał idzie do RAPORT jako prośba.
- Rozmowy nie zasypujesz slajdami ani dekoracją.

## Kolor i przejścia
- `jarvo skrypt kolor dopasuj` wyrównuje naświetlenie, kontrast i skórę między kamerami, bo cięcie z ciepłej na zimną kamerę wyrywa widza z rozmowy.
- Każde przełączenie kamery i każde złącze w rozmowie to zwykłe cięcie, a przejście tylko przy zmianie części, wstępie, zakończeniu albo powrocie ze sponsora.

## Przed oddaniem
- Początek, kilka zmian mówcy, przerwy na rozdział i zakończenie obejrzane i odsłuchane.
- Każda kamera zgadza się z czystymi mikrofonami, a dźwięk kamer nigdzie nie przecieka.
- Każdy mówca ma równą, naturalną głośność, bez uciętych sylab i urwanego tła na cięciach.
- Przełączenia idą za myślą, bez mignięć krótszych niż sekunda i z dopasowanym kolorem.
- Belki mają poprawną pisownię, nie leżą na twarzach i nie znikają nagle przed cięciem.
