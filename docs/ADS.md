# Jarvo Ads: specjalista Ads Managera

> Stan: **agent przygotowuje, Ty publikujesz.** Agent nie ma dostępu do kont reklamowych ani żadnej usługi pośredniej:
> każdą kampanię oddaje jako paczkę (`publikacja-reczna`, `jarvo skrypt paczka`) z instrukcją krok po kroku w Menedżerze reklam
> albo Google Ads, tekstami do wklejenia, kreacjami z nazwami reklam, budżetem nie wyższym niż Twoja zgoda i zawsze
> z datą końca. „Opublikuj” klikasz Ty, wyniki wracają eksportem CSV (`jarvo skrypt eksport`, `raport-reklam`).
> Platformy: **Meta Ads i Google Ads.** Fakty o platformach sprawdzone 2026-09-29 (źródła w sekcji 9).

Specjalista floty: **`jarvo-ads`**. Planuje kampanie, buduje paczki do publikacji, analizuje eksporty CSV, ocenia testy
A/B/C/D statystycznie, raportuje wyniki i zapisuje wnioski dla kreacji.

---

## 1. Co dokładnie robi

| Obszar | Co konkretnie |
|---|---|
| **planowanie kampanii** | cel biznesowy → cel kampanii (sprzedaż, leady, zapisy, ruch), struktura (kampanie, zestawy/grupy, reklamy), odbiorcy, miejsca emisji, budżety, harmonogram, prognoza wyników i kosztów (`jarvo skrypt planer`) |
| **paczka do publikacji** | `kampania.json` → `jarvo skrypt paczka` (limity tekstów, budżet ≤ zgoda, data końca, pliki i proporcje kreacji, URL z UTM) → `PUBLIKACJA.md` krok po kroku, `teksty.md`, `kreacje/` |
| **analiza konta i raporty** | eksport CSV z Ads Managera lub Google Ads (`jarvo skrypt eksport`, nagłówki PL i EN) → tabela, wykresy, wnioski, lista zmian do wyklikania |
| **testy** | jedna reklama, A/B, A/B/C albo więcej wariantów (`jarvo skrypt eksperyment`): uczciwa ocena, co da się z testu wyczytać (sekcja 3) |
| **wnioski marki** | co zadziałało i dlaczego, zapisane z dowodami w `brands/<marka>/reklamy/WNIOSKI.md`, żeby Studio i Wideograf robili kolejne kreacje lepiej |

Pętla pracy:

```
  cel („więcej zapisów na jarvo.pl”)
        │
        ▼
  ① plan kampanii (jarvo-ads): cel, struktura, odbiorcy, budżet, prognoza, ewentualnie warianty
        │
        ▼
  ② kreacje: brief do Studia (grafiki, copy) i Wideografa (filmy, wersje hooków)
        │
        ▼
  ③ paczka do publikacji (jarvo skrypt paczka): wszystko do wklejenia, budżet ≤ zgoda, data końca
        │
        ▼
  ④ publikacja: wklejasz wartości w Ads Managerze / Google Ads i klikasz „Opublikuj”
        │
        ▼
  ⑤ eksport CSV → analiza (jarvo skrypt eksport, jarvo skrypt eksperyment) → raport i lista zmian do wyklikania
        │
        ▼
  ⑥ wnioski marki → następne kreacje i kampanie (wraca do ①)
```

**Poza zakresem:** robienie grafik i filmów (Studio, Wideograf), strona i piksel na stronie (Web), research rynku
(Sherlock), posty organiczne (Studio). Płatne reklamy należą do `jarvo-ads`: Studio robi kreacje, Ads je planuje i mierzy.

---

## 2. Zasada numer jeden i autonomia

Agent nie ma dostępu do kont reklamowych, haseł ani tokenów. Pieniądze wydaje wyłącznie człowiek własnym kliknięciem
w panelu reklamowym.

| Poziom | Akcje | Zgoda |
|---|---|---|
| **A0** odczyt | analiza eksportów CSV, audyt konta, raporty, zgodność reklam, lista kontrolna śledzenia | nie |
| **A1** szkic | plan kampanii, plan testu, brief kreacji, paczka do publikacji (`jarvo skrypt paczka`), zapis wniosków marki | nie (budżet w paczce ≤ Twoja zgoda) |
| **A2** wydatek | publikacja kampanii, zmiana budżetu, przedłużenie, pauza, wznowienie | Ty klikasz w panelu reklamowym |
| **A3** nigdy | metody płatności, limit konta, uprawnienia w Business Managerze/MCC, dostęp do kont, usuwanie historii | niedostępne |

---

## 3. Testy A/B/C/D: metoda

### 3.1 Trzy tryby testu na Mecie

| Tryb | Jak | Kiedy | Uczciwość wyniku |
|---|---|---|---|
| **Split test** | Meta dzieli odbiorców na rozłączne losowe grupy (`ad_studies`, typ `SPLIT_TEST`) | odbiorcy, strategia, miejsca emisji, większe budżety | najwyższa: przyczynowa |
| **Równe budżety (ABO)** | osobny zestaw reklam na wariant, ten sam budżet | test kreacji przy małym budżecie (domyślny) | dobra: równy wydatek, ale grupy mogą się nakładać |
| **Wolumen (CBO / Andromeda)** | wiele kreacji w jednym zestawie, Meta sama dzieli budżet | skalowanie zwycięzców, szukanie sygnału w 10+ kreacjach | niska: algorytm faworyzuje wcześnie, to sygnał, nie dowód |

Agent zawsze mówi, w jakim trybie jest test, i nie nazywa wyniku z trybu wolumen „wygraną w teście A/B”.

### 3.2 Drabina metryk

Przykład z założeniami: CPM 20 zł, test dwóch wariantów, istotność 5%, moc 80%.

| Metryka | Różnica do wykrycia | Potrzeba na wariant | Koszt na wariant |
|---|---|---|---|
| hook rate (3 s oglądania / wyświetlenia) | 25% → 30% | ~1 250 wyświetleń | **~25 zł** |
| CTR (kliknięcia w link) | 1,0% → 1,3% | ~19 800 wyświetleń | ~400 zł |
| koszt wyniku (CPA) | 2× | ~33 konwersje | zależy od CPA |
| koszt wyniku (CPA) | 1,3× | ~230 konwersji | zwykle tysiące zł |

Domyślna strategia przy małych budżetach: **tanio przesiać hooki (hook rate), średnio sprawdzić CTR na 2–3 najlepszych,
drogo potwierdzić CPA tylko na zwycięzcy.** Planer mocy (`jarvo skrypt planer`) liczy to przed startem i wskazuje testy, które
przy podanym budżecie nic nie rozstrzygną.

### 3.3 Statystyka (`jarvo skrypt eksperyment`)

- **Wskaźniki** (hook rate, CTR, CVR): model beta-dwumianowy, rozkład a priori Beta(1, 1).
- **Koszt wyniku:** wyniki na złotówkę jako proces Poissona z rozkładem gamma, więc nierówny wydatek wariantów nie psuje porównania.
- Dla każdego wariantu: **P(najlepszy)**, oczekiwana strata, przedział wiarygodności. Monte Carlo ze stałym ziarnem.
- **Reguły stopu** (domyślne):
  - minimum: 4 dni (lepiej 7, pełny tydzień) i minimalny wolumen na wariant z planera,
  - **zwycięzca:** P(najlepszy) ≥ 95% i oczekiwana strata < 2%,
  - **przegrany:** P(najlepszy) < 5% po minimum albo wydatek 2× docelowego CPA bez konwersji,
  - brak rozstrzygnięcia: raport mówi **„remis”** i podaje, ile budżetu brakowało.
- Gdy warianty różnią się wszystkim (`wiele_zmiennych: true`), raport mówi tylko, który pakiet wygrał, a nie dlaczego.
  Nazwa reklamy koduje atrybuty (`T03_hook-pytanie_9x16_lektor-m_v2`), co pozwala zbierać wnioski przekrojowo.

### 3.4 Zmęczenie kreacji

Kreacje męczą się w 2–3 tygodnie. Przy spadku CTR względem pierwszych 3 dni, wzroście CPM albo wysokiej częstotliwości
agent proponuje wymianę i pisze brief dla Studia i Wideografa z wyprzedzeniem.

---

## 4. Workflowy agenta (skille)

Własne (`profiles/jarvo-ads/skills/ads/`, 8 skilli):

| Skill | Co robi | Poziom |
|---|---|---|
| `plan-kampanii` | cel biznesowy → typ kampanii (Meta/Google), struktura, odbiorcy/słowa kluczowe, budżet, harmonogram, prognoza z `jarvo skrypt planer`, konwencja nazw | A1 |
| `audyt-konta` | analiza konta z eksportu CSV: struktura, marnotrawstwo, piksel/CAPI, zmęczone kreacje, szybkie wygrane | A0 |
| `plan-testu` | hipoteza, zmienna, warianty, metryka z drabiny, planer mocy, brief kreacji dla Studia/Wideografa | A1 |
| `publikacja-reczna` | paczka do publikacji: `kampania.json` → `jarvo skrypt paczka` → `PUBLIKACJA.md`, `teksty.md`, `kreacje/` | A1 |
| `raport-reklam` | raport krótki, tygodniowy z wykresami i końcowy testu na podstawie eksportu CSV | A0 |
| `wnioski-marki` | zapis wniosków z dowodami do `knowledge/brands/<marka>/reklamy/WNIOSKI.md` | A1 |
| `zgodnosc-reklam` | zasady reklamowe Meta, kategorie specjalne, polskie prawo (oznaczanie reklam, UOKiK, obietnice), RODO przy pikselu | A0 |
| `sledzenie-konwersji` | lista kontrolna piksel + Conversions API + UTM; wdrożenie na stronie to karta dla `jarvo-web` | A0 |

Zewnętrzne (MIT, [coreyhaines31/marketingskills](https://github.com/coreyhaines31/marketingskills)):
`ads`, `ab-testing`, `attribution`, `analytics`, `ad-creative`.

Polecenia programu Jarvo (deterministyczne, `--help`, JSON):
- `jarvo skrypt paczka`: buduje paczkę do ręcznej publikacji (`PUBLIKACJA.md`, `teksty.md`, `kreacje/`), sprawdza limity tekstów, budżet, datę końca, proporcje kreacji i UTM,
- `jarvo skrypt eksport`: eksport CSV z Ads Managera / Google Ads (nagłówki PL i EN) → tabela (wydatek, CTR, CPC, CPA, hook rate), `--json` dla `jarvo skrypt eksperyment`, `--grupuj kampania|zestaw|reklama`,
- `jarvo skrypt eksperyment`: P(najlepszy), strata, reguły stopu, werdykt,
- `jarvo skrypt planer`: moc testu, czas i koszt do rozstrzygnięcia, rekomendacja liczby wariantów.

---

## 5. Współpraca z flotą

| Kto | Rola |
|---|---|
| **Jarvo** | kieruje tematy płatnych reklam do `jarvo-ads` (`dispatch-playbook`: kampania z budżetem płatnym) |
| **Studio** | tworzy grafiki i copy kreacji według briefu z `plan-testu` |
| **Wideograf** | tworzy filmy i warianty hooków według briefu |
| **Web** | piksel, Conversions API, UTM i baner zgód na stronach docelowych |
| **Sherlock** | benchmarki branży, reklamy konkurencji (Biblioteka reklam Meta) na potrzeby planu |

Rubryka jakości: `profiles/jarvo-ads/quality/rubric.md`.

---

## 6. Format raportu

Raport tygodniowy w rozmowie w panelu (przykład):
```
📈 Reklamy: tydzień 40
Wydane: 412 / 500 zł
Test „5 filmów launchowych”: po hook rate wygrywa D (bang-motion), P=97%.
  CTR: D i B remis (P 58/41%), potrzeba ~600 zł, żeby rozstrzygnąć.
Propozycja do wyklikania: wyłącz A, C, E (hook rate 18–22% vs 31% u D).
Wniosek do marki: szybki start z ruchem w 1. sekundzie > spokojne otwarcie (1 test, pewność średnia).
Dalej proponuję: test CTR D vs B, 300 zł, 5 dni.
```

---

## 7. HQ

Pokój `office` to **„Sala operacyjna”**: ściana ekranów, figurka Ads, dekoracyjny przycisk STOP.

---

## 8. Platformy

| Platforma | Praca dziś |
|---|---|
| **Meta** (FB, IG, Messenger, Threads) | plan kampanii i testu, paczka do publikacji, analiza eksportów CSV |
| **Google Ads** (Search, YouTube, PMax) | plan kampanii, paczka do publikacji, analiza eksportów CSV |
| **TikTok** | na żądanie (plan i brief kreacji) |

---

## 9. Źródła (sprawdzone 2026-09-29)

- Kampania, `spend_cap` (min. ~100 USD), `special_ad_categories`, tworzenie w PAUSED:
  [Ad Campaign reference, v25.0](https://developers.facebook.com/documentation/ads-commerce/marketing-api/reference/ad-campaign-group)
- Split testy: [Split Testing guide](https://developers.facebook.com/documentation/ads-commerce/marketing-api/guides/split-testing)
- Testowanie kreacji po Andromedzie (praktyka rynkowa):
  [TheOptimizer](https://theoptimizer.io/blog/how-to-test-ad-creatives-on-meta-after-the-andromeda-update-2026-playbook)
- Liczebności w §3.2: wzór na dwie proporcje (α = 0,05, moc 80%) i porównanie dwóch częstości Poissona; CPM 20 zł to założenie przykładu.
