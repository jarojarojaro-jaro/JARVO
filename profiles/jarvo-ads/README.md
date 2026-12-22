# jarvo-ads: specjalista Ads (Meta Ads, Google Ads)

Płatne reklamy od planu po raport. Projekt i bezpieczeństwo budżetu: [docs/ADS.md](../../docs/ADS.md).

| Element | Zawartość |
|---|---|
| `SOUL.md` | main prompt: cel biznesowy, pieniądze wydaje człowiek (paczka do publikacji), uczciwe werdykty, mapa workflowów |
| `skills/ads/` | 8: plan-kampanii, plan-testu, publikacja-reczna, audyt-konta, raport-reklam, wnioski-marki, sledzenie-konwersji, zgodnosc-reklam |
| skille zewnętrzne | 8: marketingskills: `ads`, `ab-testing`, `attribution`, `analytics`, `ad-creative`; wspólne `hooki`, `konwersja-plikow` (plik → inny format albo bez metadanych) i `odczyt-ekranu` (tekst ze zrzutu ekranu, np. panel reklamowy) (`vendor/skills.lock.yaml`) |
| Polecenia | `jarvo skrypt planer` (moc testu, prognoza), `jarvo skrypt eksperyment` (P(najlepszy), werdykt), `jarvo skrypt eksport` (CSV z Ads Managera / Google Ads → dane), `jarvo skrypt paczka` (kampania → paczka do ręcznej publikacji) |
| `quality/rubric.md` | rubryka jakości (samokontrola i evals) |
