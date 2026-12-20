"""Wtyczka jarvo-przegladarka: zakładanie nowych kont agenta z hasłem z sejfu Hermesa
(docs/KOMPUTER.md „Przeglądarka agentów floty”).

Narzędzie `browser_vault_new_login` (toolset `browser`, więc ma je każdy agent z przeglądarką): na stronie rejestracji
tworzy silne hasło (`secrets`), zapisuje je w lokalnym sejfie Hermesa jako wpis `login` przypięty do originu strony
i wpisuje je w każde widoczne pole hasła (hasło i powtórzenie) tym samym kanałem co `browser_vault` (`action="fill"`):
przypięcie do sprawdzonej karty (`_pinned_page_session`), inspekcja pól skryptem bez sekretu, wpis skryptem z sekretem
tylko przez gniazdo CDP nadzorcy albo stronę wtyczki, z originem sprawdzonym w tym samym skrypcie, potwierdzenie
odczytem (`_read_back`) i zdjęcie stempli po wpisie (`_stamps_removed`). Hasło nie trafia do argumentów, wyniku,
dziennika ani tekstu błędu; jego bajty są zgłoszone do redakcji wyników przeglądarki Hermesa. Bez pola hasła na stronie
nic nie jest zapisane; wpis, którego strona nie przyjęła, jest usuwany. Logowanie później: `browser_vault`
(`action="fill"`) z uchwytem z wyniku.
"""
from __future__ import annotations

import contextlib
import json
import logging
import re
import secrets
import string
from typing import Any, Optional

logger = logging.getLogger(__name__)

NOWE_KONTO = "browser_vault_new_login"
DLUGOSC = 24                                  # domyślna długość hasła; zakres DLUGOSC_MIN..DLUGOSC_MAX
DLUGOSC_MIN, DLUGOSC_MAX = 12, 64
SYMBOLE = "-_.!@#%+="                          # bez cudzysłowów, ukośników i spacji: przechodzą przez każdy formularz
_RE_TELEFON = re.compile(r"(?:\(\s*)?\+?[\d\s().-]+")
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


def nowe_haslo(dlugosc: int = DLUGOSC, znaki: bool = True) -> str:
    """Hasło z `secrets`: małe i wielkie litery, cyfry i (przy `znaki`) symbole z SYMBOLE, każda grupa co najmniej raz."""
    dlugosc = max(DLUGOSC_MIN, min(DLUGOSC_MAX, int(dlugosc)))
    grupy = [string.ascii_lowercase, string.ascii_uppercase, string.digits] + ([SYMBOLE] if znaki else [])
    alfabet = "".join(grupy)
    while True:
        haslo = "".join(secrets.choice(alfabet) for _ in range(dlugosc))
        if all(any(z in g for z in haslo) for g in grupy):
            return haslo


def _typ_identyfikatora(identyfikator: str) -> str:
    """Jak browser_vault_save_login Hermesa: email, phone albo username."""
    if "@" in identyfikator:
        return "email"
    if _RE_TELEFON.fullmatch(identyfikator) and sum(z.isdigit() for z in identyfikator) >= 7:
        return "phone"
    return "username"


def _blad(rodzaj: str, tekst: str) -> str:
    return json.dumps({"success": False, "error_type": rodzaj, "error": tekst}, ensure_ascii=False)


def _pola_hasla(bv: Any, tid: str, nonce: str) -> list:
    """Widoczne, edytowalne pola `input[type=password]` z inspekcji Hermesa (skrypt bez sekretu, stempel `nonce`)."""
    from agent.vault_login_classifier import LoginControl, build_inspection_js
    inspekcja = bv._eval_js(tid, build_inspection_js(nonce))
    surowe = bv._parse_json_result(inspekcja.get("result")) if inspekcja.get("success") else None
    if isinstance(surowe, str):
        surowe = bv._parse_json_result(surowe)
    pola = [LoginControl.from_dict(r) for r in (surowe if isinstance(surowe, list) else []) if isinstance(r, dict)]
    return [p for p in pola if p.type == "password"]


def _sprawdz_strone(bv: Any, tid: str) -> tuple[Any, Optional[str]]:
    """Skupia kartę z polem hasła i zwraca (sprawdzona_strona, origin) dla Hermesa 1.0.8."""
    bv._focus_bound_origin(tid, "", "login")
    strona = bv._current_page_check(tid)
    if strona is None:
        return None, None
    return strona, getattr(strona, "origin", None)


def _brak_strony(bv: Any, tid: str) -> str:
    komunikat = "Najpierw otwórz stronę rejestracji serwisu przez browser_exec; hasło jest zapisywane dla jej originu."
    if callable(getattr(bv, "_unreadable_page_refusal", None)):
        odmowa = bv._unreadable_page_refusal(tid, komunikat)
        if isinstance(odmowa, dict) and odmowa.get("error_type"):
            return json.dumps(odmowa, ensure_ascii=False)
    return _blad("brak_strony", komunikat)


def nowe_konto(identifier: str, label: str = "", dlugosc: int = DLUGOSC, znaki: bool = True,
               task_id: Optional[str] = None) -> str:
    """Nowe konto agenta na bieżącej stronie rejestracji (docstring modułu). Wynik JSON bez hasła."""
    identyfikator = str(identifier or "").strip()
    if not identyfikator:
        return _blad("brak_identyfikatora", "Podaj identifier: e-mail albo login konta agenta, którym rejestrujesz konto.")
    try:
        from agent.redact import register_vault_redaction_value
        from agent.vault_login_classifier import build_fill_js
        from agent.vault_store import get_vault_store, scrub_secret_from_text
        from tools import browser_vault_tool as bv
    except Exception as e:                                   # noqa: BLE001 - Hermes bez sejfu albo bez cryptography
        return _blad("sejf_niedostepny", f"Sejf Hermesa jest niedostępny w tej sesji ({type(e).__name__}), "
                                         "więc konta z hasłem nie założysz; zgłoś to jednym zdaniem.")
    tid = task_id or "default"
    strona, origin = _sprawdz_strone(bv, tid)
    if not origin:
        return _brak_strony(bv, tid)
    przypiecie = bv._pinned_page_session(tid, strona) if callable(getattr(bv, "_pinned_page_session", None)) \
        else contextlib.nullcontext(None)
    with przypiecie as odmowa_kanalu:
        if odmowa_kanalu is not None:
            return json.dumps(odmowa_kanalu, ensure_ascii=False)
        nonce = secrets.token_hex(8)
        czyszczenie = bv._stamps_removed(tid, nonce) if callable(getattr(bv, "_stamps_removed", None)) \
            else contextlib.nullcontext()
        with czyszczenie:
            pola = _pola_hasla(bv, tid, nonce)
            if not pola:
                return _blad("brak_pola_hasla",
                             f"Na stronie {origin} nie ma widocznego pola hasła, więc niczego nie zapisano; "
                             "przejdź do kroku formularza z hasłem i wywołaj narzędzie ponownie.")
            haslo = nowe_haslo(dlugosc, znaki)
            sekret = {"password": haslo}
            try:
                sejf = get_vault_store()
                host = origin.split("://", 1)[-1]
                meta = sejf.add_item("login", (label or "").strip() or host,
                                     {"identifier_type": _typ_identyfikatora(identyfikator), "identifier": identyfikator,
                                      "password": haslo}, origin=origin)
            except Exception as e:                           # noqa: BLE001 - sejf zablokowany, uszkodzony, bez klucza
                return _blad("sejf_niedostepny",
                             "Nie udało się zapisać hasła w sejfie Hermesa, więc niczego nie wpisano: "
                             + scrub_secret_from_text(f"{type(e).__name__}: {e}", sekret)[:200])
            wpisy: Optional[list[dict[str, Any]]] = None
            odczyt: Optional[dict[str, Any]] = None
            try:
                register_vault_redaction_value(haslo)       # przed wpisem: żaden późniejszy wynik przeglądarki go nie pokaże
                wpisy = [{"index": p.index, "token": "current-password", "value": haslo} for p in pola]
                wynik = bv._eval_js_secret(tid, build_fill_js(wpisy, expected_origin=origin, nonce=nonce))
                odp = bv._parse_json_result(wynik.get("result")) if wynik.get("success") else None
                if isinstance(odp, str):
                    odp = bv._parse_json_result(odp)
                wypelnione = int(odp.get("filled", 0) or 0) if isinstance(odp, dict) else 0
                if wypelnione and callable(getattr(bv, "_read_back", None)):
                    odczyt = bv._read_back(tid, wpisy, nonce, origin)
                    if not odczyt.get("success"):
                        wypelnione = 0
            except Exception as e:                           # noqa: BLE001 - tekst błędu bez sekretu (niżej scrub)
                wynik = {"success": False, "error": f"{type(e).__name__}: {e}"}
                odp = None
                wypelnione = 0
            finally:
                if wpisy is not None:
                    wpisy.clear()
                del wpisy
                del haslo
            if not wypelnione:
                try:
                    sejf.remove_item(meta.id)                # hasło, którego strona nie dostała, nie zostaje w sejfie
                except Exception as e:                       # noqa: BLE001
                    logger.warning("jarvo-przegladarka: nie usunięto wpisu %s po nieudanym wpisie hasła: %s", meta.id,
                                   type(e).__name__)
                if isinstance(odp, dict) and odp.get("refused") == "origin_changed":
                    powod, rodzaj = "strona zmieniła adres przed wpisem", "origin_changed"
                elif isinstance(odczyt, dict) and not odczyt.get("success"):
                    powod = scrub_secret_from_text(str(odczyt.get("error") or "strona odrzuciła wpisane hasło"),
                                                   sekret)[:200]
                    rodzaj = str(odczyt.get("error_type") or "wpis_nieudany")
                else:
                    powod = scrub_secret_from_text(str(wynik.get("error") or "żadne pole nie przyjęło hasła"),
                                                   sekret)[:200]
                    rodzaj = str(wynik.get("error_type") or "wpis_nieudany")
                sekret.clear()
                return _blad(rodzaj,
                             f"Hasła nie wpisano w stronę ({powod}), więc wpis w sejfie usunięto i nic nie zostało zapisane.")
            sekret.clear()
            return json.dumps({"success": True, "handle": meta.id, "origin": origin, "identifier": identyfikator,
                               "wypelnione_pola": wypelnione, "next": DALEJ}, ensure_ascii=False)


def obsluz_nowe_konto(args: Any, **kw: Any) -> str:
    """Handler narzędzia: ogrodzenie strony jak inne narzędzia sejfu (dzierżawa Bot Desktop), wynik bez hasła."""
    args = args if isinstance(args, dict) else {}
    tid = kw.get("task_id")
    try:
        dlugosc = int(args.get("dlugosc") or DLUGOSC)
    except (TypeError, ValueError):
        dlugosc = DLUGOSC
    znaki = args.get("znaki")
    znaki = True if znaki is None else (znaki if isinstance(znaki, bool) else str(znaki).lower() not in ("false", "0", "nie"))

    def zadanie() -> str:
        return nowe_konto(str(args.get("identifier") or ""), str(args.get("label") or ""), dlugosc, znaki, task_id=tid)
    try:
        from tools import browser_vault_tool as bv
    except ImportError:
        return zadanie()                                     # Hermes bez sejfu: nowe_konto powie to samo jednym błędem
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
