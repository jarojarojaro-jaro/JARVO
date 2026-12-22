"""Wtyczka jarvo-przegladarka: zakładanie nowych kont agenta z hasłem z sejfu Hermesa
(docs/KOMPUTER.md „Przeglądarka agentów floty”).

Cienki styk Pythona: rejestracja narzędzia `browser_vault_new_login` (toolset `browser`) i wywołania API Hermesa
w przypiętej sesji. Decyzje i cała logika wtyczki są w programie w Ruście (`jarvo-komputer przegladarka-plugin`):
to Rust waliduje wywołanie, tworzy hasło, prowadzi sejf i kanał `browser_vault` oraz buduje wynik. Python przekazuje
do programu prywatnym potokiem JSON Lines tylko wywołania zaufanych funkcji Hermesa (sejf, klasyfikator pól, redakcja,
gniazdo nadzorcy) i wykonuje je w sesji Hermesa. Hasło nigdy nie trafia do argumentów CLI, wyniku narzędzia ani
dziennika; jest wymieniane wyłącznie w pamięci prywatnego potoku.
"""
from __future__ import annotations

import contextlib
import json
import logging
import math
import os
import subprocess
from pathlib import Path
from typing import Any

logger = logging.getLogger(__name__)

NOWE_KONTO = "browser_vault_new_login"
DLUGOSC = 24                                  # domyślna długość hasła; zakres DLUGOSC_MIN..DLUGOSC_MAX
DLUGOSC_MIN, DLUGOSC_MAX = 12, 64
SYMBOLE = "-_.!@#%+="                          # bez cudzysłowów, ukośników i spacji: przechodzą przez każdy formularz
DALEJ = ("Wpisz identyfikator w pole e-mail albo loginu przez browser_exec, dokończ formularz i wyślij go; "
         "później logujesz się na to konto przez browser_vault (action=\"fill\") z tym uchwytem.")

SCHEMAT_NOWE_KONTO = {
    "name": NOWE_KONTO,
    "description": (
        "Zakłada NOWE konto agenta na otwartej stronie rejestracji: tworzy silne hasło, zapisuje je w sejfie Hermesa "
        "dla originu tej strony i wpisuje je w każde widoczne pole hasła (hasło i powtórzenie), a Ty dostajesz tylko "
        "uchwyt sejfu i liczbę wypełnionych pól. Hasła nigdy nie wymyślasz, nie wpisujesz sam, nie zapisujesz w plikach "
        "ani nie podajesz w rozmowie; identyfikator (e-mail albo login konta agenta) wpisujesz sam przez browser_exec. "
        "Do istniejącego konta służy browser_vault (action=\"list\" i action=\"fill\")."
    ),
    "parameters": {
        "type": "object",
        "properties": {
            "identifier": {"type": "string", "description": "E-mail albo login konta agenta, którym rejestrujesz konto."},
            "label": {"type": "string", "description": "Krótka nazwa serwisu dla wpisu w sejfie (domyślnie host strony)."},
            "dlugosc": {"type": "integer", "minimum": DLUGOSC_MIN, "maximum": DLUGOSC_MAX,
                        "description": f"Długość hasła, domyślnie {DLUGOSC}; mniej tylko, gdy strona ma limit."},
            "znaki": {"type": "boolean",
                      "description": "Czy hasło ma symbole (domyślnie tak: litery, cyfry i kilka bezpiecznych "
                                     "symboli); false, gdy strona przyjmuje tylko litery i cyfry."},
        },
        "required": ["identifier"],
    },
}

_WYJATKI = {
    "TypeError": TypeError,
    "ValueError": ValueError,
    "OverflowError": OverflowError,
    "AttributeError": AttributeError,
    "ImportError": ImportError,
    "ModuleNotFoundError": ModuleNotFoundError,
    "KeyError": KeyError,
    "IndexError": IndexError,
    "OSError": OSError,
    "PermissionError": PermissionError,
    "FileNotFoundError": FileNotFoundError,
    "RuntimeError": RuntimeError,
    "TimeoutError": TimeoutError,
}


def _wyjatek(typ: str, tekst: str) -> BaseException:
    klasa = _WYJATKI.get(typ)
    if klasa is None:
        return RuntimeError(f"{typ}: {tekst}" if typ else tekst)
    return klasa(tekst)


def _binarka() -> Path:
    """Program Komputera: JARVO_KOMPUTER_BIN (próby), potem <app>/jarvo/jarvo-komputer[.exe]."""
    ze_zmiennej = os.environ.get("JARVO_KOMPUTER_BIN", "").strip()
    if ze_zmiennej:
        return Path(ze_zmiennej)
    nazwa = "jarvo-komputer.exe" if os.name == "nt" else "jarvo-komputer"
    here = Path(__file__).resolve()
    for katalog in here.parents:
        kandydat = katalog / "jarvo" / nazwa
        if kandydat.is_file():
            return kandydat
    raise FileNotFoundError(f"brak binarki Komputera ({nazwa}) obok wtyczki; ustaw JARVO_KOMPUTER_BIN")


def _przygotuj(wartosc: Any) -> Any:
    """Wartości, których JSON i Rust nie przeniosą wprost: duże liczby całkowite i nieskończoności jako tekst."""
    if isinstance(wartosc, bool):
        return wartosc
    if isinstance(wartosc, int):
        if -(1 << 63) <= wartosc < (1 << 64):
            return wartosc
        return str(wartosc)
    if isinstance(wartosc, float):
        if math.isnan(wartosc) or math.isinf(wartosc):
            return str(wartosc)
        return wartosc
    if isinstance(wartosc, dict):
        return {k: _przygotuj(v) for k, v in wartosc.items()}
    if isinstance(wartosc, (list, tuple)):
        return [_przygotuj(v) for v in wartosc]
    return wartosc


def _zebierz_znaki(wartosc: Any, zbior: set[str]) -> None:
    if isinstance(wartosc, str):
        zbior.update(wartosc)
    elif isinstance(wartosc, dict):
        for klucz, wart in wartosc.items():
            _zebierz_znaki(klucz, zbior)
            _zebierz_znaki(wart, zbior)
    elif isinstance(wartosc, (list, tuple)):
        for wart in wartosc:
            _zebierz_znaki(wart, zbior)


def _zamien_surogaty(wartosc: Any, mapa: dict[int, str], odwrotna: dict[str, str],
                     zajete: set[str]) -> Any:
    """Samotne surrogaty Pythona (np. ucięte emoji) na wolne znaki prywatne; Rust widzi poprawny UTF-8."""
    if isinstance(wartosc, str):
        if not any(0xd800 <= ord(z) <= 0xdfff for z in wartosc):
            return wartosc
        wynik = []
        for z in wartosc:
            kod = ord(z)
            if 0xd800 <= kod <= 0xdfff:
                if kod not in mapa:
                    for numer in range(0xf0000, 0xffffe):
                        znak = chr(numer)
                        if znak not in zajete and znak not in odwrotna:
                            mapa[kod] = znak
                            odwrotna[znak] = z
                            break
                    else:
                        raise UnicodeError("brak znaku prywatnego dla surogatu")
                wynik.append(mapa[kod])
            else:
                wynik.append(z)
        return "".join(wynik)
    if isinstance(wartosc, dict):
        return {_zamien_surogaty(k, mapa, odwrotna, zajete): _zamien_surogaty(v, mapa, odwrotna, zajete)
                for k, v in wartosc.items()}
    if isinstance(wartosc, list):
        return [_zamien_surogaty(v, mapa, odwrotna, zajete) for v in wartosc]
    if isinstance(wartosc, tuple):
        return tuple(_zamien_surogaty(v, mapa, odwrotna, zajete) for v in wartosc)
    return wartosc


def _odwroc_surogaty(wartosc: Any, odwrotna: dict[str, str]) -> Any:
    if isinstance(wartosc, str):
        if not any(z in odwrotna for z in wartosc):
            return wartosc
        return "".join(odwrotna.get(z, z) for z in wartosc)
    if isinstance(wartosc, dict):
        return {_odwroc_surogaty(k, odwrotna): _odwroc_surogaty(v, odwrotna) for k, v in wartosc.items()}
    if isinstance(wartosc, list):
        return [_odwroc_surogaty(v, odwrotna) for v in wartosc]
    return wartosc


def _obsluga(stan: dict[str, Any]):
    """Zaufane funkcje Hermesa dla programu w Ruście; każda woła prawdziwe API w procesie Hermesa."""

    def bv():
        from tools import browser_vault_tool as modul
        return modul

    def importy():
        try:
            from agent.redact import register_vault_redaction_value  # noqa: F401
            from agent.vault_login_classifier import build_fill_js  # noqa: F401
            from agent.vault_store import get_vault_store, scrub_secret_from_text  # noqa: F401
            from tools import browser_vault_tool as bv_modul  # noqa: F401
        except Exception as e:                                   # noqa: BLE001 - Hermes bez sejfu albo bez cryptography
            return {"ok": False, "typ": type(e).__name__}
        return {"ok": True}

    def focus_bound_origin(tid):
        bv()._focus_bound_origin(tid, "", "login")
        return None

    def current_page_check(tid):
        strona = bv()._current_page_check(tid)
        stan["strona"] = strona
        if strona is None:
            return {"obecna": False}
        return {"obecna": True, "origin": getattr(strona, "origin", None)}

    def unreadable_page_refusal(tid, komunikat):
        funkcja = getattr(bv(), "_unreadable_page_refusal", None)
        if callable(funkcja):
            return {"ma": True, "wynik": funkcja(tid, komunikat)}
        return {"ma": False}

    def zapisz_cm(cm):
        stan["nastepny_cm"] += 1
        token = stan["nastepny_cm"]
        stan["cm"][token] = cm
        return token

    def pinned_enter(tid):
        funkcja = getattr(bv(), "_pinned_page_session", None)
        cm = funkcja(tid, stan.get("strona")) if callable(funkcja) else contextlib.nullcontext(None)
        odmowa = cm.__enter__()
        return {"token": zapisz_cm(cm), "odmowa": odmowa}

    def pinned_exit(token):
        cm = stan["cm"].pop(token, None)
        if cm is not None:
            cm.__exit__(None, None, None)
        return None

    def stamps_enter(tid, nonce):
        funkcja = getattr(bv(), "_stamps_removed", None)
        cm = funkcja(tid, nonce) if callable(funkcja) else contextlib.nullcontext()
        cm.__enter__()
        return {"token": zapisz_cm(cm)}

    def stamps_exit(token):
        cm = stan["cm"].pop(token, None)
        if cm is not None:
            cm.__exit__(None, None, None)
        return None

    def build_inspection_js(nonce):
        from agent.vault_login_classifier import LoginControl, build_inspection_js as buduj  # noqa: F401
        return buduj(nonce)

    def eval_js(tid, wyrazenie):
        return bv()._eval_js(tid, wyrazenie)

    def parse_json_result(raw):
        return bv()._parse_json_result(raw)

    def login_control(r):
        from agent.vault_login_classifier import LoginControl
        p = LoginControl.from_dict(r)
        return {"index": p.index, "type": p.type}

    def nowe_haslo_hook(dlugosc, znaki):
        return nowe_haslo(dlugosc, znaki)

    def vault_add(kind, label, secret, origin):
        from agent.vault_store import get_vault_store
        sejf = get_vault_store()
        meta = sejf.add_item(kind, label, secret, origin=origin)
        stan["sejf"] = sejf
        return meta.id

    def vault_remove(item_id):
        sejf = stan.get("sejf")
        sejf.remove_item(item_id)
        return None

    def redact_register(haslo):
        from agent.redact import register_vault_redaction_value
        register_vault_redaction_value(haslo)
        return None

    def build_fill_js(fills, origin, nonce):
        from agent.vault_login_classifier import build_fill_js as buduj
        return buduj(fills, expected_origin=origin, nonce=nonce)

    def eval_js_secret(tid, wyrazenie):
        return bv()._eval_js_secret(tid, wyrazenie)

    def read_back(tid, fills, nonce, origin):
        funkcja = getattr(bv(), "_read_back", None)
        if not callable(funkcja):
            return {"ma": False}
        return {"ma": True, "wynik": funkcja(tid, fills, nonce, origin)}

    def scrub_secret(tekst, sekret):
        from agent.vault_store import scrub_secret_from_text
        return scrub_secret_from_text(tekst, sekret)

    def warning(tekst):
        logger.warning("%s", tekst)
        return None

    return {
        "importy": importy,
        "focus_bound_origin": focus_bound_origin,
        "current_page_check": current_page_check,
        "unreadable_page_refusal": unreadable_page_refusal,
        "pinned_enter": pinned_enter,
        "pinned_exit": pinned_exit,
        "stamps_enter": stamps_enter,
        "stamps_exit": stamps_exit,
        "build_inspection_js": build_inspection_js,
        "eval_js": eval_js,
        "parse_json_result": parse_json_result,
        "login_control": login_control,
        "nowe_haslo": nowe_haslo_hook,
        "vault_add": vault_add,
        "vault_remove": vault_remove,
        "redact_register": redact_register,
        "build_fill_js": build_fill_js,
        "eval_js_secret": eval_js_secret,
        "read_back": read_back,
        "scrub_secret": scrub_secret,
        "warning": warning,
    }


def _uruchom(żądanie: dict[str, Any]) -> str:
    """Jedna rozmowa z programem w Ruście: żądanie, wywołania zwrotne Hermesa i wynik (bez dziennika treści)."""
    binarka = _binarka()
    dodatkowe = {}
    if os.name == "nt":
        dodatkowe["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    proc = subprocess.Popen(
        [str(binarka), "przegladarka-plugin"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="strict",
        bufsize=1,
        **dodatkowe,
    )
    mapa: dict[int, str] = {}
    odwrotna: dict[str, str] = {}
    zajete: set[str] = set()
    przygotowane = _przygotuj(żądanie)
    _zebierz_znaki(przygotowane, zajete)
    zadanie_zamienione = _zamien_surogaty(przygotowane, mapa, odwrotna, zajete)
    stan: dict[str, Any] = {"strona": None, "cm": {}, "nastepny_cm": 0, "sejf": None}
    obsluga = _obsluga(stan)
    bledy: dict[int, BaseException] = {}
    nastepny_blad = 0
    try:
        proc.stdin.write(json.dumps(zadanie_zamienione, ensure_ascii=False, separators=(",", ":")) + "\n")
        proc.stdin.flush()
        for linia in proc.stdout:
            if not linia.strip():
                continue
            wiadomosc = _odwroc_surogaty(json.loads(linia), odwrotna)
            typ = wiadomosc.get("typ")
            if typ == "wynik":
                return wiadomosc.get("tekst", "")
            if typ == "blad":
                raise _wyjatek(wiadomosc.get("typ_bledu") or "RuntimeError", wiadomosc.get("tekst") or "")
            if typ == "wyjatek":
                id_bledu = wiadomosc.get("id_bledu")
                if id_bledu in bledy:
                    raise bledy[id_bledu]
                raise _wyjatek(wiadomosc.get("typ_bledu") or "RuntimeError", wiadomosc.get("tekst") or "")
            ident = wiadomosc.get("id")
            operacja = wiadomosc.get("op")
            argumenty = wiadomosc.get("args")
            if not isinstance(argumenty, list):
                argumenty = []
            try:
                wynik = obsluga[operacja](*argumenty)
                odpowiedz = {"id": ident, "wynik": wynik}
            except Exception as e:
                nastepny_blad += 1
                id_bledu = nastepny_blad
                bledy[id_bledu] = e
                odpowiedz = {"id": ident, "blad": {"typ": type(e).__name__, "tekst": str(e), "id": id_bledu}}
            zajete_odp: set[str] = set()
            _zebierz_znaki(odpowiedz, zajete_odp)
            odpowiedz_zamieniona = _zamien_surogaty(odpowiedz, mapa, odwrotna, zajete_odp)
            try:
                tekst = json.dumps(odpowiedz_zamieniona, ensure_ascii=False, separators=(",", ":"))
            except Exception as e:
                nastepny_blad += 1
                id_bledu = nastepny_blad
                bledy[id_bledu] = e
                blad_obj = {"id": ident, "blad": {"typ": type(e).__name__, "tekst": str(e), "id": id_bledu}}
                zajete_b: set[str] = set()
                _zebierz_znaki(blad_obj, zajete_b)
                tekst = json.dumps(_zamien_surogaty(blad_obj, mapa, odwrotna, zajete_b),
                                   ensure_ascii=False, separators=(",", ":"))
            proc.stdin.write(tekst + "\n")
            proc.stdin.flush()
        raise RuntimeError("jarvo-komputer przegladarka-plugin zakończył się bez wyniku")
    finally:
        try:
            if proc.stdin is not None:
                proc.stdin.close()
        except Exception:
            pass
        try:
            if proc.stdout is not None:
                proc.stdout.close()
        except Exception:
            pass
        try:
            proc.wait(timeout=5)
        except Exception:
            try:
                proc.kill()
            except Exception:
                pass
            try:
                proc.wait(timeout=5)
            except Exception:
                pass


def nowe_haslo(dlugosc: int = DLUGOSC, znaki: bool = True) -> str:
    """Hasło z programu w Ruście: małe i wielkie litery, cyfry i (przy `znaki`) symbole z SYMBOLE, każda grupa co najmniej raz."""
    return _uruchom({"tryb": "nowe_haslo", "dlugosc": dlugosc, "znaki": bool(znaki)})


_NOWE_HASLO_ORYGINAL = nowe_haslo


def obsluz_nowe_konto(args: Any, **kw: Any) -> str:
    """Handler narzędzia: ogrodzenie strony jak inne narzędzia sejfu (dzierżawa Bot Desktop), wynik bez hasła."""
    args = args if isinstance(args, dict) else {}
    tid = kw.get("task_id")
    hook_haslo = nowe_haslo is not _NOWE_HASLO_ORYGINAL

    def zadanie() -> str:
        return _uruchom({"tryb": "obsluz", "args": args, "task_id": tid, "hook_haslo": hook_haslo})
    try:
        from tools import browser_vault_tool as bv
    except ImportError:
        return zadanie()                                     # Hermes bez sejfu: program powie to samo jednym błędem
    return bv._fenced_page_op(tid, zadanie)


def register(ctx) -> None:
    try:
        from tools import browser_vault_tool as bv           # Hermes z sejfem: ta sama bramka co browser_vault
    except Exception as e:                                   # noqa: BLE001 - Hermes bez sejfu: bez narzędzia
        logger.info("jarvo-przegladarka: bez %s (sejf Hermesa niedostępny: %s)", NOWE_KONTO, e)
        return
    ctx.register_tool(name=NOWE_KONTO, toolset="browser", schema=SCHEMAT_NOWE_KONTO, handler=obsluz_nowe_konto,
                      check_fn=bv._check_vault_available, emoji="🔐",
                      description="Nowe konto agenta: hasło z sejfu Hermesa wpisane w formularz rejestracji")
