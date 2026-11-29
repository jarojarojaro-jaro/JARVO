"""`jarvo local-ai on|off|status`: własne modele właściciela (serwer zgodny z OpenAI, np. llama-swap na karcie GPU)
jako dostawca „Local AI” w wyborze modelu Jarva i agentów (panel, /model w Telegramie).

29.11 właściciel: modele z 7900 XTX (jaroserverai, przez tunel SSH na 127.0.0.1:18080) były w wyborze sesji omp,
a w rozmowie z Jarvem nie. Hermes czyta dostawców z `providers:` w config.yaml profilu, więc ten moduł:

  - zapisuje ustawienie w `<stan>/local-ai.json` ({wlaczony, nazwa, adres}); `jarvo update` je zachowuje, bo
    flota.ustawienia_profili dokłada `klucze(u)` do kluczy wszystkich profili;
  - `on` od razu ustawia wpis w zainstalowanych profilach (telefon.ustaw_w_profilach, kod install_fleet) i restartuje
    bramę, gdy nie ma kart w toku (telefon.restart_gdy_wolno);
  - lista modeli i ich okna kontekstu z `<adres>/models` (llama-swap podaje `context_length`); Hermes i tak odpytuje
    listę sam (`discover_models`), a zapisane okna chronią przed domyślnymi 128k. Gdy serwer jest wyłączony, wpis
    zostaje bez modeli i lista w panelu jest pusta, bez błędu.
Sama biblioteka standardowa."""
from __future__ import annotations

import json
import urllib.request

from . import srodowisko
from .sciezki import Uklad

PLIK = "local-ai.json"
KLUCZ = "local-ai"                       # identyfikator dostawcy (część id modelu: local-ai/qwen3.8-27b)
NAZWA = "Local AI"
ADRES = "http://127.0.0.1:18080/v1"     # tunel xtx-tunel.service do llama-swap na jaroserverai
CZAS_S = 3.0


def ustawienie(u: Uklad) -> dict:
    d = srodowisko.wczytaj_json(u.stan / PLIK) or {}
    return d if isinstance(d, dict) else {}


def modele(adres: str, czas: float = CZAS_S) -> dict[str, dict]:
    """{id: {"context_length": n}} z `<adres>/models`; serwer niedostępny = {}."""
    try:
        with urllib.request.urlopen(adres.rstrip("/") + "/models", timeout=czas) as r:
            dane = json.loads(r.read().decode("utf-8"))
    except (OSError, ValueError):
        return {}
    out: dict[str, dict] = {}
    for m in dane.get("data") or []:
        if not isinstance(m, dict) or not isinstance(m.get("id"), str):
            continue
        n = m.get("context_length") or m.get("context_window") or ((m.get("meta") or {}).get("n_ctx"))
        out[m["id"]] = {"context_length": int(n)} if isinstance(n, int) and n > 0 else {}
    return out


def wpis(d: dict, lista: dict[str, dict] | None = None) -> dict:
    """Wpis `providers.local-ai` configu Hermesa z ustawienia `d`."""
    adres = str(d.get("adres") or ADRES)
    lista = modele(adres) if lista is None else lista
    w = {"name": str(d.get("nazwa") or NAZWA), "base_url": adres, "api_mode": "chat_completions",
         "discover_models": True, "enabled": bool(d.get("wlaczony"))}
    if lista:
        w["models"] = lista
    return w


def klucze(u: Uklad) -> dict:
    """Klucze wszystkich profili dla flota.ustawienia_profili: {} bez ustawienia (instalacja bez Local AI)."""
    d = ustawienie(u)
    return {f"providers.{KLUCZ}": wpis(d)} if d else {}


def polecenie_status(u: Uklad, a, _reszta, _ot) -> int:
    d = ustawienie(u)
    if not d:
        print("Local AI: wyłączone (jarvo local-ai on, żeby dodać własne modele do wyboru).")
        return 0
    lista = modele(str(d.get("adres") or ADRES))
    stan = "włączone" if d.get("wlaczony") else "wyłączone"
    print(f"Local AI: {stan}, {d.get('nazwa') or NAZWA}, {d.get('adres') or ADRES}")
    print(f"  modele: {', '.join(f'{k} ({v.get('context_length', '?')})' for k, v in lista.items()) or 'serwer nie odpowiada'}")
    return 0


def _zapisz_i_ustaw(u: Uklad, d: dict, co: str) -> int:
    from . import przenosne, telefon
    u.stan.mkdir(parents=True, exist_ok=True)
    przenosne.zapisz_atomowo(u.stan / PLIK, json.dumps(d, ensure_ascii=False, indent=2) + "\n")
    agenci = sorted(p.parent.name for p in (u.dane / "profiles").glob("*/config.yaml"))
    zmienione = telefon.ustaw_w_profilach(u, {a: {f"providers.{KLUCZ}": wpis(d)} for a in agenci})
    print(f"{co}: zmienione profile {len(zmienione)} z {len(agenci)}.")
    return telefon.restart_gdy_wolno(u, co) if zmienione else 0


def polecenie_on(u: Uklad, a, _reszta, _ot) -> int:
    d = {"wlaczony": True, "nazwa": a.nazwa or NAZWA, "adres": a.adres or ADRES}
    lista = modele(d["adres"])
    print(f"Local AI: {len(lista)} modeli pod {d['adres']}" + ("" if lista else " (serwer teraz nie odpowiada: "
                                                                                  "modele pojawią się, gdy wstanie)"))
    return _zapisz_i_ustaw(u, d, "Local AI w wyborze modelu")


def polecenie_off(u: Uklad, _a, _reszta, _ot) -> int:
    d = {**ustawienie(u), "wlaczony": False}
    return _zapisz_i_ustaw(u, d, "Local AI wyłączone")


def dodaj_polecenia(sub) -> None:
    s = sub.add_parser("local-ai", help="własne modele (serwer zgodny z OpenAI) w wyborze modelu: status, on, off")
    s.set_defaults(funkcja=polecenie_status)
    t = s.add_subparsers(dest="local_ai_polecenie", metavar="polecenie", title="polecenia")
    t.add_parser("status", help="ustawienie i modele z serwera").set_defaults(funkcja=polecenie_status)
    k = t.add_parser("on", help="dostawca Local AI w profilach Jarva, restart bramy bez kart w toku")
    k.add_argument("--adres", help=f"adres API zgodnego z OpenAI (domyślnie {ADRES})")
    k.add_argument("--nazwa", help=f"nazwa w wyborze modelu (domyślnie {NAZWA})")
    k.set_defaults(funkcja=polecenie_on)
    t.add_parser("off", help="wyłącz (enabled: false), restart bramy bez kart w toku").set_defaults(funkcja=polecenie_off)
