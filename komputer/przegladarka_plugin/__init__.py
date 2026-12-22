"""Styk przypiętej sesji Hermesa z jarvo-komputer przegladarka-plugin."""
from __future__ import annotations

import contextlib
import json
import logging
import os
import subprocess
from pathlib import Path

logger = logging.getLogger(__name__)
NOWE_KONTO = "browser_vault_new_login"
DLUGOSC, DLUGOSC_MIN, DLUGOSC_MAX = 24, 12, 64
SYMBOLE = "-_.!@#%+="
DALEJ = ('Wpisz identyfikator w pole e-mail albo loginu przez browser_exec, dokończ formularz i wyślij go; '
         'później logujesz się na to konto przez browser_vault (action="fill") z tym uchwytem.')


def _binarka():
    app = Path(os.environ.get("JARVO_REPO") or Path(__file__).resolve().parents[2])
    return os.environ.get("JARVO_KOMPUTER_BIN") or app / "jarvo" / ("jarvo-komputer.exe" if os.name == "nt" else "jarvo-komputer")


def _hermes(stos):
    """Tylko wymienione tu operacje mogą wejść do procesu Hermesa."""
    try:
        from tools import browser_vault_tool as bv
        from agent.redact import register_vault_redaction_value
        from agent.vault_login_classifier import LoginControl, build_inspection_js, build_fill_js
        from agent.vault_store import get_vault_store, scrub_secret_from_text
    except ImportError as exc:
        typ = type(exc).__name__
        return {"importy": lambda: {"ok": False, "typ": typ}}

    strona = sejf = None
    konteksty = {}

    def skup(*args):
        bv._focus_bound_origin(*args)       # oddaje _CheckedPage, który nie przejdzie przez potok; stronę czyta strona_biezaca

    def strona_biezaca(tid):
        nonlocal strona
        strona = bv._current_page_check(tid)
        return {"obecna": strona is not None, "origin": getattr(strona, "origin", None)}

    def otworz(nazwa, *args):
        funkcja = getattr(bv, nazwa, None)
        cm = funkcja(*args) if funkcja else contextlib.nullcontext()
        zakres = stos.enter_context(contextlib.ExitStack())
        konteksty[nazwa] = zakres
        return {"token": nazwa, "odmowa": zakres.enter_context(cm)}

    def opcja(nazwa, *args):
        funkcja = getattr(bv, nazwa, None)
        return {"ma": True, "wynik": funkcja(*args)} if funkcja else {"ma": False}

    def pole(dane):
        p = LoginControl.from_dict(dane)
        return {"index": p.index, "type": p.type}

    def dodaj(rodzaj, etykieta, sekret, origin):
        nonlocal sejf
        sejf = get_vault_store()
        return sejf.add_item(rodzaj, etykieta, sekret, origin=origin).id

    return {
        "importy": lambda: {"ok": True},
        "focus_bound_origin": skup,
        "current_page_check": strona_biezaca,
        "unreadable_page_refusal": lambda *a: opcja("_unreadable_page_refusal", *a),
        "pinned_enter": lambda tid: otworz("_pinned_page_session", tid, strona),
        "stamps_enter": lambda *a: otworz("_stamps_removed", *a),
        "pinned_exit": lambda token: konteksty.pop(token).close(),
        "stamps_exit": lambda token: konteksty.pop(token).close(),
        "build_inspection_js": build_inspection_js,
        "eval_js": bv._eval_js,
        "parse_json_result": bv._parse_json_result,
        "login_control": pole,
        "vault_add": dodaj,
        "vault_remove": lambda ident: sejf.remove_item(ident),
        "redact_register": register_vault_redaction_value,
        "build_fill_js": lambda pola, origin, nonce: build_fill_js(pola, expected_origin=origin, nonce=nonce),
        "eval_js_secret": bv._eval_js_secret,
        "read_back": lambda *a: opcja("_read_back", *a),
        "scrub_secret": scrub_secret_from_text,
        "warning": logger.warning,
    }


def _uruchom(**zadanie):
    with subprocess.Popen([_binarka(), "przegladarka-plugin"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8", bufsize=1,
                          creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)) as proces, contextlib.ExitStack() as stos:
        proces.stdin.write(json.dumps(zadanie) + "\n")
        funkcje = None
        bledy = {}
        for linia in proces.stdout:
            msg = json.loads(linia)
            if msg.get("typ") == "wynik":
                return msg["tekst"]
            if msg.get("typ") in ("blad", "wyjatek"):
                if msg.get("id_bledu") in bledy:
                    raise bledy[msg["id_bledu"]]
                raise RuntimeError(msg["typ_bledu"])
            if funkcje is None:
                funkcje = _hermes(stos)
            ident = msg["id"]
            try:
                wynik = funkcje[msg["op"]](*msg["args"])
                linia = json.dumps({"id": ident, "wynik": wynik})
            except Exception as exc:
                bledy[ident] = exc
                linia = json.dumps({"id": ident, "blad": {"typ": type(exc).__name__, "tekst": str(exc), "id": ident}})
            proces.stdin.write(linia + "\n")
        raise RuntimeError("Komputer Jarva zakończył połączenie bez wyniku")


def nowe_haslo(dlugosc=DLUGOSC, znaki=True):
    return _uruchom(tryb="nowe_haslo", dlugosc=dlugosc, znaki=znaki)


def obsluz_nowe_konto(args, **kw):
    tid = kw.get("task_id")

    def zadanie():
        return _uruchom(tryb="obsluz", args=args, task_id=tid)

    try:
        from tools import browser_vault_tool as bv
    except ImportError:
        return zadanie()
    return bv._fenced_page_op(tid, zadanie)


def register(ctx):
    try:
        from tools import browser_vault_tool as bv
    except ImportError:
        return
    ctx.register_tool(name=NOWE_KONTO, toolset="browser", schema=json.loads(_uruchom(tryb="schemat")),
                      handler=obsluz_nowe_konto, check_fn=bv._check_vault_available, emoji="\U0001f510",
                      description="Nowe konto agenta: hasło z sejfu Hermesa wpisane w formularz rejestracji")
