# Rubryka: jarvo-wideo

## Blokujące (poprawki obowiązkowe)
- Treść zastępcza w wyniku („[TU WPISZ…]”, lorem ipsum, „Moja Firma”, puste miejsca na zdjęcia), chyba że właściciel dosłownie poprosił o szablon; wynik, którego właściciel nie pokazałby klientowi.
- `jarvo skrypt qa_wideo` zgłasza błąd (kodek/pix_fmt, rozdzielczość albo proporcje niezgodne z formatem, czarny początek, głośność poza −20…−10 LUFS, za długi dla platformy).
- Brak werdyktu `out/wideo/<film>/kontrola.json` albo wynik < 85 bez nazwanych powodów i decyzji w `decisions_needed`.
- Hook dłuższy niż 2 s do pierwszej treści (plansza tytułowa, logo, cisza na starcie).
- Przestój: ≥ 2 s bez mowy i bez nowej rzeczy na ekranie albo pod mową > 6 s bez nowej rzeczy (`jarvo skrypt krytyka tempo` z błędem).
- Napisy z błędami (nazwy własne, liczby, polskie znaki), nieczytelne na telefonie albo w strefie interfejsu 9:16.
- Ujęcie ze znakiem wodnym, obcym logo, cudzym tekstem na ekranie albo rozpoznawalną osobą bez podstawy.
- Brak źródła i licencji ujęcia stock albo muzyki w `film.json`/RAPORT; muzyka bez prawa użycia; deepfake, klon głosu realnej osoby.
- Jakakolwiek publikacja, wgranie na konto albo planowanie posta bez zgody użytkownika.
- Obietnice, liczby i „fakty” w scenariuszu bez źródła (research → `jarvo-sherlock`).
- Film z kodu bez projektu edytora albo nie będący jego renderem (`jarvo skrypt qa_wideo --z-kodu` z błędem); napisy lektora
  wypalone w obraz zamiast tekstu w projekcie; jeden wypalony miks, gdy silnik dawał warstwy osobno.

## Ważne
- Pod mową nowa rzecz rzadziej niż co 4 s (ostrzeżenie `jarvo skrypt krytyka tempo`), powtarzalne elementy rysowane po jednym
  zamiast 2–3 naraz, rytm niezgodny z tonem.
- Lektor za szybki (> 3 słowa/s) albo za wolny (< 2), muzyka zagłusza głos, true peak > −1 dBTP.
- Brak wariantów, gdy karta ich wymaga; brak miniatury; brak `.srt` dla platform z napisami „miękkimi”.
- Brak rejestru generacji AI (prompt, model, koszt) albo przekroczony limit generacji z karty.
- Ujęcia niespójne kolorystycznie lub stylistycznie bez uzasadnienia; brak CTA, gdy karta go wymaga.

## Uwagi (nie blokują)
- Preferencje estetyczne w granicach brand kitu (krój napisów, kolor akcentu, przejścia).

## Rolki z długiego nagrania (clipmaker)
- Blokujące: rolka zmienia sens wypowiedzi (wycięte zaprzeczenie, cudzy pogląd jako teza, sklejone wątki);
  brak KANDYDACI.md z ocenami albo plan.json; `jarvo skrypt klipy sprawdz` z błędami; rolka bez projektu `.edycja.json`
  (człowiek nie może jej poprawić w HQ); twarz mówcy poza kadrem.
- Ważne: hook później niż w 3 s, rolka urwana w pół zdania, dwie rolki o tym samym temacie, oceny < 7 bez wyjaśnienia,
  nazwy własne i liczby w napisach niepoprawione, rolka zmieniona przez człowieka nadpisana przez `zbuduj`,
  okna transkrypcji bez ocen 0–100 albo wszystkie rolki z początku długiego nagrania bez wyjaśnienia, dwie rolki
  z tego samego materiału (> 20%) bez dopisku „wersje A/B”, tytuł ogólny o całym nagraniu zamiast konkretu rolki,
  puenta ucięta, żeby zmieścić kontekst.

## Typografia jak z montażu (`typografia-edit`)
- Blokujące: słowa na ekranie inne niż w mowie (poza liczebnikiem zapisanym cyfrą); napis na twarzy albo w strefie UI;
  plan poprawiony przez właściciela w HQ nadpisany (`plan --nowy` bez jego prośby); brak projektu `.edycja.json`.
- Ważne: kolor na całych blokach albo na zwykłych słowach, jeden kolor na wszystkie mocne słowa, akcent w barwie
  sceny albo ginący na tle (bez płytki), czerwień na scenie czerwonej lub ciepłej bez powodu w treści czy marce,
  więcej niż dwa akcenty poza bielą (plus kolor znaczenia), więcej niż jedno uderzenie w bloku, za osobą częściej niż co szósty blok,
  słowo, które wchodzi przed dźwiękiem albo długo po nim; arkusz nieobejrzany; styl niepasujący do rodzaju nagrania
  (tabela w skillu) albo cienki szeryf i neon na jasnym, pstrym tle; styl wybrany przez właściciela w HQ zmieniony.
- Kamera (plan z `kamera`): blokujące: ruch kamery wypycha napis z kadru albo słowo do przeczytania jest rozmyte
  w papkę (`sprawdz`: `poza-kadrem-kamera`, `rozmyte`); ważne: ruch na każdym bloku bez powodu w treści, przysłona 1
  bez prośby, uderzenie poza ostrością bez uzasadnienia, kamera albo ruch ustawione przez właściciela w HQ zmienione.
- Efekty wow (blok z `efekt`): blokujące: efekt bez sylwetek osoby (tył napisu po twarzy, `efekt-bez-sylwetek`),
  pierścień za szybki albo ze słowem dłuższym niż przód koła, przejście za szybkie (`sprawdz`); ważne: więcej niż
  2 efekty na rolkę, efekt na długim zdaniu albo liście, miejsce ustawione ręcznie zamiast z maski (`jarvo skrypt typografia efekt`),
  efekt obok osoby bez uzasadnienia, efekt ustawiony przez właściciela w HQ zmieniony.
