"""Styki redakcji wyników narzędzi Hermesa."""
from __future__ import annotations

import logging

from jarvo.wtyczki import wywolaj


def _redaguj(tekst):
    """Wynik narzędzia to często kod: bez `code_file` agent widziałby `***` zamiast `api_key = "test"` i zapisał
    gwiazdki z powrotem do pliku, a bez `redact_url_credentials` zostawałby `?token=…` w adresie."""
    try:
        from agent.redact import redact_sensitive_text
    except ImportError:
        return tekst
    return redact_sensitive_text(tekst, force=True, code_file=True, redact_url_credentials=True)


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


def _po_napisach(x):
    if isinstance(x, str):
        return wywolaj(_HERMES, "maskuj_wynik", x)
    if isinstance(x, dict):
        return {k: _po_napisach(v) for k, v in x.items()}
    if isinstance(x, list):
        return [_po_napisach(v) for v in x]
    return x


def maskuj_wynik(wynik):
    if not isinstance(wynik, (str, list, dict)):
        return wynik
    try:
        return wywolaj(_HERMES, "maskuj_wynik", wynik)
    except Exception:  # noqa: BLE001 - bajty, NaN albo za głęboka struktura nie przejdą przez JSON: napis po napisie
        return _po_napisach(wynik)


def middleware(*, tool_name="", args=None, next_call, **_kw):
    return maskuj_wynik(next_call(args))
