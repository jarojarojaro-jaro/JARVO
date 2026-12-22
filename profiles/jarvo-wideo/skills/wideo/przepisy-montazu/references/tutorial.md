# Przepis: tutorial z nagrania ekranu

Lekcja, kodowanie na żywo, instrukcja programu: ekran jest bohaterem, a kamera mówcy otwiera, łączy części i zamyka.
Źródło: za Forward-Future/scarlet `skills/tutorial`, `skills/speed-through-waits` i `skills/frame-screen` (MIT,
© 2026 Matthew Berman and Scarlet contributors, commit `80c117b`); tekst własny po polsku, narzędzia nasze.

## Tempo lekcji
- Widz próbuje nadążyć, więc jasność zawsze wygrywa z szybkością.
- Przejście dialogowe (`--cisza 0.5`) wycina falstarty, powtórzone wyjaśnienia, pomyłki w klikaniu i literówki, które mówca od razu poprawia i nagrywa jeszcze raz, oraz pauzy, w których na ekranie nic się nie zmienia.
- Pomyłka zostaje, gdy mówca celowo uczy, jak ją znaleźć i naprawić.
- Przez kliknięcie, wynik w terminalu, zmianę interfejsu albo pokazanie kodu nie tniesz ciasno: wynik stoi 0,5…1,5 s, żeby widz go przeczytał.
- Ekran, mikrofon i kamera zostają zgrane na każdym cięciu, bo kliknięcie i pisanie muszą trafiać w słowa.

## Przyspieszanie czekania
- Instalację, budowanie, render, ładowanie strony albo generowanie, które widać na ekranie, przyspieszasz zamiast wycinać, bo widz czuje, że czas minął, i widzi, jak przychodzi wynik.
- Czekanie, w którym na ekranie nic się nie zmienia, wycinasz w całości.
- Przyspieszony odcinek trwa na ekranie 2…5 s bez względu na długość, więc długi render jedzie szybciej niż krótka instalacja.
- Przyspieszenie zaczyna się, gdy mówca skończył mówić, i kończy tuż przed wynikiem albo następnym słowem, więc sam wynik gra w normalnym tempie.
- Mowy nigdy nie przyspieszasz: słowa w środku czekania grają 1×, a przyspieszone są odcinki po obu ich stronach.
- Dźwięk przyspieszonego odcinka jest wyciszony, bo szybki stukot klawiatury i szum wentylatora tylko przeszkadzają.
- W projekcie edytora: `jarvo skrypt projekt wytnij <film> --od <oś A> --do <oś B>`, potem `jarvo skrypt projekt dodaj-klip <film> <nagranie> --od <źródło A> --do <źródło B> --tempo 4 --pozycja <N> --powod "przyspieszone czekanie"` i `jarvo skrypt projekt dzwiek <film> <id> --wycisz`.
- Edytor przyspiesza najwyżej 4×, więc czekanie dłuższe niż 16 s skracasz cięciem w środku do ostatnich 8…20 s przed wynikiem, a resztę przyspieszasz.
- Każde przyspieszone czekanie to jedna zmiana z jednym powodem.

## Kadr na to, co robi mówca
- Kadr trzyma panel, w którym dzieje się rzecz, cały, z tytułem, etykietami i przyciskami, a pulpit, pasek zadań, karty przeglądarki, pasek adresu, inne okna i powiadomienia zostają poza kadrem.
- Gdy mówca czyta albo pokazuje tekst (kod, wpis, odpowiedź), ten fragment wypełnia kadr tak, że czyta się go w rozmiarze filmu.
- Tekst do przeczytania ma co najmniej 2,5% wysokości kadru (około 27 px w 1080p), a ciaśniej kadr się nie zbliża, bo traci otoczenie i ostrość.
- Kadr idzie za tym, co mówca mówi i gdzie dzieje się akcja, nie za drganiem kursora.
- Gdy ekran zmienia się na coś nowego (karta, strona, demo), kadr tnie razem z nim.
- Kadr trzyma co najmniej 2 s, a gdy mówca dotyka kilku rzeczy szybciej, stoi kadr na tyle szeroki, żeby objąć je wszystkie.
- Nowy kadr, który pokazuje prawie to samo trochę większe albo przesunięte, pomijasz, bo mała zmiana wygląda jak drgnięcie, nie decyzja.
- Jump cut na ekranie nie wymaga nowego kadru.
- Szerzej tylko wtedy, gdy widz musi zobaczyć dwie rzeczy naraz, na przykład polecenie i jego wynik.
- Kadr zawsze wypełnia film, bez pustego tła obok.
- W projekcie edytora kadr zmienia się na cięciu: `jarvo skrypt projekt tnij <film> <id> --w <chwila zmiany>`, potem `jarvo skrypt projekt kadr <film> <id> --wypelnij --fx <środek x> --fy <środek y> --zoom <1…3> --powod "kadr na …"`.
- Płynny najazd na fragment tego samego ekranu robisz w ujęciu z kodu (`wzory-ruchu.md`, „Zoom na ekran”), bo kadr klipu w edytorze jest stały.
- Środek kadru i powiększenie mierzysz na klatce (`jarvo skrypt kadry arkusz`, `vision_analyze`): `fx`, `fy` to środek panelu, a powiększenie to szerokość kadru przez szerokość panelu.

## Kamera mówcy
- Kamera nagrana w rogu ekranu zostaje w jednym rogu i w jednym rozmiarze, a kadr ekranu omija ją tak, żeby nie zasłaniała kodu, przycisków ani wyniku.
- Pełny kadr kamery otwiera lekcję, wraca przy krótkim podsumowaniu albo zmianie części, gdy na ekranie nie ma nic do pokazania, i zamyka.
- Zbliżenia (`gadajaca-glowa.md`) dostają tylko odcinki pełnej kamery, nigdy kamera w rogu.
- Przełączeń między ekranem a kamerą jest mało, każda strona trzyma dłuższy odcinek, a kilka klatek kamery między dwoma odcinkami ekranu wygląda jak błąd.

## Podpisy kroków
- Krótki tytuł kroku przy nowym dużym kroku, skrót klawiszowy, gdy mówca go wymienia, i podświetlenie małej kontrolki: `jarvo skrypt projekt dodaj-tekst <film> "Krok 2: klucz API" --start S --koniec S+2.5 --styl box`.
- Grafika nigdy nie zasłania tekstu, kodu ani menu, które widz ma przeczytać.
- Przebitka tylko przy schemacie, porównaniu przed i po albo zewnętrznym materiale, którego nie ma na ekranie.

## Dźwięk, przejścia, kolor
- `jarvo skrypt montaz glos` usuwa szum wentylatora i stukot klawiatury, a głos zostaje wyraźny bez syczenia i bez „wodnistego” przetworzenia.
- Muzyka, jeśli jest, leży cicho pod mową i nie konkuruje z technicznym tekstem.
- W kroku zwykłe cięcia, a przejście albo plansza rozdziału tylko między dużymi częściami.
- Czyste nagranie ekranu zostaje bez korekcji koloru, żeby kolory interfejsu były prawdziwe, a `kolor` dostaje tylko kamera.
- Napisy omijają dolny terminal, pasek stanu i aktywne kontrolki (`jarvo skrypt napisy --pozycja gora`, gdy dół jest zajęty).

## Przed oddaniem
- Mowa, kursor, zmiany interfejsu i mowa na kamerze są zgrane na całym filmie.
- Każdy kadr ekranu pokazuje czytelnie kod, menu albo wynik i nie ucina aktywnej kontrolki.
- Przyspieszone czekanie wraca do 1× przed wynikiem albo przed mową.
- Nie zostało żadne porzucone podejście ani martwy ekran ładowania, chyba że służy lekcji.
