"""Styki redakcji wyników narzędzi Hermesa."""
from __future__ import annotations

import logging

from jarvo.wtyczki import wywolaj


def _redaguj(tekst):
    try:
        from agent.redact import redact_sensitive_text
    except ImportError:
        return tekst
    return redact_sensitive_text(tekst, force=True)


def _home():
    try:
        from hermes_constants import get_hermes_home
    except ImportError:
        return None
    return str(get_hermes_home())


_HERMES = {"redaguj": _redaguj, "hermes_home": _home, "warning": logging.getLogger(__name__).warning}


def hak_wyniku(tool_name="", result=None, **_kw):
    if isinstance(result, str):
        return wywolaj(_HERMES, "hak_wyniku", tool_name, result)
    return None


def hak_terminala(command="", output=None, **_kw):
    if isinstance(output, str):
        return wywolaj(_HERMES, "hak_terminala", command, output)
    return None


def maskuj_wynik(wynik):
    if isinstance(wynik, (str, list, dict)):
        return wywolaj(_HERMES, "maskuj_wynik", wynik)
    return wynik


def middleware(*, tool_name="", args=None, next_call, **_kw):
    return maskuj_wynik(next_call(args))
