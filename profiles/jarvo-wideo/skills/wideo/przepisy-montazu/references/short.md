# Przepis: short z nagrania (pion 9:16)

Samodzielny pion na Reels, TikTok albo Shorts z surowego nagrania (zwykle 15…90 s) albo z jednej mocnej chwili
długiego filmu. Obcy człowiek ma przestać przewijać w pierwszych sekundach, zrozumieć wszystko bez wstępu i obejrzeć
do końca. Źródło: za Forward-Future/scarlet `skills/short` i `skills/hook` (MIT, © 2026 Matthew Berman and Scarlet
contributors, commit `80c117b`); tekst własny po polsku, narzędzia nasze.

## Skąd materiał
- Surowe nagranie pod shorta montujesz w całości łańcuchem z `SKILL.md`, w kadrze 9:16 (`jarvo skrypt montaz kadr … --format 9:16 --twarz`).
- Jedna chwila z długiego filmu to nowy montaż, nie ściśnięty stary: robisz ją jako jedną rolkę w `clipmaker` (plan z segmentami), a gotowy długi film zostaje nietknięty.
- Kilka shortów z jednego filmu to zawsze `clipmaker`.

## Wybór chwili
- Jedna myśl: jedna teza, historia, wynik albo lekcja od początku do końca, a drugi temat to drugi short.
- Samodzielność: nic nie opiera się na „jak mówiłem”, „ten model” albo imieniu, którego nie przedstawiono, więc zaczynasz wcześniej albo bierzesz inną chwilę.
- Hook: w pierwszych 2…3 s widz wie, po co zostać (śmiała teza, zaskakująca liczba, pytanie, reakcja, chwila, gdy coś działa albo się psuje), bez powitania, „no więc” i „w tym filmie” (taktyki w skillu `hooki`).
- Puenta: obietnica hooka dostaje odpowiedź przed końcem, a short kończy się na tej odpowiedzi, nigdy na zdaniu, które prowadzi do następnego tematu.
- Energia: głos z energią, mocna opinia, spór, błąd i jego naprawa, zdanie do zacytowania albo wynik widoczny na ekranie wygrywają ze spokojnym fragmentem o tym samym.
- Najlepsze zdanie na hook bywa w środku albo na końcu chwili, więc otwierasz nim, a potem wracasz do wstępu, gdy jest potrzebny.
- Zdania z różnych miejsc wolno łączyć tylko w obrębie jednego wątku, bez zmiany sensu i z zastrzeżeniem, które stało przy tezie.
- Mniej mocnych sekund jest lepsze niż minuta słabych: chwilę, która broni się w 45 s, oddajesz w 45 s i mówisz o tym, zamiast dopychać do długości.

## Cięcie
- Przejście dialogowe z `--cisza 0.3 --wypelniacze`: wypada każda dygresja, powtórzony punkt, podsumowanie, falstart, wypełniacz, oddech i czekanie w środku chwili.
- Zdanie, które tylko prowadzi do następnego, wypada, a z dwóch wersji tej samej myśli zostaje mocniejsza.
- Następne słowo wchodzi od razu, a pauza zostaje tylko przed odsłonięciem albo wynikiem i tylko tyle, ile trzeba, żeby wybrzmiał.
- Ciasno nigdy nie znaczy uciętego słowa, pytania bez odpowiedzi ani „po drugie” bez „po pierwsze”.
- Koniec na ostatnim słowie puenty albo reakcji tuż po nim, bez zakończenia, wezwania i pożegnania, a zakończenie, które wraca do pierwszego zdania i zapętla shorta, to premia.
- Hook przeniesiony z dalszej części kładziesz na początek kopią (`jarvo skrypt projekt dodaj-klip <film> <źródło> --od A --do B --pozycja 0 --powod "hook"`), a oryginał zostaje na swoim miejscu, chyba że short ma zostać krótszy.

## Dźwięk
- Głos jasny, wyraźny i równy od pierwszego słowa (`jarvo skrypt montaz glos`, `jarvo skrypt montaz glosnosc --lufs -14`), bo short ogląda się z głośnika telefonu w hałasie.
- Muzyka tylko, gdy jest w projekcie albo w zleceniu, i wtedy pod mową (`jarvo skrypt projekt sciszanie`), a szybkie przebitki tną do rytmu (`jarvo skrypt rytm`).

## Układy kadru
- Hook i puenta stoją na pełnym kadrze twarzy, a dowód, demo, reakcja i lista dostają inny układ.
- Pełny kadr twarzy: domyślny dla hooka, historii, tezy i puenty, z ciasnymi zbliżeniami i szybkimi przebitkami.
- Ekran nad mówcą: przebitka albo demo w górnej połowie, mówca w dolnej, napisy na szwie (`jarvo skrypt dwa_ekrany ekran.mp4 twarz.mp4 -o out/wideo/<film>/ekran-nad.mp4 --uklad gora-dol --format 9:16`).
- Dwie osoby jedna nad drugą w szybkiej wymianie i reakcjach, a pełny kadr jednej osoby na jej historię albo puentę.
- Szeroki obraz, który w pionie się łamie (tabela, porównanie, plan ogólny), stoi w środku z pasami (`jarvo skrypt projekt kadr <film> <id> --rozmyte`) i krótkim tytułem hooka nad nim.
- Lista albo porównanie dostaje stały numer albo podział na pół, żeby widz śledził postęp do ostatniego punktu.
- Format nazwany w zleceniu (podział ekranu, karty, lista) jest osią całego shorta.

## Ruch
- Obraz nigdy nie stoi długo: co 2…3 s zmienia się coś (cięcie, układ, kadr, ruch, przebitka, karta, ekran), a między ujęciami są zwykłe cięcia, bo przenikanie i whoosh spowalniają i trącą myszką.
- Zbliżenia w pionie są większe: oczy na jednej trzeciej wysokości, kadr zmienia się prawie na każdym cięciu krokami 100, 115 i 130%, nigdy dwa takie same z rzędu (`jarvo skrypt projekt kadr <film> <id> --zoom 1.15|1.3`).
- Hook i puenta idą jeszcze ciaśniej, a każdy kadr liczysz z miejsca twarzy (`jarvo skrypt montaz kadr --twarz`).
- Ekran w shorcie stoi nad mówcą albo jest kadrowany ciasno na to, co się czyta, a po obejrzeniu wraca twarz.
- Płynne najazdy i szybki zoom na słowie uderzenia robisz w ujęciu z kodu (`wzory-ruchu.md`), nigdy tyle naraz, żeby twarz odpłynęła albo ruchy stały się wzorem.

## Przebitki i grafika
- Przebitki i grafika zajmują trzecią część do połowy shorta: coś nowego co kilka sekund, gdy mówca nazywa rzecz, miejsce, produkt, wynik, liczbę albo historię.
- Najpierw materiał właściciela, potem stock z licencją (`material-stock`), potem prosta, czytelna na telefonie karta z kodu.
- Każda przebitka trwa 1…3 s, wchodzi na słowie, które pokazuje, i schodzi na rytmie, a zdjęcie ma powolny najazd albo przesunięcie.
- Głos gra pod każdą przebitką, a hook i puenta zostają na twarzy.
- Bez planszy tytułowej, logo, paska postępu i ozdobników, chyba że zlecenie o nie prosi.

## Napisy i kolor
- Napisy duże i grube, 1…4 słowa naraz, słowo mówione podświetlone, z szybkim wejściem (`typografia-edit` albo `jarvo skrypt napisy --styl karaoke`).
- Napisy stoją trochę poniżej środka kadru (albo na szwie podziału), z dala od twarzy, dolnej piątej części i prawej krawędzi, gdzie aplikacje kładą przyciski: `jarvo skrypt napisy <plik> --slowa <słowa> --wypal --platforma <platforma>`.
- Napisy zostają też nad przebitkami, a nazwy i liczby poprawiasz w `ciecie.slowa.json` przed wypaleniem.
- Mieszane ujęcia dostają jeden kolor i skórę (`jarvo skrypt kolor dopasuj`).

## Przed oddaniem
- Pierwsze 3 s oglądasz jak obcy: gdy nie mówią, po co zostać, zmieniasz otwarcie.
- Pierwsza klatka już łapie, głos zgadza się z ustami, bez uciętych słów i martwego oddechu.
- Żaden odcinek dłuższy niż około 3 s nie stoi bez zmiany w obrazie, żadne zdanie nie traci energii (`jarvo skrypt krytyka tempo`).
- Twarze, podziały, przebitki, grafika i napisy leżą w strefie bezpiecznej 9:16 bez nachodzenia (`jarvo skrypt qa_wideo <plik> --nagranie --platforma <platforma>`).
- W RAPORT jedno zdanie, o czym jest short, a przy shorcie z długiego filmu jedna albo dwie inne dobre chwile z czasem i kilkoma słowami.
