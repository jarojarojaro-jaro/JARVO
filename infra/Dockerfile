# Obraz floty Jarvo: oficjalny Hermes + narzędzia agentów (toolbox.yaml wszystkich profili).
#
#   docker build -f infra/Dockerfile -t jarvo-hermes:local \
#     --build-arg HERMES_IMAGE=nousresearch/hermes-agent:<wersja|digest> \
#     [--build-arg JARVO_EXTRAS="rembg media docling manim office"] .
#
# Zasady: entrypoint Hermesa bez zmian (s6 jako PID 1, zrzucenie uprawnień do użytkownika hermes),
# dane w /opt/data (wolumen), repo i build montowane tylko do odczytu (/opt/jarvo/repo, /opt/jarvo/build).
# Obraz celuje w VPS 8 GB RAM: jedna Chromium (ta z obrazu Hermesa) do renderowania i audytów,
# Lightpanda do codziennego przeglądania, Camoufox (Firefox) tylko jako zapasowa przeglądarka po odmowie strony
# (jedna naraz, ~0,8 GB RAM na czas jednej strony), rozpoznawanie mowy uruchamiane na żądanie, bez cache
# instalatorów w warstwach. Ciężkie, rzadko używane narzędzia są opcjonalne (JARVO_EXTRAS).
# Wersja Hermesa przypięta tagiem i digestem: ten sam obraz bazowy w CI (gotowy obraz w GHCR) i u każdego.
# Aktualizacja Hermesa = zmiana tej linii, domyślnej w infra/docker-compose.yml i fleet.yaml (test pilnuje zgodności),
# a CI zbuduje nowy obraz floty. HERMES_IMAGE w compose/.env nadpisuje (wtedy obraz buduje się na miejscu).
ARG HERMES_IMAGE=nousresearch/hermes-agent:v2026.9.24@sha256:fca358f12efd65bfaaca05884166f15c0e2788375ca30d77061ac1ebc96452b7
# Lightpanda (AGPL-3.0, niezmodyfikowana binarka): przeglądarka headless dla narzędzi browser_* agentów.
# Wersja przypięta digestem i przejrzana przed dodaniem (docs/SOURCES.md, „Przegląd przed dodaniem”).
ARG LIGHTPANDA_IMAGE=lightpanda/browser:1.0.8@sha256:a47a0e3695c09c692db41b5c2e269b61db30480e4b8ffd75f9cd6876101e44d1

FROM ${LIGHTPANDA_IMAGE} AS lightpanda

# binarka z obrazu Lightpandy ma symbole debugowania (188 MB); po strip 74 MB
FROM ${HERMES_IMAGE} AS lightpanda-strip
USER root
COPY --from=lightpanda /usr/bin/lightpanda /tmp/lightpanda
RUN strip /tmp/lightpanda && /tmp/lightpanda version

FROM ${HERMES_IMAGE}

# Dodatki (spacje lub przecinki): rembg (wycinanie tła, ~0,5 GB), media (auto-editor, ~0,2 GB),
# docling (PDF→Markdown z modelami ML, ~1–2 GB), manim (animacje matematyczne: ManimGX, ~0,3 GB),
# office (LibreOffice do XLSX/PPTX→PDF, ~0,5 GB).
ARG JARVO_EXTRAS=""
ARG CLAUDE_SEO_REV=e77e783e38eeb738424eb72117abbd2dacdd88af

USER root
ENV DEBIAN_FRONTEND=noninteractive \
    UV_NO_CACHE=1

# --- pakiety systemowe: dokumenty, OCR, metadane, fonty (polskie znaki), narzędzia PDF;
#     adb: Twórca aplikacji steruje telefonem testowym (profil compose „android”, ~3 MB);
#     libgtk-3-0t64: biblioteka, bez której Firefox (Camoufox) nie startuje nawet bez okna (~60 MB); dbus-x11 spełnia
#     zależność dconf od magistrali sesji bez dbus-user-session, który ciągnąłby systemd
RUN set -e; extras=" $(echo "$JARVO_EXTRAS" | tr ',' ' ') "; \
    pkgs="pandoc qpdf ocrmypdf tesseract-ocr tesseract-ocr-pol tesseract-ocr-eng \
          libimage-exiftool-perl jq sqlite3 adb libgtk-3-0t64 dbus-x11 \
          fonts-dejavu fonts-noto-core fonts-noto-color-emoji fonts-inter"; \
    case "$extras" in *" office "*) pkgs="$pkgs libreoffice-writer-nogui libreoffice-calc-nogui libreoffice-impress-nogui";; esac; \
    apt-get -o Acquire::Retries=3 update && \
    apt-get -o Acquire::Retries=3 install -y --no-install-recommends $pkgs && \
    rm -rf /var/lib/apt/lists/*

# --- przeglądarki
# 1) Chromium: jedna, z obrazu Hermesa (chrome-headless-shell Playwrighta). Służy do renderowania,
#    PDF, zrzutów, Lighthouse/axe i jako zapasowy silnik agent-browsera. Układ zależy od wersji obrazu:
#    nowsze zapisują ścieżkę w /etc/hermes/agent-browser-executable-path, starsze (≤ 0.21.x) mają
#    chrome-headless-shell w $PLAYWRIGHT_BROWSERS_PATH.
RUN set -e; p=""; \
    if [ -s /etc/hermes/agent-browser-executable-path ]; then p="$(cat /etc/hermes/agent-browser-executable-path)"; fi; \
    if [ -z "$p" ] || [ ! -x "$p" ]; then p="$(command -v chromium || true)"; fi; \
    if [ -z "$p" ]; then \
      p="$(find "${PLAYWRIGHT_BROWSERS_PATH:-/opt/hermes/.playwright}" /opt/hermes/tools -type f \
            \( -name chrome -o -name chromium -o -name chrome-headless-shell -o -name headless_shell \) \
            -perm -u+x 2>/dev/null | sort | tail -1)"; \
    fi; \
    [ -n "$p" ] || { echo "Nie znaleziono Chromium w obrazie Hermesa" >&2; exit 1; }; \
    ln -sf "$p" /usr/local/bin/chromium && echo "chromium -> $p"

# 2) Lightpanda: silnik agent-browsera dla browser_* (≈ 25–30 MB RAM na sesję zamiast ~300 MB Chromium);
#    Hermes sam przełącza na Chromium przy zrzutach ekranu i stronach, których Lightpanda nie obsłuży.
COPY --from=lightpanda-strip /tmp/lightpanda /usr/local/bin/lightpanda
# Uwaga: bez AGENT_BROWSER_EXECUTABLE_PATH, bo agent-browser użyłby go także dla silnika lightpanda;
# Chromium znajduje sam przez PATH (/usr/local/bin/chromium).
# Lightpanda domyślnie wysyła telemetrię (identyfikator instalacji do telemetry.lightpanda.io) i raporty awarii
# (curl do crash.lightpanda.io); LIGHTPANDA_DISABLE_TELEMETRY wyłącza oba. Bez zrzutów pamięci (core dump),
# bo zawierałyby treść stron (tak samo robi oficjalny obraz). Hermes przekazuje te zmienne do agent-browsera.
ENV LIGHTPANDA_DISABLE_TELEMETRY=1 \
    LIGHTPANDA_DISABLE_CORE_DUMP=1 \
    CHROME_PATH=/usr/local/bin/chromium \
    PUPPETEER_SKIP_DOWNLOAD=1 \
    PUPPETEER_EXECUTABLE_PATH=/usr/local/bin/chromium
# onnxruntime 1.29 (wektory skarbca, onnx-asr, OCR) wysyła telemetrię 1DS do mobile.events.data.microsoft.com
# z identyfikatorem urządzenia; ORT_DISABLE_TELEMETRY wyłącza ją, zanim proces załaduje onnxruntime
ENV ORT_DISABLE_TELEMETRY=1

# --- narzędzia Node (wersje przypięte w infra/node/package.json, całe drzewo z sumami integrity w package-lock.json:
#     ten sam lock co w instalacji natywnej, infra/node/node_floty.py; playwright-core dembrandta ujednolicony
#     przez "overrides" z wersją, której Chromium jest już w obrazie → bez dociągania drugiej przeglądarki)
COPY infra/node/package.json infra/node/package-lock.json /opt/jarvo/node/
RUN set -e; cd /opt/jarvo/node && \
    npm ci --omit=dev --no-audit --no-fund && \
    # dembrandt: model ML tylko dla eksperymentalnej flagi --ai (nie używamy) → bez onnxruntime-node (~0,5 GB)
    rm -rf node_modules/onnxruntime-node node_modules/onnxruntime-common && \
    # agent-browser (od 0.43): binarka tej platformy w paczce @agent-browser/cli-linux-<arch>-gnu; npm ci instaluje
    # tylko paczkę pasującą do os/cpu/libc, więc w obrazie nie ma innych wariantów
    case "$(uname -m)" in x86_64) ab=linux-x64-gnu;; aarch64) ab=linux-arm64-gnu;; *) ab=unknown;; esac && \
    # bit wykonywania nadaje postinstall paczki, a ten jest zablokowany (allowScripts)
    chmod 0755 node_modules/@agent-browser/cli-$ab/bin/agent-browser && \
    # natywna binarka zamiast nakładki w Node (jak robi postinstall przy instalacji globalnej); na PATH pierwsza
    # jest nakładka Jarva /opt/jarvo/bin/agent-browser (infra/bin: demon bez serwera podglądu), także w /usr/local/bin
    ln -sf ../@agent-browser/cli-$ab/bin/agent-browser node_modules/.bin/agent-browser && \
    ln -sf /opt/jarvo/bin/agent-browser /usr/local/bin/agent-browser && \
    node_modules/.bin/agent-browser --version && \
    # jedna Chromium dla wszystkich: playwright-core musi trafić w rewizję chrome-headless-shell z obrazu Hermesa
    # (v2026.9.24: rewizja 1243 dla amd64 i arm64), a /usr/local/bin/chromium wskazywać tę samą binarkę.
    # Bez dociągania: Playwright nie sprawdza sumy pobranej przeglądarki, więc brak tej rewizji zatrzymuje build
    # (wtedy przypnij playwright-core do wersji przeglądarki z obrazu Hermesa)
    rev="$(node -p "JSON.parse(require('fs').readFileSync('node_modules/playwright-core/browsers.json', 'utf8')).browsers.find(b => b.name === 'chromium-headless-shell').revision")" && \
    hs="${PLAYWRIGHT_BROWSERS_PATH:-/opt/hermes/.playwright}/chromium_headless_shell-$rev" && \
    { [ -f "$hs/INSTALLATION_COMPLETE" ] || { echo "Brak $hs: obraz Hermesa nie ma chrome-headless-shell rewizji $rev, której oczekuje playwright-core" >&2; exit 1; }; } && \
    case "$(readlink -f /usr/local/bin/chromium)" in "$hs"/*) ;; *) echo "/usr/local/bin/chromium nie wskazuje $hs" >&2; exit 1;; esac && \
    node -e "require('playwright-core').chromium.launch().then(b => b.close()).then(() => console.log('playwright-core → Chromium OK'))" && \
    npm cache clean --force && rm -rf /root/.npm/_cacache
# HyperFrames (wideo z HTML + GSAP): render przez Chromium z obrazu (bez tego hyperframes ściąga własny
# chrome-headless-shell i pada bez unzip); bez telemetrii (PostHog) i bez sprawdzania nowszej wersji (przy tym
# przełączniku nie instaluje też nowszej w tle): wersja jest przypięta w locku
ENV HYPERFRAMES_BROWSER_PATH=/usr/local/bin/chromium \
    HYPERFRAMES_NO_TELEMETRY=1 \
    HYPERFRAMES_NO_UPDATE_CHECK=1
# Jedna kopia HyperFrames: ta z locka w /opt/jarvo/node (wyżej; wersja przejrzana, 0.10.18, z poleceniami skilli z
# vendor/skills.lock.yaml, tag v0.9.52). Skille HyperFrames wołają `npx hyperframes`, a npx szuka programu
# w node_modules/.bin katalogu projektu i w globalnym bin npm, nie w PATH: bez wpisu tam ściągałby najnowszą wersję
# przy pierwszym użyciu (a bez sieci healthcheck padał). Dlatego globalny bin dostaje dowiązania do tej kopii zamiast
# drugiej instalacji `npm install -g`; `npx --yes=false` spoza /opt/jarvo/node wywraca build, gdyby npx chciał coś
# pobrać (sprawdzone na npm 11.20: bez wpisu w globalnym bin „npx canceled due to missing packages”, z nim wersja z locka).
# puppeteer-core w paczce używa Chromium obrazu (PUPPETEER_EXECUTABLE_PATH).
RUN set -e; g="$(npm prefix -g)/bin"; mkdir -p "$g" && \
    for b in hyperframes hyperframes-localize-fonts; do ln -sf "/opt/jarvo/node/node_modules/.bin/$b" "$g/$b"; done && \
    v="$(node -p "require('/opt/jarvo/node/node_modules/hyperframes/package.json').version")" && \
    test "$(hyperframes --version)" = "$v" && \
    cd /tmp && test "$(npx --yes=false hyperframes --version)" = "$v" && echo "hyperframes $v: jedna kopia (PATH i npx)"
ENV NODE_PATH=/opt/jarvo/node/node_modules
ENV PATH="/opt/jarvo/bin:/opt/jarvo/node/node_modules/.bin:${PATH}:/opt/jarvo/venv/bin"

# --- narzędzia Pythona (osobny venv na Pythonie 3.12, żeby nie ruszać środowiska Hermesa).
# Interpreter pobrany przez uv musi leżeć poza /root, inaczej venv nie działa dla użytkownika hermes.
ENV UV_PYTHON_INSTALL_DIR=/opt/jarvo/uv-python
COPY infra/python/ /opt/jarvo/python/
RUN set -e; extras=" $(echo "$JARVO_EXTRAS" | tr ',' ' ') "; \
    uv venv /opt/jarvo/venv --python 3.12 && \
    VIRTUAL_ENV=/opt/jarvo/venv uv pip install -r /opt/jarvo/python/requirements-tools.txt && \
    for x in rembg media docling; do \
      case "$extras" in *" $x "*) \
        pkg="$(case $x in media) echo auto-editor;; *) echo $x;; esac)"; \
        spec="$(grep -E "^${pkg}(\[[^]]*\])?==" /opt/jarvo/python/requirements-optional.txt)"; \
        [ -n "$spec" ] || { echo "Brak pinu dla dodatku $x" >&2; exit 1; }; \
        VIRTUAL_ENV=/opt/jarvo/venv uv pip install "$spec";; \
      esac; \
    done && \
    # auto-editor ściąga swoją binarkę przy pierwszym uruchomieniu do site-packages (w runtime tylko do odczytu)
    if [ -x /opt/jarvo/venv/bin/auto-editor ]; then /opt/jarvo/venv/bin/auto-editor --version; fi && \
    # Playwright (dla Camoufoxa) na Node z obrazu zamiast własnej kopii Node w paczce (−124 MB)
    pw=/opt/jarvo/venv/lib/python3.12/site-packages/playwright/driver && \
    ln -sf "$(command -v node)" "$pw/node" && "$pw/node" "$pw/package/cli.js" --version

# --- ManimGX (dodatek `manim`, https://github.com/academa-labs/manimgx): animacje matematyczne dla skilla manim-video,
#     kod Manim CE z `from manimgx import *` zamiast `from manim import *`. Koło na Linuksa (manylinux_2_28 x86_64
#     i aarch64) niesie silnik w Ruście z Mesą lavapipe (render na CPU, bez GPU), x264 i Typst (tekst i wzory bez
#     LaTeX-a): zero pakietów apt, venv ~0,28 GB zamiast ~1 GB Manim CE z cairo, pango i texlive.
#     Osobny venv na Pythonie 3.13 (koło abi3 wymaga ≥ 3.13): interpreter z obrazu Hermesa (Debian trixie,
#     /usr/bin/python3.13, ten sam co .venv Hermesa); gdyby go zabrakło, uv pobierze swój do /opt/jarvo/uv-python (+0,1 GB).
#     Wszystkie paczki przypięte wersją i sumą sha256 (requirements-manimgx.txt: --require-hashes, tylko koła).
#     Przegląd 2026-10-11 (decyzja właściciela): licencje (kod MIT, koło linuksowe jako całość GPL-3.0-or-later przez
#     statyczny x264, dekodery audio ffmpeg LGPL, Mesa MIT, Typst Apache-2.0; fonty manimgx-fonts OFL-1.1), brak
#     telemetrii i sieci w czasie renderu (sprawdzone bez sieci), koła przypięte sha256, wydanie 2026-10-07. Sieci
#     używa tylko lektor `self.say()` (fal.ai, FAL_KEY) i `manimgx present` (przeglądarka): u nas zakazane.
#     uv z --no-config: bez [tool.uv] Hermesa z /opt/hermes (jego ograniczenia, np. pynacl, i okno exclude-newer),
#     instaluje dokładnie to, co w pliku z sumami. Komenda `manimgx` na PATH: /opt/jarvo/bin/manimgx (cache w /opt/data).
#     Na końcu próbny render 1 s 640×360 (polski tekst krojem Noto Sans i wzór).
RUN set -e; extras=" $(echo "$JARVO_EXTRAS" | tr ',' ' ') "; \
    case "$extras" in *" manim "*) ;; *) echo "ManimGX: bez dodatku manim, pomijam"; exit 0;; esac; \
    uv venv /opt/jarvo/venvs/manimgx --python 3.13 && \
    VIRTUAL_ENV=/opt/jarvo/venvs/manimgx uv pip install --no-config --require-hashes --only-binary :all: \
      -r /opt/jarvo/python/requirements-manimgx.txt && \
    t="$(mktemp -d)" && \
    printf '%s\n' 'from manimgx import *' 'class Proba(Scene):' '    def construct(self):' \
      '        self.play(Create(Circle()), FadeIn(Text("Łódź żółć", font="Noto Sans").to_edge(DOWN)), Write(MathTex(r"x^2").to_edge(UP)), run_time=0.5)' \
      '        self.wait(0.5)' > "$t/proba.py" && \
    MANIMGX_CACHE_DIR="$t/cache" /opt/jarvo/venvs/manimgx/bin/manimgx render "$t/proba.py" -r 640x360 --fps 30 -o "$t/proba.mp4" && \
    test -s "$t/proba.mp4" && rm -rf "$t"

# --- Warsztat 3D (wspólny skill warsztat-3d, cad.py): build123d 0.13.0 (Apache-2.0, https://github.com/gumyr/build123d)
#     na OpenCascade (cadquery-ocp-novtk, LGPL-2.1): model części z kodu Pythona → STEP, STL, GLB, 3MF i raport
#     (wymiary, objętość, masa). Podgląd PNG i film obrotu robi Three.js (paczka three w /opt/jarvo/node) w Chromium.
#     Osobny venv na Pythonie 3.12 (~0,77 GB, OpenCascade to ~0,38 GB), żeby nie mieszać numpy/scipy z venvem narzędzi.
#     Wszystkie paczki przypięte wersją i sumą sha256 (requirements-cad.txt: --require-hashes, tylko koła, --no-deps:
#     bez sympy, mpmath, jedi i parso, których build123d nie używa). Przegląd 2026-10-13 (decyzja właściciela):
#     licencje (Apache-2.0, LGPL-2.1, MIT/BSD zależności), bez telemetrii; sieci używa tylko jawne export_to_pcbway
#     (wysyłka STEP do PCBWay) i pobieranie tekstur threejs_materials: cad_model.py blokuje gniazda i tę funkcję.
#     Kod bajtowy kompilowany w obrazie (start silnika ~3 s zamiast ~8 s). Na końcu próbna część: STEP, STL, GLB, 3MF.
RUN set -e; uv venv /opt/jarvo/venvs/cad --python 3.12 && \
    VIRTUAL_ENV=/opt/jarvo/venvs/cad uv pip install --no-config --no-deps --require-hashes --only-binary :all: \
      --compile-bytecode -r /opt/jarvo/python/requirements-cad.txt && \
    t="$(mktemp -d)" && cd "$t" && \
    /opt/jarvo/venvs/cad/bin/python -I -c "from build123d import *; b = Box(20, 10, 5) - Cylinder(2, 5); \
export_step(b, 'p.step'); export_stl(b, 'p.stl', tolerance=0.05); export_gltf(b, 'p.glb', binary=True); \
m = Mesher(); m.add_shape(b); m.write('p.3mf'); assert b.is_valid and abs(b.volume - (1000 - 3.1416 * 20)) < 1; \
print('build123d OK', round(b.volume, 1))" && \
    test -s p.step && test -s p.stl && test -s p.glb && test -s p.3mf && \
    node -e "require.resolve('three')" && cd / && rm -rf "$t"

# --- Odczyt ekranu (wspólny skill odczyt-ekranu, ocr.py): Indra OCR 0.3.2 (datalab-to, https://github.com/datalab-to/indra-ocr)
#     jako główny silnik OCR, Tesseract (apt, wyżej) w zapasie. Szybki OCR na CPU: zrzut ekranu ~0,3–0,5 s, polski
#     dokument ~0,4 s (Tesseract 1,1–1,9 s), czyta też obrócone strony, kolumny, tabele i chińskie znaki.
#     Osobny venv na Pythonie 3.12 (~0,25 GB: onnxruntime, opencv-headless, pypdfium2, numpy), --no-deps bez
#     huggingface_hub: Indra pobiera nim modele i raz na dobę pyta Hub o zmiany, u nas modele leżą w obrazie
#     (INDRA_OCR_MODEL_DIR), więc kod pobierania nie jest zainstalowany, a ocr.py dodatkowo blokuje gniazda.
#     Modele ONNX (~37 MB) z przypiętej rewizji repo datalab-to/indra-ocr (tag v3.1.1, ta sama co HF_REVISION paczki),
#     każdy plik sprawdzany sha256. Licencja modeli: zmodyfikowana OpenRAIL-M (bez opłat do 20 mln USD przychodu
#     albo finansowania i bez produktu konkurującego z Datalab). Przegląd 2026-10-17: właściciel potwierdził, że
#     Jarvo nie jest sprzedawany ani nie konkuruje z Datalab (vendor/zrodla.yaml). Na końcu próbny odczyt bez sieci.
ARG INDRA_OCR_URL=https://huggingface.co/datalab-to/indra-ocr/resolve/ed345c7f158eddbc7dee0c6a7269afb75a94f7e8
RUN set -e; uv venv /opt/jarvo/venvs/ocr --python 3.12 && \
    VIRTUAL_ENV=/opt/jarvo/venvs/ocr uv pip install --no-config --no-deps --require-hashes --only-binary :all: \
      --compile-bytecode -r /opt/jarvo/python/requirements-ocr.txt && \
    d=/opt/jarvo/models/indra-ocr; mkdir -p "$d" && \
    for f in det.onnx rec.onnx rec_cjk.onnx order.onnx orient.onnx script.onnx meta.json config.json \
             mathcls.onnx math_enc.onnx math_dec_init.onnx math_dec_step.onnx math_meta.json LICENSE README.md; do \
      curl -fsSL --retry 3 "$INDRA_OCR_URL/$f" -o "$d/$f"; done && \
    printf '%s\n' \
      "46b0050ce4c4692f887a1a9c038480223af1c7a91b3fcced2657d9cf00290dc4  $d/det.onnx" \
      "e243be069b357e56a0e867a21d7482e498df42fb19678bfb67a25f48b1f06151  $d/rec.onnx" \
      "4cec840b55e1bb7f375daf30a2975404a867a71ac1a5bc5b1629c4909ce16baa  $d/rec_cjk.onnx" \
      "23635dd2324b4ccc00c408af961273a2dedd2e4f0386bc54dba678c41bcf6b46  $d/order.onnx" \
      "8d7bfce5d08bcad55955f41ca494a7f9d9d3ed5d5b6da1f6f276d5c509590729  $d/orient.onnx" \
      "5ba37030e817affede0097a7503b6829624104166c6e0b6aacecacf919fc7d11  $d/script.onnx" \
      "ff6ec58f91c93a475ae9505ad21c73c3ecda0b378f1d889dd83408e10832d1bb  $d/meta.json" \
      "cd143c66015620865d9d8361b1bb6f9781363b8e010d78c49b10d69009807d1d  $d/config.json" \
      "818b1556e9ef337958db6be0c9791299d3f74a4575586b0cd469aaae9534ff96  $d/mathcls.onnx" \
      "d4e4a6c40dad1ee988d32c6403b1590ca42864d4483bbe1e671c5dbb999a5a97  $d/math_enc.onnx" \
      "919417fde9962c3318aeb478c1fe3955dd2bb8cd34476c68debed2ba39e5dcd6  $d/math_dec_init.onnx" \
      "5ff6e6cbaf0dea70314f66222a1469736a8c5e7994fab06a5b4e53c90469239f  $d/math_dec_step.onnx" \
      "85d9715fb8a77791b55ef89f57fb41e72eb3170ec58a7c3bee3b394268bf2b10  $d/math_meta.json" \
      "50c88a018a7ee322e89f6b09401b237beb0cd331685879405b3db48993950a5f  $d/LICENSE" \
      "8e3ca98438d183f40efc036c45b82e8e775f2c04e798ae86c1509d0560a8be8f  $d/README.md" \
      | sha256sum -c - && \
    printf '%s\n' "Indra OCR (datalab-to), modele: https://huggingface.co/datalab-to/indra-ocr, rewizja ${INDRA_OCR_URL##*/} (tag v3.1.1)." \
      "Licencja modeli: LICENSE (zmodyfikowana OpenRAIL-M): bez opłat do 20 mln USD przychodu albo finansowania" \
      "i bez produktu konkurującego z Datalab. Kod paczki indra-ocr: Apache-2.0. Przegląd: vendor/zrodla.yaml." \
      "Pliki bez zmian; skill odczyt-ekranu (ocr.py) czyta je przez INDRA_OCR_MODEL_DIR, bez sieci." > "$d/JARVO-ZRODLO.txt" && \
    t="$(mktemp -d)" && \
    HF_HUB_OFFLINE=1 INDRA_OCR_MODEL_DIR="$d" /opt/jarvo/venvs/ocr/bin/python -I -c "import cv2, numpy as np, indra_ocr; \
im = np.full((160, 900), 255, np.uint8); cv2.putText(im, 'Jarvo OCR 2026', (30, 100), cv2.FONT_HERSHEY_SIMPLEX, 2.2, 0, 4); \
cv2.imwrite('$t/p.png', im); c = indra_ocr.load(threads=2); t = ' '.join(p.text for _, p in c.convert('$t/p.png')); \
print('Indra OCR:', t); assert 'Jarvo' in t and '2026' in t" && \
    rm -rf "$t"
ENV INDRA_OCR_MODEL_DIR=/opt/jarvo/models/indra-ocr

# --- Camoufox (MPL-2.0): Firefox z podmienionym odciskiem przeglądarki, zapasowa przeglądarka Łowcy i Sherlocka
#     (`ostrozna.py`, wspólny skill `ostrozna-przegladarka`) tylko po odmowie zwykłej przeglądarki. Binarka z wydania
#     daijro/camoufox przypięta wersją i sumą SHA-256 dla amd64 i arm64 (przejrzana). Od 158 paczka (1,3 GB, 2,6 GB po
#     rozpakowaniu) trzyma fonty wszystkich systemów raz, w grupach fonts/<litery systemów> (fonts/groups.json, readBy).
#     Od 159.0-beta.45 program i pliki wydania nazywają się Camoucat (camoucat-<wersja>-lin.<arch>.zip, camoucat-bin).
#     Zostaje ~0,75 GB (0,39 GB w warstwie gzip; było 0,35 GB): program i fonty z grup, które czyta Linux (readBy.lin:
#     L, LM, LMW, LW; 0,35 GB), więc przeglądarka udaje tylko Linuksa; bez grup macOS i Windows (M, MW, W: 1,24 GB,
#     m.in. fonty Apple i Microsoftu), bez fontów Adobe i Microsoftu z grup Linuksa (Kozuka Mincho/Gothic Pr6N, Myriad
#     Pro, Cascadia: ich licencje nie pozwalają nam ich rozpowszechniać) i bez Iosevki (0,54 GB, OFL, poza listą fontów
#     biblioteki camoufox 0.5.6). Zostają m.in.
#     Noto, DejaVu, Liberation, Ubuntu, URW, Arimo, Tinos, Cousine, STIX Two Math (OFL, Apache-2.0, GPL z wyjątkiem
#     fontów, Ubuntu Font Licence), Twemoji Mozilla (CC-BY-4.0). Asercja pilnuje, że wycięte wzorce pasują do paczki.
#     Na końcu start bez sieci: strona z data: i navigator.webdriver = false.
ARG CAMOUFOX_VERSION=159.0-beta.45
ARG CAMOUFOX_SHA256_AMD64=9caa0aad1bbb7d60fb42248347f2d3003d3b868378daae4bdbf68b28b8addf22
ARG CAMOUFOX_SHA256_ARM64=ba8e36747d22c4331104bfc27062a63318d1d22eb4543ad20067ed007a367cf2
RUN set -e; case "$(uname -m)" in x86_64) a=x86_64; s="$CAMOUFOX_SHA256_AMD64";; aarch64) a=arm64; s="$CAMOUFOX_SHA256_ARM64";; \
      *) echo "Camoufox: brak wydania dla $(uname -m)" >&2; exit 1;; esac; \
    d=/opt/jarvo/camoufox; t="$(mktemp -d)"; \
    curl -fsSL --retry 3 -o "$t/camoufox.zip" \
      "https://github.com/daijro/camoufox/releases/download/v${CAMOUFOX_VERSION}/camoucat-${CAMOUFOX_VERSION}-lin.${a}.zip" && \
    echo "$s  $t/camoufox.zip" | sha256sum -c - && \
    python3 -I -c "import json, os, re, sys, zipfile; z = zipfile.ZipFile(sys.argv[1]); lin = set(json.loads(z.read('fonts/groups.json'))['readBy']['lin']); bez = re.compile(r'__(KozMinPr6N|KozGoPr6N|MyriadPro|Cascadia|Iosevka)'); g = lambda n: n.split('/')[1] if n.startswith('fonts/') and n.count('/') > 1 else None; pomin = lambda n: (n.startswith('fontconfig/') and not n.startswith('fontconfig/linux/')) or (g(n) is not None and (g(n) not in lin or bez.search(n) is not None)); wyciete = {m.group(1) for i in z.infolist() if g(i.filename) in lin and (m := bez.search(i.filename))}; assert wyciete == {'KozMinPr6N', 'KozGoPr6N', 'MyriadPro', 'Cascadia', 'Iosevka'}, wyciete; [os.chmod(z.extract(i, sys.argv[2]), ((i.external_attr >> 16) & 0o755) | 0o444) for i in z.infolist() if not i.is_dir() and not pomin(i.filename)]" "$t/camoufox.zip" "$d" && \
    printf '%s\n' "Camoufox ${CAMOUFOX_VERSION} (MPL-2.0; program w paczce nazywa się Camoucat), kod źródłowy: https://github.com/daijro/camoufox (tag v${CAMOUFOX_VERSION})." \
      "Binarka bez zmian; Jarvo pomija fonty grup macOS i Windows, fonty Adobe i Microsoftu oraz Iosevkę z paczki. Licencje Firefoksa: about:license." > "$d/JARVO-ZRODLO.txt" && \
    HOME="$t" /opt/jarvo/venv/bin/python -c "from camoufox.sync_api import Camoufox; from camoufox import DefaultAddons; c = Camoufox(executable_path='$d/camoucat-bin', ff_version=${CAMOUFOX_VERSION%%.*}, headless=True, os='linux', geoip=False, exclude_addons=[DefaultAddons.UBO], firefox_user_prefs={'media.gmp-manager.updateEnabled': False}, i_know_what_im_doing=True); b = c.__enter__(); p = b.new_page(); p.goto('data:text/html,<title>ok</title>'); assert p.title() == 'ok' and p.evaluate('navigator.webdriver') is False; c.__exit__(None, None, None); print('Camoufox OK')" && \
    rm -rf "$t"

# --- skrypty floty w obrazie (jarvo-stt: rozpoznawanie mowy Parakeet dla Hermesa i napisów; jarvo-tts: lektor;
#     agent-browser: nakładka, która wyłącza serwer podglądu demona przed pierwszym poleceniem)
COPY --chmod=0755 infra/bin/ /opt/jarvo/bin/
# Wiadomości głosowe: Hermes woła jarvo-stt jako lokalną komendę STT (stt.provider: local_command).
# Proces żyje tylko na czas transkrypcji; model (~0,65 GB) pobiera się raz do /opt/data/jarvo/models.
ENV HERMES_LOCAL_STT_COMMAND="/opt/jarvo/bin/jarvo-stt {input_path} --output-dir {output_dir} --language {language}" \
    JARVO_MODELS_DIR=/opt/data/jarvo/models

# --- lektor angielski bez sieci (jarvo-tts): Paradee-8M v1.0 (Apache-2.0, int8 ONNX, 9 MB) w obrazie,
#     model spaCy en_core_web_sm 3.8.0 (MIT) dla G2P misaki. Pliki przypięte sumą sha256; na końcu próba mowy.
ARG PARADEE_URL=https://huggingface.co/sahilmahendrakar/Paradee-8M-v1.0/resolve/v1.0
ARG SPACY_EN_URL=https://github.com/explosion/spacy-models/releases/download/en_core_web_sm-3.8.0/en_core_web_sm-3.8.0-py3-none-any.whl
RUN set -e; d=/opt/jarvo/models/paradee; mkdir -p "$d" /tmp/spacy-en && \
    curl -fsSL "$PARADEE_URL/onnx/paradee_int8.onnx" -o "$d/paradee_int8.onnx" && \
    curl -fsSL "$PARADEE_URL/config.json" -o "$d/config.json" && \
    curl -fsSL "$PARADEE_URL/LICENSE" -o "$d/LICENSE" && \
    curl -fsSL "$SPACY_EN_URL" -o /tmp/spacy-en/en_core_web_sm-3.8.0-py3-none-any.whl && \
    printf '%s\n' \
      "60e8f8a1bc7c546488154e9d99ecac6e9c50baf3f4b684c5b0de48ea03b698eb  $d/paradee_int8.onnx" \
      "f24046974a3a8c747affefb45c7c504263a99d5081787908b16abe8f5ac94fcd  $d/config.json" \
      "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30  $d/LICENSE" \
      "1932429db727d4bff3deed6b34cfc05df17794f4a52eeb26cf8928f7c1a0fb85  /tmp/spacy-en/en_core_web_sm-3.8.0-py3-none-any.whl" \
      | sha256sum -c - && \
    VIRTUAL_ENV=/opt/jarvo/venv uv pip install --no-deps /tmp/spacy-en/en_core_web_sm-3.8.0-py3-none-any.whl && \
    rm -rf /tmp/spacy-en && \
    /opt/jarvo/bin/jarvo-tts --sprawdz en-US-Paradee

# --- polski lektor bez sieci (jarvo-tts, domyślny lektor Wideografa): Matcha-TTS-PL v2 (machinekind, CC BY-SA 4.0),
#     dwa syntetyczne głosy wybrane przez właściciela: male_voxcpm_1 (onnx/ w repozytorium modelu) → pl-PL-Matcha-Meski
#     i female_voxcpm_2 → pl-PL-Matcha-Damski. Na głos jeden graf ONNX (model akustyczny + HiFi-GAN, 140 MB), jego
#     voices.json (wektor mówcy i stylów), do tego LICENSE, ATTRIBUTION.md (źródła danych treningowych) i karta modelu.
#     Bez .ckpt, próbek i torcha; fonemy daje espeak-ng z koła espeakng-loader, które już jest dla misaki (+0,28 GB).
#     Wariant t2 (2 kroki ODE) zamiast t4: pomiar na 4-rdzeniowym Xeonie 2,8 GHz, 2 wątki, 27 s polskiej mowy z liczbami,
#     datą i „AI”: t2 RTF 0,49–0,56, t4 0,55–0,61; Parakeet usłyszał w obu to samo (te same słowa, WER 5–7 % = zapis
#     cyfr przez rozpoznawanie, nie błędy wymowy), RAM ~0,41 GB na głos w obu. Wolniejszy t4 nic nie daje.
#     Przegląd 2026-10-11 (repozytorium modelu z 2026-10-02, przypięta rewizja z 2026-10-10): pliki = same wagi ONNX
#     i JSON-y przypięte sha256 (kod fonemizera jest w repo Jarvo, jarvo_tts_matcha.py). Na końcu próba mowy obu głosów.
ARG MATCHA_PL_URL=https://huggingface.co/machinekind/Matcha-TTS-PL/resolve/93744740ae645648c003abb09e8c617d9c5e34cd
RUN set -e; d=/opt/jarvo/models/matcha-pl; mkdir -p "$d/meski" "$d/damski" && \
    curl -fsSL --retry 3 "$MATCHA_PL_URL/onnx/matcha_pl_t2.onnx" -o "$d/meski/matcha_pl_t2.onnx" && \
    curl -fsSL --retry 3 "$MATCHA_PL_URL/onnx/voices.json" -o "$d/meski/voices.json" && \
    curl -fsSL --retry 3 "$MATCHA_PL_URL/onnx/female_voxcpm_2/matcha_pl_t2.onnx" -o "$d/damski/matcha_pl_t2.onnx" && \
    curl -fsSL --retry 3 "$MATCHA_PL_URL/onnx/female_voxcpm_2/voices.json" -o "$d/damski/voices.json" && \
    curl -fsSL --retry 3 "$MATCHA_PL_URL/LICENSE" -o "$d/LICENSE" && \
    curl -fsSL --retry 3 "$MATCHA_PL_URL/ATTRIBUTION.md" -o "$d/ATTRIBUTION.md" && \
    curl -fsSL --retry 3 "$MATCHA_PL_URL/README.md" -o "$d/README.md" && \
    printf '%s\n' \
      "e2a2ea8bc43fa60ec731299e10dda57459c7375c4f5d40d6506f0514fec2884a  $d/meski/matcha_pl_t2.onnx" \
      "89dd8a22e99c1a62c14e6c7fce506708812eb1af8391e2862931ba999e3710b7  $d/meski/voices.json" \
      "1e2281636960b30906d79c90288527efa54f00b7ee1117e22b5d359e60430ba5  $d/damski/matcha_pl_t2.onnx" \
      "3c5796e3263b1896bab6a480e7f424c746e3fbcc70bb6434339e8272b9812fd3  $d/damski/voices.json" \
      "28a9529c7d0bb4dc51f4bf5c116a3d16ef247a052f7591466768ddf563fd1cf5  $d/LICENSE" \
      "b661c506b222e914fa03fcdb9a505164f3fcd880983c205c20353381d05bd2c5  $d/ATTRIBUTION.md" \
      "61363f244e4e85534ef47d0d85e3bedd64f9ac384fbab16bef5fc06dd7daae6f  $d/README.md" \
      | sha256sum -c - && \
    printf '%s\n' "Matcha-TTS-PL v2 (machinekind), CC BY-SA 4.0: https://huggingface.co/machinekind/Matcha-TTS-PL" \
      "Rewizja: ${MATCHA_PL_URL##*/}. Pliki bez zmian: meski/ = onnx/ (male_voxcpm_1)," \
      "damski/ = onnx/female_voxcpm_2/. Źródła danych treningowych: ATTRIBUTION.md, licencja: LICENSE." \
      "Głosy są syntetyczne (VoxCPM2, nie nagrania ani klony ludzi): mowę oznaczamy jako syntetyczną." \
      "Fonemizer (port english/polish_*cleaners.py, CC BY-SA 4.0): /opt/jarvo/bin/jarvo_tts_matcha.py." > "$d/JARVO-ZRODLO.txt" && \
    /opt/jarvo/bin/jarvo-tts --sprawdz pl-PL-Matcha-Meski pl-PL-Matcha-Damski

# --- claude-seo: runtime skryptów dla skilli SEO (ten sam commit co w vendor/skills.lock.yaml).
# Playwright przypięty do wersji, której Chromium jest w obrazie (requirements-claude-seo.txt).
RUN set -e; git init -q /opt/jarvo/vendor/claude-seo && cd /opt/jarvo/vendor/claude-seo && \
    git remote add origin https://github.com/AgriciDaniel/claude-seo && \
    git fetch -q --depth 1 origin "$CLAUDE_SEO_REV" && git checkout -q FETCH_HEAD && rm -rf .git && \
    uv venv /opt/jarvo/venvs/claude-seo --python 3.12 && \
    VIRTUAL_ENV=/opt/jarvo/venvs/claude-seo uv pip install -r requirements.txt \
      -c /opt/jarvo/python/requirements-claude-seo.txt && \
    /opt/jarvo/venvs/claude-seo/bin/python -c "from playwright.sync_api import sync_playwright as s; p = s().start(); p.chromium.launch().close(); p.stop(); print('claude-seo playwright → Chromium OK')"
ENV CLAUDE_PLUGIN_ROOT=/opt/jarvo/vendor/claude-seo
ENV CLAUDE_SEO_PYTHON=/opt/jarvo/venvs/claude-seo/bin/python

# --- branding Jarvo w dashboardzie Hermesa (MIT; licencja i autorzy: docs/SOURCES.md):
#     favicon, tytuł karty, nazwa w menu, powłoka /jarvo, strona logowania (kroje OFL z hq/web/fonts/kroje)
#     i klucz jednorazowy w dostawcy logowania „basic” (infra/bin/jarvo-klucz, docs/HQ.md §5).
COPY branding/ /tmp/jarvo-brand/
COPY hq/web/fonts/kroje/kroje.css hq/web/fonts/kroje/instrument-serif-*.woff2 hq/web/fonts/kroje/inter-*.woff2 \
     hq/web/fonts/kroje/jetbrains-mono-*.woff2 hq/web/fonts/kroje/caveat-latin*.woff2 /tmp/jarvo-brand/kroje/
RUN python3 /tmp/jarvo-brand/patch_dashboard.py /tmp/jarvo-brand && rm -rf /tmp/jarvo-brand

# --- usługa s6 `dashboard` (katalog źródłowy obrazu Hermesa): twardy limit zatrzymania 30 s. Bez niego s6 czeka,
#     aż proces sam się zamknie, a otwarte strumienie przeglądarki potrafią wstrzymać restart dashboardu
#     (docs/HQ.md „Powłoka”). Brak katalogu = inny układ obrazu bazowego: build ma się wtedy wywrócić.
RUN test -f /etc/s6-overlay/s6-rc.d/dashboard/run && \
    printf '30000\n' > /etc/s6-overlay/s6-rc.d/dashboard/timeout-kill

# --- katalogi punktów montowania (zawartość z wolumenów). Bez `chmod -R`: przepisałby cały
#     /opt/jarvo do nowej warstwy (+2,7 GB); instalatory i tak zostawiają pliki czytelne dla wszystkich.
RUN mkdir -p /opt/jarvo/repo /opt/jarvo/build /opt/jarvo/secrets && \
    chmod a+rx /opt/jarvo /opt/jarvo/repo /opt/jarvo/build /opt/jarvo/bin

ENV JARVO_KNOWLEDGE_DIR=/opt/data/jarvo/knowledge \
    JARVO_MISSIONS_DIR=/opt/data/jarvo/missions \
    JARVO_HERMES_SRC=/opt/hermes \
    HERMES_WRITE_SAFE_ROOT=/opt/data

LABEL org.opencontainers.image.title="jarvo-hermes" \
      org.opencontainers.image.description="Hermes Agent + narzędzia floty Jarvo"
# Entrypoint i CMD dziedziczone z obrazu Hermesa (s6-overlay).
