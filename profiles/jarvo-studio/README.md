# jarvo-studio: marketing i kreacja

Grafiki, copy i kampanie (filmy: [jarvo-wideo](../jarvo-wideo/README.md), Studio pisze brief). Spec: [docs/FLEET.md](../../docs/FLEET.md#jarvo-studio-marketing-i-kreacja).

| Element | Zawartość |
|---|---|
| `SOUL.md` | main prompt: marka jako prawo, format przed kreacją, kod przed AI dla tekstu, publikacja tylko za zgodą |
| `skills/studio/` | 7: pakiet-kampanii (+ brief wideo), grafika-social (+ szablon HTML), generacja-ai (obrazy), formaty-platform (+ specs), copy-pl (+ sito AI-izmów), zywy-obraz (zdjęcie → pętla 5 s, warstwy PSD; lemo-wake), publikacja |
| skille zewnętrzne | 28: marketingskills (11), Anthropic (3), Hermes (7), impeccable (1), lemo-wake (2: `lemo-wake`, `lemo-wake-layers`; CC BY-NC 4.0, komercyjnie za zgodą autora), wspólny `konwersja-plikow` (plik → inny format: zdjęcia, wideo, audio, PDF, Word; plik bez metadanych, np. GPS albo autor dokumentu), wspólny `odczyt-ekranu` (tekst ze zrzutu ekranu, skanu albo PDF: Indra OCR, zapas Tesseract), wspólny `hooki` (trzy warstwy hooka, 18 taktyk), wspólny `izometria` (figury izometryczne ze świeceniem: PNG na social, seria ikon w palecie marki): `vendor/skills.lock.yaml` |
| `scripts/` | `render_html.cjs` (HTML → PNG w wielu rozmiarach), `jarvo skrypt check_media` (wymiary/długość/waga vs platformy), `jarvo skrypt lemo_wake` (instalacja lemo-wake raz: przypięty commit, pakiety, ścieżki modeli; `uruchom -- <polecenie>`: zmienne lemo-wake bez `eval`) |
| `config.yaml` | model strong; `image_gen` przez OpenRouter; publikacja/reklamy/wysyłki → eskalacja |
| `quality/rubric.md` | rubryka jakości (samokontrola i evals) |
