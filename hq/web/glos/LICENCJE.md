# Głos Jarva

`pl/*.mp3` i `en/*.mp3` to stałe kwestie pierwszego spotkania, mówione własnym głosem Jarva.

- **Pochodzenie:** własny głos zaprojektowany w ElevenLabs (Voice Design), nie jest kopią głosu żadnej osoby. Nagrania
  powstały na planie Starter, który daje prawo do użytku komercyjnego.
- **Obróbka własna:** `narzedzia/robot.py` (ton w schodkach, oktawa niżej, pogłos), przycięcie ciszy, 24 kHz mono.
- **Jak nagrać od nowa:** `ELEVENLABS_API_KEY=… python narzedzia/nagraj_jarvo.py . DAWKA [klucz…]` w tym katalogu. DAWKA
  od 0 do 1 mówi, ile w głosie robota. Tekst w skrypcie i w `hq/web/src/37-poznajmy.js` zmienia się razem.
