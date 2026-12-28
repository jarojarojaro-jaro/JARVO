# Próba dnia JARO / JARO’s day

```sh
node tests/proba-dnia/dzien.mjs http://127.0.0.1:9119/jarvo
```

Node 22 lub nowszy, `playwright` i jego Chromium. Zamiast instalacji projektu można ustawić `PLAYWRIGHT_MODULE` na katalog paczki Node i `PLAYWRIGHT_BROWSERS_PATH` na katalog przeglądarek. Wskaż zaufany panel próbny bez logowania, z historią Jarva, drugim agentem, zadaniami z poprzedniego dnia i domyślnym modelem w chmurze. **To nie jest sam odczyt.** Każde uruchomienie zadaje cztery krótkie pytania w czterech rozmowach próbnych. Na końcu każdego profilu skrypt usuwa swój wątek i sprawdza HTTP 404. Nie przerywaj procesu. Jeżeli sprzątanie zawiedzie, sprawdź `rozmowa.id` i `bladSprzatania` w wyniku.

Tabela i prywatny plik `~/.cache/operator-proby/w322-proba-dnia/<czas>/wynik.json` obejmują 390 px z dotykiem i 1366 px z myszą, po polsku i angielsku. Kod 1 zatrzymuje wydanie. Limity w ms: zimne wejście 2000, powrót 1000, rozmowa 500, okno 300, pierwszy sygnał 1500. Błędy konsoli, brak wymaganej myśli, zły wynik, stan pracy po odpowiedzi, przycięcie podczas przewijania powyżej 50 ms i nieukończona próba także zatrzymują wydanie. Czasy przewijania obejmują gest i obserwację. `siec` zawiera również przerwane żądania, a `zablokowane` to próby automatycznych zapisów zatrzymane lokalnie. Bramka nie wysyła szkicu, obrazu ani zmiany ustawień. Wznawia subskrypcje przez GET.

Na telefonie próba wykonuje do sześciu machnięć ku starszym wiadomościom Jarva i trzy w dół. W emulacji ten krok spowalnia procesor czterokrotnie. Wynik każdego gestu to droga w px, liczba klatek ruchu osi w pierwszych 1,2 s i najdłuższa przerwa w ms. Droga jest mierzona od dołu, żeby nie doliczać wiadomości dodanych nad ekranem. Każdy gest w górę przed rzeczywistym początkiem rozmowy musi osiągnąć co najmniej 80% mediany z powrotu zarówno dla drogi, jak i dla liczby klatek. Historia musi wystarczyć na co najmniej trzy pełne gesty i zawierać wcześniejszą stronę.

Na dedykowanym Androidzie z włączonym debugowaniem, uruchomionym Chrome i autoryzowanym ADB ustaw `ANDROID_SERIAL`. Wykonaj `adb forward tcp:9222 localabstract:chrome_devtools_remote`, następnie poprzedź polecenie Node przez `PROBA_CDP=http://127.0.0.1:9222`. Skrypt zakłada i zdejmuje `adb reverse` dla portu lokalnej bramki. Używa rzeczywistej szerokości ekranu (`px` w obu wejściach), tylko dwóch języków na telefonie i dwóch rozmów. Po próbie `adb forward --remove tcp:9222`.

## English

Use Node 22 or later, Playwright and its Chromium. `PLAYWRIGHT_MODULE` can point at the Node package and `PLAYWRIGHT_BROWSERS_PATH` at the browser cache. Use a trusted test panel without login, with a cloud default, Jarvo history, another agent and tasks from a previous day. **This sends four cloud questions** in isolated trial chats, deletes each chat and checks for HTTP 404. Do not interrupt. Check `rozmowa.id` and `bladSprzatania` if cleanup fails.

The command prints a table and a private JSON path. Exit 1 blocks release. Limits in ms: cold 2000, warm 1000, conversation 500, dialog 300, first sign of activity 1500. Console errors, missing required thinking, a wrong result, a busy state after completion, a scroll task over 50 ms or an incomplete run also fail. On a dedicated Android device with Chrome running and ADB authorized, set `ANDROID_SERIAL` and use the forward and `PROBA_CDP` commands above. The probe manages `adb reverse`, tests both languages at native width and sends only two questions.

On phones the probe flicks towards older Jarvo messages up to six times and back down three times. Emulation slows the CPU by a factor of four for this step. Each result shows distance in pixels, frames of scroll movement in the first 1.2 seconds and the longest pause in milliseconds. Distance is measured from the bottom so that messages added above the viewport do not count as movement. Before reaching the actual start of the conversation, each upward scroll must cover at least 80% of the median downward distance and show at least 80% of the median downward frame count. Use a history long enough for at least three full gestures and with an earlier page available.
