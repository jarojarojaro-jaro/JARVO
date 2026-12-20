# jarvo-web: Web Senior Dev

Strony od faviconu po SEO. Spec: [docs/FLEET.md](../../docs/FLEET.md#jarvo-web-web-senior-dev).

| Element | Zawartość |
|---|---|
| `SOUL.md` | main prompt: budżety jakości, mobile-first, marka, A2 dla produkcji |
| `skills/web/` | 11: inspiracje-stron, brand-z-url, szybki-audyt, audyt-strony, nowa-strona, bramka-jakosci, landing-produktowy, favicon-i-meta, optymalizacja-obrazow, wdrozenie, bezpieczenstwo-aplikacji |
| skille zewnętrzne | 62: getsentry `security-review` (OWASP), Trail of Bits `supply-chain-risk-auditor`, web-quality-skills (5), claude-seo (13), marketingskills (3), Anthropic (2), Hermes (7, w tym `systematic-debugging`), impeccable, GSAP (8), Three.js (10), motion (5), text-to-lottie, graf-kodu, izometria (klikalna figura izometryczna na stronę klienta), warsztat-3d (model 3D z kodu: GLB na stronę, PNG, STL do druku), konwersja-plikow i odczyt-ekranu (tekst ze zrzutu ekranu: Indra OCR) (`shared/skills`): `vendor/skills.lock.yaml` |
| `scripts/` | `audit.py` (Lighthouse + axe + linkinator z drugą, wolną próbą linków z kodem chwilowym, 429 = niesprawdzone + SEO + bezpieczeństwo + zrzuty; waga strony i firmy trzecie w `summary.json`), `szybki_audyt.py` (pierwszy audyt z lokalnej kopii w kilka sekund: SEO z `seo_check`, obrazy, waga strony głównej, martwe linki wewnętrzne, przewijanie w bok na 390 i 1440 px; `raport.md` na stronę, `audyt.json`, montaż zrzutów `zrzuty.jpg`), `seo_check.py` (strona, podgląd `--podglad` albo cały build `--dir dist`), `screenshots.cjs` (`--montaz`: zrzuty obok siebie w jednym JPEG), `a11y.cjs`, `favicons.cjs`, `images.cjs`, `brand_extract.py` (brand kit z dembrandt; `--kit` dla stron referencyjnych w skarbcu), `hostile.cjs` (testy wrogie: wolne łącze, słaby telefon z klikaniem i INP, brak JS, 320 px, klawiatura…), `security_check.py` (bezpieczeństwo repo, zależności i strony, GPS w zdjęciach, cache CDN odpowiedzi z sesją, próby `atak` na podglądzie; produkcja: `naglowki`, jedno żądanie na domenę; limit żądań na domenę z przekierowaniami i odstęp między nimi), `indexnow.py` (klucz IndexNow w `public/` i zgłoszenie adresów z sitemapy po wdrożeniu) |
| `config.yaml` | model strong; produkcja/DNS/push na main → eskalacja; pracownicy bez zgody = odmowa; MCP `inspo` (katalog Inspo, lokalnie po stdio, `lazy`, 6 narzędzi) |
| `quality/rubric.md` | rubryka jakości (samokontrola i evals) |
