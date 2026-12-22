# Wzory ruchu dla grafiki nad nagraniem i filmu z kodu

Liczby i wzory do naszego silnika HTML (kontrakt `jarvo`: `window.__seek(t)` rysuje cały stan z samego `t`,
`rodzaje-filmu/references/kontrakt-html.md`) i do kompozycji HyperFrames (oś GSAP przewijana `tl.seek(t)`).
Ogólne zasady tempa, kompozycji i przejść są w `rodzaje-filmu/references/ruch-i-kompozycja.md`, a tu stoją wzory,
których tam nie ma: czas grafiki względem słowa, kamera po świecie na płótnie, zoom na ekran, belka z nazwiskiem.

Źródła (tekst i kod własny, liczby za oryginałem):
- iart-ai/motion-skills (MIT, © 2026 iart.ai, commit `eaa7341`): `skills/talking-head-b-roll` (czas elementu względem słowa), `skills/animation-principles/references/easing-curves.md` (krzywe, skalowanie czasu z odległością, rozłożenie serii), `skills/lower-thirds` (belka).
- Moh4696/cinematic-skill (MIT, © 2026 exploraX, commit `bf43556`): `skills/cinematic-film/references/film.md` (kamera po świecie, reflektor, przegląd ruchu).
- Forward-Future/scarlet (MIT, © 2026 Matthew Berman and Scarlet contributors, commit `80c117b`): `skills/frame-screen` (zoom na ekran), `skills/punch-in` (zbliżenia).

## 1. Czas elementu względem słowa
Każdy ważny element dostaje własny wybór czasu z jednym zdaniem powodu w planie, nie jeden dla całej warstwy.

| Wybór | Do czego | Zegar |
|---|---|---|
| wyprzedzenie o około 6 klatek | kontekst, który oko może przygotować: osie, karty, przedmioty, szkielet procesu | `t + 6 / FPS` |
| razem ze słowem | nowy fakt: kwota, procent, cena, miejsce w rankingu, końcowa wartość wykresu | `t`, od `slowo.start` |
| czekanie na odsłonięcie | puenta, zaprzeczenie, wstrzymana odpowiedź, wniosek | `t`, dopiero od słowa odsłaniającego |

- „Razem ze słowem” znaczy, że fakt jest już czytelny albo osiadł na słowie, a nie że na słowie zaczyna się długie wejście albo licznik.
- Ruch przygotowujący może zacząć się wcześniej, ale nie zdradza odpowiedzi przed czasem.
- Czasy słów bierzesz z pliku słów filmu (`ciecie.slowa.json` po `zloz`, `lektor.slowa.json` w filmie z lektorem), w sekundach osi filmu, i nie przesuwasz ich drugi raz.
- Wyjście sceny przesunięte wyprzedzeniem nie może uciąć czytelnego postoju faktu, który jest zgrany ze słowem.

```js
// postep i wejscie: rozdział 2
const FPS = 30, WYPRZEDZENIE = 6 / FPS;
// struktura sceny żyje na zegarze z wyprzedzeniem, fakt i puenta na zegarze dźwięku
function stanSceny(t, scena, slowa) {
  const ts = t + WYPRZEDZENIE;
  const fakt = slowa[scena.slowoFaktu], puenta = slowa[scena.slowoPuenty];
  return {
    szkielet: postep(ts, scena.od, 0.45, wejscie),
    fakt: t >= fakt.start ? 1 : 0,                    // liczba już osiadła na słowie: wejście kończy się na fakt.start
    puenta: postep(t, puenta.start, 0.35, wejscie),   // nic przed słowem odsłaniającym
  };
}
```

## 2. Krzywe i czasy
Funkcja postępu jest czysta, więc każdą klatkę da się policzyć osobno:

```js
import { bezier } from '/_lib/jarvo/ruch.js';
const clamp = (x) => Math.min(1, Math.max(0, x));
const postep = (t, t0, dl, krzywa) => krzywa(clamp((t - t0) / dl));
const wejscie = bezier(0.16, 1, 0.3, 1);     // easeOutExpo: wejście, osiadanie
const wyjscie = bezier(0.32, 0, 0.67, 0);    // easeInCubic: wyjście, odjazd
const przejazd = bezier(0.65, 0, 0.35, 1);   // easeInOutCubic: ruch po ekranie, kamera
const ekran = bezier(0.30, 0, 0.20, 1);      // zoom na ekran (rozdział 4)
```

| Krzywa | cubic-bezier | GSAP (HyperFrames) | Do czego |
|---|---|---|---|
| easeOutCubic | 0.33, 1, 0.68, 1 | `power2.out` | bezpieczne wejście |
| easeOutQuint | 0.22, 1, 0.36, 1 | `power4.out` | zdecydowane wejście |
| easeOutExpo | 0.16, 1, 0.3, 1 | `expo.out` | wejście „premium”, karta, tytuł |
| easeInCubic | 0.32, 0, 0.67, 0 | `power2.in` | wyjście |
| easeInOutCubic | 0.65, 0, 0.35, 1 | `power2.inOut` | ruch na ekranie, kamera |
| easeOutBack | 0.34, 1.56, 0.64, 1 | `back.out(1.7)` | zabawne, z przestrzeleniem (charakter `zabawny`) |

- Wejście ma krzywą wyhamowującą, wyjście przyspieszającą, a ruch po ekranie obie naraz.
- Karta albo punkt listy wchodzi 0,4…0,5 s, tytuł na cały kadr 0,5…0,8 s, ruch kamery 0,8…2 s.
- Dłuższa droga dostaje więcej czasu, ale rosnącego z pierwiastkiem odległości: `dl = dl0 * Math.sqrt(droga / droga0)` (300 ms na 200 px daje 600 ms na 800 px).
- Seria elementów mieści się w 0,8 s: `(n − 1) · odstęp + czas_elementu ≤ 0.8`, a przy dużej liczbie odstęp liczysz z odległości od punktu skupienia.
- Charakter ruchu marki (`ruch.js`, `CHARAKTERY`) ma pierwszeństwo przed tą tabelą, a liczby licznika są w `kontrakt-html.md`.

## 3. Kamera po świecie na płótnie (jedno długie ujęcie)
Cała treść leży na jednym dużym płótnie, a kamera jedzie od skupiska do skupiska (za cinematic-skill, MIT).
- Klucz kamery `[t, x, y, zoom, obrót]` co 0,6…3 s, a postój to dwa klucze blisko siebie, minimalnie różne, żeby kamera dalej lekko dryfowała.
- Najazd na bohatera: zoom około 0,5 → 0,9 → 1,2, gdy zdanie dochodzi do słowa kluczowego.
- Odjazd pokazujący związek albo miejsce: zoom 0,2…0,35.
- Szybki przerzut między skupiskami trwa 0,8…1,2 s, ze smugą (`smuga` z `ruch.js`) zamiast motion bluru i z whooshem w środku (`jarvo skrypt projekt efekt <film> whoosh --na <środek>`).
- Obrót kamery pochyla się o 1…2° i zmienia między kluczami.
- Kamera ląduje na bohaterze około 0,3 s po jego pojawieniu się, więc wygląda, jakby go zauważyła.
- Skupiska dzielisz odstępem szerokości jednego elementu, a ostatni odjazd jest kompozycją, w której wszystko widoczne czyta się jak jedna zaprojektowana tablica.
- Zoom interpolujesz w skali logarytmicznej, jak w `kontrakt-html.md`.

```js
// kamera z kluczy: czysta funkcja t, zoom w skali log, przejazd z krzywą przejazd
function kamera(t, klucze) {
  let i = 0;
  while (i < klucze.length - 2 && t > klucze[i + 1][0]) i++;
  const [t0, x0, y0, z0, r0] = klucze[i], [t1, x1, y1, z1, r1] = klucze[i + 1];
  const u = przejazd(clamp((t - t0) / (t1 - t0)));
  const lerp = (a, b) => a + (b - a) * u;
  return { x: lerp(x0, x1), y: lerp(y0, y1), zoom: Math.exp(lerp(Math.log(z0), Math.log(z1))), obrot: lerp(r0, r1) };
}
```

**Reflektor za kamerą:** wszystko poza bohaterem przygasa, bohater jest czysty do około 0,7 promienia, a pełne
przygaszenie zaczyna się od 2,4 promienia; w planie ogólnym promień jest duży, a siła 0,15…0,3. Na jasnym tle
przygasza się w stronę szarości, nie czerni.

```js
// siła przygaszenia punktu w odległości d od środka reflektora o promieniu r
const przygaszenie = (d, r, sila) => sila * clamp((d / r - 0.7) / (2.4 - 0.7));
```

**Przegląd ruchu:** stopklatka na każde zdanie i arkusz każdego przejazdu (`jarvo skrypt html_wideo klatki … --czasy … --arkusz`):
bohater oświetlony i czytelny, nic ważnego nie ucięte krawędzią, żaden ciemny tekst na ciemnym, etykiety się nie
zderzają, reflektor idzie za kamerą, żadna klatka w środku przejazdu nie jest pusta.

## 4. Zoom na ekran
Najazd na fragment tego samego ekranu (za Scarlet `frame-screen`, MIT), w ujęciu z kodu albo na nagraniu ekranu
osadzonym w stronie jako `<video>` przewijane w `__seek`.
- Najazd zaczyna się, gdy mówca wymienia rzecz, trwa trochę ponad sekundę (1,1…1,3 s) z krzywą `bezier(0.30, 0, 0.20, 1)`, a odjazd jest tak samo gładki.
- Gdy ekran zmienia się na coś nowego, kadr tnie, a jedzie tylko wtedy, gdy temat przesuwa się w obrębie tego samego obrazu.
- Kadr trzyma co najmniej 2 s, jeden najazd obejmuje cały fragment tekstu, a czytanie w dół strony to łagodny przejazd w tym samym powiększeniu.
- Ruch o kilka procent na tym samym temacie pomijasz, bo wygląda jak drgnięcie.
- Tekst do przeczytania ma co najmniej 2,5% wysokości kadru, a kadr nie jest ciaśniejszy niż temat.
- Kadr ogląda się w całym odcinku, także w środku najazdu, żeby nie uciął kontrolki, której mówca zaraz użyje.

## 5. Zbliżenie na twarz w ujęciu z kodu
- Przez jump cut około 110%, zdanie z wagą około 120%, w shorcie kroki 100, 115 i 130% bez dwóch takich samych z rzędu.
- Zbliżenie przez cięcie jest skokiem, nie ruchem, a powolny najazd 1,0 → 1,08 przez 4…7 s zostaje na rzadkie zdanie z napięciem.
- Szybki zoom na słowie uderzenia trwa około 0,25 s, a odjazd wypada tam, gdzie myśl skręca.

## 6. Belka z nazwiskiem
Za motion-skills `lower-thirds` (MIT), jako strona z przezroczystością albo tekst w projekcie (`jarvo skrypt projekt dodaj-tekst`).
- Tekst stoi na własnym podkładzie (panel, pas, mocny cień), bo grafika nie wie, co jest pod nią.
- Każdy piksel leży co najmniej 5% od krawędzi kadru (zapas 6%), belka w dolnej trzeciej części, środek kadru zostaje pusty dla mówcy.
- Belka jest mała: nazwisko około 50…80 px wysokości w 1080p, rola około połowy tego.
- Wejście trwa krócej niż sekundę, postój 4…5 s (w podcaście) albo 5…6 s (na streamie), wyjście około 0,5 s.
- W czasie czytania belka stoi, a ruch jest tylko w wejściu i wyjściu (najwyżej jeden powolny połysk).
- Pierwsza i ostatnia klatka są puste, żeby belka nie wskakiwała i nie urywała się w montażu.
- Długie nazwisko zmniejsza się do swojego pola, a każda maska odsłaniania ma szerokość najszerszego tekstu.
- Cyfry w belce mają krój z cyframi wyrównanymi do linii, bo wiele szeryfowych krojów opuszcza cyfry pod linię.
- Stopklatkę postoju sprawdzasz na ciemnym i jasnym tle, a wejście i wyjście na arkuszu co 0,1 s.
