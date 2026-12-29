"""Jedno pytanie do modelu zadań w tle Jarva (auxiliary.jarvo_wiedza profilu jarvo) dla panelu (hq/plugin/aktualizacje.py):
{system, tresc, tokeny} JSON-em na stdin, sama odpowiedź na stdout. Uruchamia Python Hermesa. Bez myślenia, a gdy dostawca
nie odpowie, pytanie idzie do modeli zapasowych profilu. Kod wyjścia 1: żaden nie odpowiedział.
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

CISZA_S = 45   # sekund bez słowa od dostawcy, po których pytanie idzie do następnego


def _bez_myslenia(dostawca: str) -> dict:
    """Command Code myśli mimo `none`; wyłącza je tylko `off`, którego inni nie znają."""
    return {"timeout": CISZA_S, "extra_body": {"reasoning_effort": "off" if dostawca.startswith("commandcode") else "none"}}


def _tekst(odp) -> str:
    try:
        wybor = (odp["choices"] if isinstance(odp, dict) else odp.choices)[0]
        wiadomosc = wybor["message"] if isinstance(wybor, dict) else wybor.message
        tekst = wiadomosc["content"] if isinstance(wiadomosc, dict) else wiadomosc.content
    except (KeyError, AttributeError, IndexError, TypeError):
        return ""
    return tekst.strip() if isinstance(tekst, str) else ""


def zapytaj(p: dict) -> str:
    from agent.auxiliary_client import aux_progress_hook, call_llm
    from hermes_cli.config import load_config_readonly

    cfg = load_config_readonly()
    glowny = str(((cfg.get("auxiliary") or {}).get("jarvo_wiedza") or {}).get("provider") or "")
    proby = [(glowny, {})]
    for w in cfg.get("fallback_providers") or []:
        dostawca, model = str((w or {}).get("provider") or ""), str((w or {}).get("model") or "")
        if dostawca and model and dostawca != glowny:
            proby.append((dostawca, {"provider": dostawca, "model": model}))
    for dostawca, wybor in proby:
        try:
            with aux_progress_hook(lambda: None):       # odpowiedź strumieniem: limit czasu liczy ciszę dostawcy
                odp = call_llm(task="jarvo_wiedza", max_tokens=p["tokeny"], temperature=0.1, **_bez_myslenia(dostawca), **wybor,
                               messages=[{"role": "system", "content": p["system"]}, {"role": "user", "content": p["tresc"]}])
        except Exception as e:  # noqa: BLE001  klasę błędu daje dostawca, pytanie idzie do następnego
            print(f"{dostawca or 'domyślny'}: {type(e).__name__}", file=sys.stderr)
            continue
        if tekst := _tekst(odp):
            return tekst
    return ""


def main() -> int:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import kompilacja

    p = json.load(sys.stdin)
    kompilacja.model_profilu(os.environ.get("JARVO_WIEDZA_PROFIL") or "jarvo")     # HERMES_HOME, kod i klucze profilu
    tekst = zapytaj(p)
    print(tekst)
    return 0 if tekst else 1


if __name__ == "__main__":
    sys.exit(main())
