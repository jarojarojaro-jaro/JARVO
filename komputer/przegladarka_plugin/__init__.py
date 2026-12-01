"""Wtyczka jarvo-przegladarka: wyniki narzędzi browser_* Hermesa dla agentów floty i zakładanie nowych kont agenta
z hasłem z sejfu (docs/KOMPUTER.md „Przeglądarka agentów floty”).

Hak `transform_tool_result` (każdy profil, bez narzędzi i bez stanu na dysku):
  - `browser_navigate`: bez `stealth_warning` i `stealth_features` (Hermes dokłada je przy każdej pierwszej nawigacji
    z radą o planie Browserbase, którego flota nie używa); blokadę antybotową rozpoznaje po tytule i po treści
    widoku (Cloudflare, DataDome, CAPTCHA, pusta strona z samą domeną w tytule) i podaje drogę floty zamiast
    angielskich rad Hermesa;
  - `browser_click`, `browser_press`, `browser_back`: po udanym działaniu dokłada `stan_po` = widok strony po
    ustaleniu (browser_snapshot: nakładka agent-browsera czeka na wczytanie i ciszę DOM, potem zwarta lista z refami
    i adresem), więc agent nie woła osobno browser_snapshot i nie klika refów sprzed zmiany strony.
Błąd haka nigdy nie psuje wyniku: wtedy wynik zostaje bez zmian (None).

Narzędzie `browser_vault_new_login` (toolset `browser`, więc ma je każdy agent z przeglądarką): na stronie rejestracji
tworzy silne hasło (`secrets`), zapisuje je w lokalnym sejfie Hermesa jako wpis `login` przypięty do originu strony
i wpisuje je w każde widoczne pole hasła (hasło i powtórzenie) tym samym kanałem co `browser_vault_fill`: inspekcja
pól skryptem bez sekretu, wpis skryptem z sekretem tylko przez gniazdo CDP nadzorcy, z originem sprawdzonym w tym
samym skrypcie. Hasło nie trafia do argumentów, wyniku, dziennika ani tekstu błędu; jego bajty są zgłoszone do
redakcji wyników przeglądarki Hermesa. Bez pola hasła na stronie nic nie jest zapisane; wpis, którego nie udało się
wpisać w stronę, jest usuwany. Logowanie później: `browser_vault_fill` z uchwytem z wyniku.
"""
from __future__ import annotations

import json
import logging
import re
import secrets
import string
from typing import Any, Optional

logger = logging.getLogger(__name__)

NAWIGACJA = "browser_navigate"
PO_DZIALANIU = frozenset({"browser_click", "browser_press", "browser_back"})
ZNAKI_BLOKADY = ("datadome", "captcha", "cloudflare", "just a moment", "checking your browser", "attention required",
                 "verify you are human", "are you a robot", "access denied", "access to this page has been denied",
                 "bot detected", "blocked", "verification required", "please verify", "ddos protection",
                 "cierpliwości", "weryfikacji zabezpieczeń", "zostałeś zablokowany", "jesteś człowiekiem",
                 "potwierdź, że jesteś", "turnstile", "perimeterx", "px-captcha")
KROTKI_WIDOK = 2500          # znaków: tak mała bywa strona blokady; w dłuższej treści te słowa to zwykły tekst
BLOKADA = ("Strona zatrzymała przeglądarkę testem antybotowym ({znak}). Możesz raz kliknąć pole „Jestem człowiekiem”, "
           "jeśli jest w widoku; gdy strona dalej blokuje, nie ponawiaj i nie zmieniaj przeglądarki, tylko zrób ten krok "
           "na telefonie floty, a jeśli i tam nie przejdzie, kanban_block z needs_input.")


def blokada(wynik: dict) -> Optional[str]:
    """Znak blokady antybotowej w wyniku nawigacji albo None: słowo blokady w tytule, w krótkim widoku (strona
    blokady jest mała; w artykule o Cloudflare to zwykły tekst) albo pusta strona z samą domeną w tytule."""
    tytul = str(wynik.get("title") or "")
    widok = re.sub(r"^adres: [^\n]*\n?", "", str(wynik.get("snapshot") or ""))
    tekst = (tytul + ("\n" + widok if len(widok) < KROTKI_WIDOK else "")).lower()
    for znak in ZNAKI_BLOKADY:
        if znak in tekst:
            return znak
    domena = re.sub(r"^www\.", "", re.sub(r"^https?://([^/]+).*$", r"\1", str(wynik.get("url") or "")).lower())
    if domena and re.sub(r"^www\.", "", tytul.strip().lower()) == domena and len(widok.strip()) < 80:
        return "pusta strona z samą domeną w tytule"
    return None


def _widok(task_id: str) -> Optional[dict]:
    try:
        from tools import browser_tool                       # Hermes: ta sama sesja, co działanie
        w = json.loads(browser_tool.browser_snapshot(task_id=task_id or None))
    except Exception as e:                                   # noqa: BLE001 - widok po działaniu jest dodatkiem
        logger.debug("jarvo-przegladarka: widok po działaniu: %s", e)
        return None
    return w if isinstance(w, dict) and w.get("success") else None


def przerob(tool_name: str = "", args: Any = None, result: Any = None, task_id: str = "", **_kw: Any) -> Optional[str]:
    """Hak `transform_tool_result` (docstring modułu): nowy wynik albo None (bez zmian)."""
    if (tool_name != NAWIGACJA and tool_name not in PO_DZIALANIU) or not isinstance(result, str):
        return None
    try:
        wynik = json.loads(result)
    except ValueError:
        return None
    if not isinstance(wynik, dict) or not wynik.get("success"):
        return None
    if tool_name == NAWIGACJA:
        zmiana = wynik.pop("stealth_warning", None) is not None
        zmiana = wynik.pop("stealth_features", None) is not None or zmiana
        wynik.pop("bot_detection_warning", None)
        znak = blokada(wynik)
        if znak:
            wynik["bot_detection_warning"] = BLOKADA.format(znak=znak)
            zmiana = True
        elif "bot_detection_warning" in json.loads(result):
            zmiana = True                                    # angielskie rady Hermesa bez blokady w treści
    else:
        widok = _widok(task_id)
        if widok is None:
            return None
        wynik["stan_po"] = widok.get("snapshot", "")
        wynik["element_count"] = widok.get("element_count", 0)
        zmiana = True
    return json.dumps(wynik, ensure_ascii=False) if zmiana else None


NOWE_KONTO = "browser_vault_new_login"
DLUGOSC = 24                                  # domyślna długość hasła; zakres DLUGOSC_MIN..DLUGOSC_MAX
DLUGOSC_MIN, DLUGOSC_MAX = 12, 64
SYMBOLE = "-_.!@#%+="                          # bez cudzysłowów, ukośników i spacji: przechodzą przez każdy formularz
DALEJ = ("Wpisz identyfikator w pole e-mail albo loginu narzędziem wejścia przeglądarki, dokończ formularz i wyślij go, "
         "a później logujesz się na to konto przez browser_vault_fill z tym uchwytem.")

SCHEMAT_NOWE_KONTO = {
    "name": NOWE_KONTO,
    "description": (
        "Zakłada NOWE konto agenta na otwartej stronie rejestracji: tworzy silne hasło, zapisuje je w sejfie Hermesa "
        "dla originu tej strony i wpisuje je w każde widoczne pole hasła (hasło i powtórzenie), a Ty dostajesz tylko "
        "uchwyt sejfu i liczbę wypełnionych pól. Hasła nigdy nie wymyślasz, nie wpisujesz sam, nie zapisujesz w plikach "
        "ani nie podajesz w rozmowie; identyfikator (e-mail albo login konta agenta) wpisujesz sam narzędziem wejścia "
        "przeglądarki. Do istniejącego konta służą browser_vault_list i browser_vault_fill."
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
    return "email" if "@" in identyfikator else ("phone" if identyfikator.lstrip("+").isdigit() else "username")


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
    bv._focus_bound_origin(tid, "", "login")                 # karta z polem hasła, jak w browser_vault_save_login
    origin = bv._current_page_origin(tid)
    if not origin:
        return _blad("brak_strony", "Najpierw otwórz stronę rejestracji serwisu; hasło jest zapisywane dla jej originu.")
    nonce = secrets.token_hex(8)
    pola = _pola_hasla(bv, tid, nonce)
    if not pola:
        return _blad("brak_pola_hasla", f"Na stronie {origin} nie ma widocznego pola hasła, więc niczego nie zapisano; "
                                        "przejdź do kroku formularza z hasłem i wywołaj narzędzie ponownie.")
    haslo = nowe_haslo(dlugosc, znaki)
    sekret = {"password": haslo}
    try:
        sejf = get_vault_store()
        host = origin.split("://", 1)[-1]
        meta = sejf.add_item("login", (label or "").strip() or host,
                             {"identifier_type": _typ_identyfikatora(identyfikator), "identifier": identyfikator,
                              "password": haslo}, origin=origin)
    except Exception as e:                                   # noqa: BLE001 - sejf zablokowany, uszkodzony, bez klucza
        return _blad("sejf_niedostepny", "Nie udało się zapisać hasła w sejfie Hermesa, więc niczego nie wpisano: "
                                         + scrub_secret_from_text(f"{type(e).__name__}: {e}", sekret)[:200])
    try:
        register_vault_redaction_value(haslo)               # przed wpisem: żaden późniejszy wynik browser_* go nie pokaże
        wpisy = [{"index": p.index, "token": "current-password", "value": haslo} for p in pola]
        wynik = bv._eval_js_secret(tid, build_fill_js(wpisy, expected_origin=origin, nonce=nonce))
        del wpisy
    except Exception as e:                                   # noqa: BLE001 - tekst błędu bez sekretu (niżej scrub)
        wynik = {"success": False, "error": f"{type(e).__name__}: {e}"}
    finally:
        del haslo
    odp = bv._parse_json_result(wynik.get("result")) if wynik.get("success") else None
    if isinstance(odp, str):
        odp = bv._parse_json_result(odp)
    wypelnione = int(odp.get("filled", 0) or 0) if isinstance(odp, dict) else 0
    if not wypelnione:
        try:
            sejf.remove_item(meta.id)                        # hasło, którego strona nie dostała, nie zostaje w sejfie
        except Exception as e:                               # noqa: BLE001
            logger.warning("jarvo-przegladarka: nie usunięto wpisu %s po nieudanym wpisie hasła: %s", meta.id,
                           type(e).__name__)
        if isinstance(odp, dict) and odp.get("refused") == "origin_changed":
            powod = "strona zmieniła adres przed wpisem"
        else:
            powod = scrub_secret_from_text(str(wynik.get("error") or "żadne pole nie przyjęło hasła"), sekret)[:200]
        sekret.clear()
        return _blad(str(wynik.get("error_type") or "wpis_nieudany"),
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
    ctx.register_hook("transform_tool_result", przerob)
    try:
        from tools import browser_vault_tool as bv           # Hermes z sejfem: ta sama bramka co browser_vault_*
    except Exception as e:                                   # noqa: BLE001 - Hermes bez sejfu: bez narzędzia
        logger.info("jarvo-przegladarka: bez %s (sejf Hermesa niedostępny: %s)", NOWE_KONTO, e)
        return
    ctx.register_tool(name=NOWE_KONTO, toolset="browser", schema=SCHEMAT_NOWE_KONTO, handler=obsluz_nowe_konto,
                      check_fn=bv._check_vault_available, emoji="🔐",
                      description="Nowe konto agenta: hasło z sejfu Hermesa wpisane w formularz rejestracji")
