"""Model Hermesa dla skarbca wiedzy: `model.py kompilacja|wiedza <argumenty>` i wywołania z wtyczki jarvo-wiedza."""
from __future__ import annotations

import contextlib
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


def _zapytaj(**kw):
    """Zadanie pomocnicze Hermesa; o przejściu na dostawcę zapasowego decyduje biblioteka Jarva."""
    from agent.auxiliary_client import aux_progress_hook, call_llm
    odpowiedz = blad = None

    def wywolaj(nazwa, provider, model):
        nonlocal odpowiedz, blad
        try:
            odpowiedz = call_llm(task=nazwa, **({} if provider is None else {"provider": provider, "model": model}), **kw)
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
        if not wiedza({"call_llm": wywolaj, "konfiguracja": konfiguracja}, "sk.zadanie_z_zapasem", task=ZADANIE):
            raise blad
    return odpowiedz


def zapytaj(system: str, user: str, max_tokens: int, temperatura: float) -> str:
    odp = _zapytaj(messages=[{"role": "system", "content": system}, {"role": "user", "content": user}],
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


def _model(system, user, max_tokens):
    try:
        return zapytaj(system, user, max_tokens, 0.1)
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
    api["model"] = lambda s, u, n: zapytaj(s, u, n, 0.1)
    return wiedza(api, "main", argv=argv[1:])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
