"""Model Hermesa dla skarbca wiedzy: `model.py kompilacja|wiedza <argumenty>`, `model.py pytanie` i wywołania z wtyczki jarvo-wiedza."""
from __future__ import annotations

import contextlib
import json
import os
import sys
from concurrent.futures import ThreadPoolExecutor
from contextvars import copy_context
from pathlib import Path

_repo = os.environ.get("JARVO_REPO") or str(Path(__file__).resolve().parents[1])
if _repo not in sys.path:
    sys.path.append(_repo)
from jarvo.wtyczki import wiedza  # noqa: E402

ZADANIE = "jarvo_wiedza"


CISZA_SZYBKO = 45   # sekund bez słowa od dostawcy, po których szybkie pytanie idzie do następnego


def _bez_myslenia(dostawca: str) -> dict:
    """Command Code myśli mimo `none` i `thinking: disabled`; wyłącza je tylko `off`, którego inni nie znają."""
    return {"timeout": CISZA_SZYBKO,
            "extra_body": {"reasoning_effort": "off" if dostawca.startswith("commandcode") else "none"}}


def _zapytaj(szybko: bool = False, **kw):
    """Zadanie pomocnicze Hermesa; o przejściu na dostawcę zapasowego decyduje biblioteka Jarva. `szybko`: bez myślenia."""
    from agent.auxiliary_client import aux_progress_hook, call_llm
    odpowiedz = blad = None

    def wywolaj(nazwa, provider, model):
        nonlocal odpowiedz, blad
        tryb = _bez_myslenia(provider or konfiguracja(nazwa)["glowny"]) if szybko else {}
        try:
            odpowiedz = call_llm(task=nazwa, **tryb, **({} if provider is None else {"provider": provider, "model": model}), **kw)
        except Exception as e:  # noqa: BLE001
            blad = e
            return {"blad": str(e), "status_code": getattr(e, "status_code", None)}

    def konfiguracja(nazwa):
        from hermes_cli.config import load_config_readonly
        c = load_config_readonly()
        return {"glowny": ((c.get("auxiliary") or {}).get(nazwa) or {}).get("provider") or "",
                "fallback_providers": [{k: (w or {}).get(k) for k in ("provider", "model")}
                                       for w in c.get("fallback_providers") or ()]}

    with aux_progress_hook(lambda: None):       # odpowiedź strumieniem: limit czasu liczy ciszę dostawcy
        if not wiedza({"call_llm": wywolaj, "konfiguracja": konfiguracja}, "sk.zadanie_z_zapasem", task=ZADANIE, szybko=szybko):
            raise blad
    return odpowiedz


def zapytaj(system: str, user: str, max_tokens: int, temperatura: float, szybko: bool = False) -> str:
    odp = _zapytaj(szybko, messages=[{"role": "system", "content": system}, {"role": "user", "content": user}],
                   max_tokens=max_tokens, temperature=temperatura)
    try:
        wybor = (odp["choices"] if isinstance(odp, dict) else odp.choices)[0]
        wiadomosc = wybor["message"] if isinstance(wybor, dict) else wybor.message
        tekst = wiadomosc["content"] if isinstance(wiadomosc, dict) else wiadomosc.content
    except (KeyError, AttributeError, IndexError, TypeError):
        return ""
    return tekst if isinstance(tekst, str) else ""


def rownolegle(funkcja, argumenty) -> list:
    with ThreadPoolExecutor(max_workers=len(argumenty)) as pula:
        return [z.result() for z in [pula.submit(copy_context().run, funkcja, *a) for a in argumenty]]


def _profil(nazwa: str) -> None:
    home = wiedza({}, "kompilacja.home_profilu", profil=nazwa, env=None)
    if home:
        os.environ["HERMES_HOME"] = home
    with contextlib.suppress(ImportError):
        from hermes_cli.env_loader import load_hermes_dotenv
        load_hermes_dotenv(hermes_home=Path(home) if home else None)


def _model(system, user, max_tokens, szybko=False):
    try:
        return zapytaj(system, user, max_tokens, 0.1, szybko)
    except Exception as e:  # noqa: BLE001  błąd wraca do kompilacji, która decyduje o szkicu
        return {"blad_typ": type(e).__name__, "blad_tekst": str(e)}


def main(argv: list[str]) -> int:
    if os.name == "nt":
        for f in (sys.stdout, sys.stderr):
            f.reconfigure(encoding="utf-8", errors="replace")
    api = {"model_profilu": _profil, "model": _model, "modele": lambda a: rownolegle(_model, a)}
    if argv[0] == "kompilacja":
        return wiedza(api, "kompilacja.main", argv=argv[1:], prog="kompilacja")
    _profil(os.environ.get("JARVO_WIEDZA_PROFIL") or "jarvo")
    if argv[0] == "pytanie":                    # panel: {system, tresc, tokeny} na stdin, sama odpowiedź na stdout; bez myślenia
        p = json.load(sys.stdin)
        print(zapytaj(p["system"], p["tresc"], p["tokeny"], 0.1, szybko=True))
        return 0
    api["model"] = lambda s, u, n, szybko=False: zapytaj(s, u, n, 0.1, szybko)
    return wiedza(api, "main", argv=argv[1:])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
