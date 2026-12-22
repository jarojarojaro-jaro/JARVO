---
source: "Analiza trendu filmów z kodu (Opus 5.5, wrzesień 2026): athemeroy/awesome-opus-5-5-videos (CC-BY 4.0), buildwithhanif/claude-animation-skill (MIT), praktyka motion designu"
reviewed: "2026-09-29"
---
# Zakazane domyślne chwyty („film z AI” na pierwszy rzut oka)

Model bez referencji wraca do tych samych chwytów. Każdy z nich w filmie = problem w osi **kompozycja**
(maks. 6/10), chyba że karta albo brand kit wprost go zamawia (wtedy wpis w RAPORT.md: „celowo, bo …”).
Pełny katalog z ID do przeszukiwania w każdej rundzie krytyki: `tanie-chwyty.md`.

| Chwyt | Dlaczego zdradza | Zamiast |
|---|---|---|
| tytuł na środku na gradiencie | najczęstsza klatka tysięcy klipów | asymetryczny kadr, tytuł wchodzi w obiekt, kolor z marki na płasko |
| wszystko wchodzi przez zanikanie (fade) | brak kierunku i masy | ruch z kierunkiem: wjazd na sprężynie, maska, zbudowanie się z elementów |
| napisy / etykiety w rogach, ramki wokół kadru | „dekoracja HUD”, nic nie znaczy | informacja przy obiekcie, którego dotyczy; kadr bez ramki |
| poświata (glow) na interfejsie i tekście | tanie „futurystyczne” | kontrast, cień kontaktowy, jeden akcent koloru |
| wybuchy cząsteczek, konfetti bez powodu | wypełniacz pustej sceny | zdarzenie z przyczyną (klik → reakcja UI), albo nic |
| przejazd liniowy (stała prędkość, twardy stop) | wygląda jak slajd | sprężyna: przyspieszenie, minimalny przestrzał, wyhamowanie |
| ta sama długość każdego ujęcia | metronom, brak akcentu | ujęcia na siatce bitów, mocne na taktach, dłuższy oddech przed puentą |
| tekst stoi, wszystko inne stoi | martwy takt | co ok. 2 s coś nowego (kamera, zmiana stanu, cięcie) albo mówi lektor; nigdy ≥ 2 s ciszy i bezruchu (`jarvo skrypt krytyka tempo`) |
| powtarzalne rysowane po jednym (ziarno po ziarnie), wszystko rysowane dokładnie | dłuży się, widz ucieka | 2–3 naraz z przesunięciem 0,1–0,2 s; szczegółowo tylko główny element, ≤ 1,5 s |
| interfejs produktu narysowany z wyobraźni | kłamie o produkcie | prawdziwe zrzuty (Playwright), animowane wycinki prawdziwego UI |
| skalowany tekst z `will-change`, rozmyty przy zoomie | nieczytelny | kamera w wektorach, tekst renderowany w docelowej skali |
