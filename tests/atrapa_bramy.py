"""Atrapa bramy Hermesa (`/v1/runs` i sesje profilu) dla testów silnika rozmów (tests/test_silnik_rozmow.py).

W procesie testu, bez sieci: `httpx.MockTransport(atrapa.obsluz)` w kliencie silnika. Przebiegi atrapy żyją na
jej własnej pętli w osobnym wątku, więc przeżywają zamknięcie i ponowny start silnika (test „restart dashboardu”).
Zachowanie jak w Hermesie 0.21.5 (sprawdzone w kodzie obrazu): `POST /v1/runs` → 202 `{run_id, status}` z
`Idempotency-Key` (to samo ciało = ten sam przebieg z `replayed`, inne ciało = 409 `idempotency_key_conflict`),
429 `rate_limit_exceeded` z `Retry-After`, strumień `data: <json>` z polem `event` i jednym słuchaczem,
`/approval` (409 `approval_not_pending`), `/steer` (409 `run_not_accepting_steer`; dopisek obcięty ze spacji, wiersz
`steer` owinięty znacznikiem OUT-OF-BAND, a spóźnione dopiski jako jeden tekst `pending_steer` sklejony „\n”),
`/stop` (409 `run_not_active`),
`POST /api/sessions` (409 `session_exists`), `PATCH /api/sessions/{id}` (`title`, `pinned`), `GET /api/model/options`
(`opcje_modeli`, kształt jak `hermes_cli.inventory.build_model_options_payload`). Tura zapisuje wiersze
do state.db profilu (schemat z obrazu, tests/data/hermes_state_schema.sql) i trzyma dzierżawę tury.

Znaczniki w treści (jak w scripts/atrapa_modelu.py): `[wolno:<s>]` odpowiedź rozłożona na <s> sekund,
`[zgoda]` prośba o zgodę przed odpowiedzią (z `czas_zgody` brama sama odmawia po tylu sekundach, bez
`approval.responded`, jak Hermes po `approvals.timeout`), `[blad]` tura nieudana, `[przerwij]` tura przerwana (restart bramy),
`[urwij]` strumień zdarzeń kończy się bez zdarzenia końcowego (przebieg trwa dalej), `[czekaj]` tura czeka na
`zwolnij()` przed zapisem wiersza właściciela (dzierżawa obcej tury).
"""
from __future__ import annotations


