# Landing JARVO

Statyczna strona (bez buildu, bez CDN): `index.html`, `style.css`, `app.js`, `assets/`, a do SEO i bezpieczeństwa
`.htaccess` (nagłówki, HTTPS, bez www), `robots.txt`, `sitemap.xml`, `llms.txt`, `site.webmanifest`, `favicon.ico`
(pilnuje `tests/test_site.py`). `tools/` to generatory grafiki, nie idą na serwer.
Podgląd: `python3 -m http.server -d site 8080` → http://localhost:8080.
Wdrożenie: `JARVO_FTP_PASS='…' bash scripts/deploy-site.sh` (FTPS na jarvo.pl; zmienne `JARVO_FTP_HOST`,
`JARVO_FTP_USER`, `JARVO_FTP_DIR`, serwer bez FTPS: `JARVO_FTP_PLAIN=1`). Wysyła `assets/`, pliki SEO/bezpieczeństwa
i stronę, `index.html` na końcu, bez `tools/` i README. Nie kasuje starych plików z serwera.

- **Pomysł:** hasło „FROM IDEA TO REALITY.” dzieje się naprawdę. Pomysł to jeden świecący piksel nad dachem. Jarvo
  zjeżdża z nim windą: piksel jest kursorem terminala, w PLAN rysuje latarnię, w BUILD robot składa ją z pikseli,
  w REVIEW poprawia usterki pod lupą i wkłada ten piksel jako lampę, a na dole latarnia świeci obok „Start building”.
- **Budowa:** tła i stropy pięter to zwykły CSS i przewijają się natywnie. Winda (robot, latarnia, piksel, snop
  światła) to jeden canvas przyklejony do ekranu, rysowany w `app.js`. Gwiazdy to dwa małe canvasy, które omijają napisy.
- **Ostre piksele:** jednostką świata jest `--p` (tyle pikseli CSS ma jeden piksel rysunku). `app.js` dobiera ją tak,
  żeby wypadała całkowita liczba pikseli ekranu; w `style.css` są wartości na wypadek braku JS.
- **Piętro na jeden ekran:** piętro wypełnia okno i stoi w nim całe, gdy winda jest na podłodze; na wysokim oknie rośnie
  wolniej niż okno (`style.css`). Praca na piętrze (stałe `INK`, `BUILD`, `REVIEW`, `LAMP` w `app.js`) kończy się przed
  podłogą. Na niskim oknie obcinana jest góra tła, dlatego w `tools/swiat.py` wszystko, co ważne, stoi do 200 pikseli
  rysunku nad podłogą.
- **Dwa układy:** szeroki (treść po lewej, winda po prawej) i wąski (napis piętra na stropie, pod nim sala). Warunek
  jest w `style.css` i jako `WIDE` w `app.js`; muszą być takie same.
- **Telefon z chowanym paskiem:** układ liczy się z `100svh` i `100lvh`, nigdy z bieżącej wysokości okna, więc nic nie
  skacze, gdy przeglądarka chowa paski. Odstępy na telefonie rosną płynnie z `--wys` w `style.css`. Ostatni ekran jest
  wyśrodkowany w niebie nad latarnią dla wysokości okna, którą `app.js` wpisuje do `--okno`, dopóki tego ekranu nie widać.
- **Bez JS i przy `prefers-reduced-motion`:** zamiast canvasa stoją gotowe kadry (`assets/kadr-*.webp`). Bez JS polecenia
  i kroki instalacji są wypisane w `<noscript>`; muszą zgadzać się z `OS` w `app.js` (pilnuje test).
- **Kontakt:** stała `CONTACT` na górze `app.js` (e-mail albo adres strony; pusto = zgłoszenia na GitHubie).
- **„Start building”** pyta o system (macOS / Linux / Windows, wykrywa go sam) i daje polecenie:
  `curl … | bash` (macOS, Linux) albo `irm … | iex` (PowerShell), instalacja natywna bez Dockera i WSL. Instalatory
  to `jarvo/bootstrap/install.sh` i `install.ps1` w repo. Adres instalatorów to `BASE` na górze `app.js`
  (`https://jarvo.pl`); `.htaccess` przekierowuje `install.sh` i `install.ps1` na bootstrap z publicznego repo (gałąź `main`),
  więc `scripts/deploy-site.sh` ich nie wysyła i po zmianie instalatora nic nie trzeba wgrywać.
- **Grafika:** `python3 site/tools/swiat.py` (Pillow) rysuje tła, stropy, napisy pięter i atlas postaci; robot powstaje
  w `tools/robot.js` (ten sam rysunek co w pierwszym spotkaniu panelu, `hq/web/src/37-budynek.js`; najpierw
  `bun site/tools/robot.js`, wzorem jest grafika marki `tools/robot-front.png`). Potem `bun site/tools/kadry.js` (Chrome) odświeża kadry i `og.png`
  (układ w `tools/og.html`).
- Czcionki: DM Sans i JetBrains Mono (SIL OFL 1.1, licencje obok plików), serwowane lokalnie. Bloki `@font-face`
  ze `style.css` i `assets/logo.svg` czyta też `scripts/hqbuild.py` (strona logowania panelu).
