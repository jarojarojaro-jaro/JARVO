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
KLUCZ_ENV = "LOCAL_AI_API_KEY"         # opcjonalny klucz serwera (panel): w .env, rozdany profilom jak inne klucze API


def ustawienie(u: Uklad) -> dict:
    d = srodowisko.wczytaj_json(u.stan / PLIK) or {}
    return d if isinstance(d, dict) else {}


def modele(adres: str, czas: float = CZAS_S, klucz: str = "") -> dict[str, dict]:
    """{id: {"context_length": n}} z `<adres>/models` (z kluczem: nagłówek Bearer); serwer niedostępny = {}."""
    prosba = urllib.request.Request(adres.rstrip("/") + "/models",
                                    headers={"Authorization": f"Bearer {klucz}"} if klucz else {})
    try:
        with urllib.request.urlopen(prosba, timeout=czas) as r:
            dane = json.loads(r.read().decode("utf-8"))
    except (OSError, ValueError):
        return {}
    if not isinstance(dane, dict):
        return {}
    out: dict[str, dict] = {}
    for m in dane.get("data") or []:
        if not isinstance(m, dict) or not isinstance(m.get("id"), str):
            continue
        n = m.get("context_length") or m.get("context_window") or ((m.get("meta") or {}).get("n_ctx"))
        out[m["id"]] = {"context_length": int(n)} if isinstance(n, int) and n > 0 else {}
    return out


def wpis(d: dict, lista: dict[str, dict] | None = None) -> dict:
    """Wpis `providers.local-ai` configu Hermesa z ustawienia `d`; serwer z kluczem (`z_kluczem`) dostaje `key_env`
    (klucz w .env profili, rozdany jak inne klucze API)."""
    adres = str(d.get("adres") or ADRES)
    lista = modele(adres) if lista is None else lista
    w = {"name": str(d.get("nazwa") or NAZWA), "base_url": adres, "api_mode": "chat_completions",
         "discover_models": True, "enabled": bool(d.get("wlaczony"))}
    if d.get("z_kluczem"):
        w["key_env"] = KLUCZ_ENV
    if lista:
        w["models"] = lista
    return w


def model_zapasowy(u: Uklad, d: dict, lista: dict[str, dict] | None = None) -> str:
    """Model Local AI do listy zapasowych Hermesa: pierwszy z `lista`, zapamiętany w ustawieniu (`model`) albo nazwa
    z polecenia zainstalowanego serwera (`--alias`, `model_api_id` albo `--model` w `<stan>/llama-server.json`);
    pusty, gdy nie wiadomo."""
    if lista:
        return next(iter(lista))
    if d.get("model"):
        return str(d["model"])
    stan_u = srodowisko.wczytaj_json(u.stan / "llama-server.json") or {}
    argv = stan_u.get("argv")
    if isinstance(argv, list) and "--alias" in argv[:-1]:
        return str(argv[argv.index("--alias") + 1])
    if stan_u.get("model_api_id"):
        return str(stan_u["model_api_id"])
    if isinstance(argv, list) and "--model" in argv[:-1]:
        return str(argv[argv.index("--model") + 1])
    return ""


def zapasowy(u: Uklad, d: dict, lista: dict[str, dict] | None = None) -> dict:
    """Klucz listy `fallback_providers` profili: włączony Local AI z modelem stoi na końcu listy zapasowych, więc gdy
    główny dostawca nie jest zalogowany, Hermes odpowiada modelem na tym komputerze i przyjmuje rozmowę, w której
    właściciel wybrał model lokalny (9.12 na Macu właściciela: główny ChatGPT bez logowania, wybrany MiniCPM5,
    a każda tura kończyła się „No Codex credentials stored”, bo Hermes sprawdza głównego dostawcę przed każdą turą).
    Wyłączony albo bez modelu: wpis znika."""
    model = model_zapasowy(u, d, lista) if d.get("wlaczony") else ""
    return {"fallback_providers+": [{"provider": KLUCZ, "model": model}]} if model else {"fallback_providers-": [KLUCZ]}


def klucze(u: Uklad) -> dict:
    """Klucze wszystkich profili dla flota.ustawienia_profili: {} bez ustawienia (instalacja bez Local AI).
    Gdy właściciel ustawił model lokalny jako domyślny (`domyslny: true`), `jarvo update` zachowuje też
    `model.provider` i `model.default`, zamiast wracać do domyślnego dostawcy chmurowego."""
    d = ustawienie(u)
    if not d:
        return {}
    out: dict[str, object] = {f"providers.{KLUCZ}": wpis(d), **zapasowy(u, d)}
    if d.get("wlaczony") and d.get("domyslny"):
        model = model_zapasowy(u, d)
        if model:
            out["model.provider"] = KLUCZ
            out["model.default"] = model
    return out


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


def _zapisz(u: Uklad, d: dict, lista: dict[str, dict] | None = None, *, domyslny: bool = False) -> dict:
    """Ustawienie do `<stan>/local-ai.json` i wpis do config.yaml zainstalowanych profili: {profile (zmienione),
    agenci (wszystkie)}. Gdy `domyslny=True` (pierwsze spotkanie bez innego modelu), ustawia także
    `model.provider=local-ai` i `model.default=<pierwszy model>`."""
    from . import lekki_profil, przenosne, telefon
    u.stan.mkdir(parents=True, exist_ok=True)
    model = model_zapasowy(u, d, lista)
    if model:
        d = {**d, "model": model}                 # do listy zapasowych także wtedy, gdy serwer akurat nie odpowiada
    if domyslny:
        d = {**d, "domyslny": True}
    przenosne.zapisz_atomowo(u.stan / PLIK, json.dumps(d, ensure_ascii=False, indent=2) + "\n")
    agenci = sorted(p.parent.name for p in (u.dane / "profiles").glob("*/config.yaml")
                    if p.parent.name != lekki_profil.PROFIL)
    w = wpis(d, lista)
    zmiany_agenta: dict[str, object] = {f"providers.{KLUCZ}": w, **zapasowy(u, d, lista)}
    pierwszy = (next(iter(lista)) if lista else "") or model
    if domyslny and pierwszy:
        zmiany_agenta["model.provider"] = KLUCZ
        zmiany_agenta["model.default"] = pierwszy
    zmienione = telefon.ustaw_w_profilach(u, {a: dict(zmiany_agenta) for a in agenci})
    lekki = lekki_profil.zapewnij(u, d_local_ai=d, lista=lista if lista is not None else {})
    if lekki.get("zmieniony"):
        zmienione = [*zmienione, lekki_profil.PROFIL]
    return {"profile": zmienione, "agenci": agenci}


def wlacz(u: Uklad, adres: str, *, nazwa: str = "", lista: dict[str, dict] | None = None,
          z_kluczem: bool = False, domyslny: bool = False) -> dict:
    """Local AI pod `adres` we wszystkich profilach i restart bramy, gdy wolno (panel: „Model na tym komputerze” i
    pierwszy wybór wykrytego serwera w oknie MODEL). `lista`: modele już sprawdzone przez wołającego (serwer z kluczem:
    bez niej wpis szukałby modeli bez klucza). {lista, profile, agenci, restart: (wynik, szczegół) z
    telefon.restart_bramy_gdy_wolno albo None, gdy żaden profil się nie zmienił}."""
    from . import telefon
    d = {"wlaczony": True, "nazwa": nazwa or NAZWA, "adres": adres}
    if z_kluczem:
        d["z_kluczem"] = True
    lista = modele(adres) if lista is None else lista
    w = _zapisz(u, d, lista, domyslny=domyslny)
    return {"lista": lista, **w, "restart": telefon.restart_bramy_gdy_wolno(u) if w["profile"] else None}


def _zapisz_i_ustaw(u: Uklad, d: dict, co: str, lista: dict[str, dict] | None = None) -> int:
    from . import telefon
    w = _zapisz(u, d, lista)
    print(f"{co}: zmienione profile {len(w['profile'])} z {len(w['agenci'])}.")
    return telefon.restart_gdy_wolno(u, co) if w["profile"] else 0


def polecenie_on(u: Uklad, a, _reszta, _ot) -> int:
    d = {"wlaczony": True, "nazwa": a.nazwa or NAZWA, "adres": a.adres or ADRES}
    lista = modele(d["adres"])
    print(f"Local AI: {len(lista)} modeli pod {d['adres']}" + ("" if lista else " (serwer teraz nie odpowiada: "
                                                                                  "modele pojawią się, gdy wstanie)"))
    return _zapisz_i_ustaw(u, d, "Local AI w wyborze modelu", lista)


def polecenie_off(u: Uklad, _a, _reszta, _ot) -> int:
    d = {**ustawienie(u), "wlaczony": False, "domyslny": False}
    return _zapisz_i_ustaw(u, d, "Local AI wyłączone")


def polecenie_zainstaluj(u: Uklad, a, _reszta, _ot) -> int:
    """`jarvo local-ai zainstaluj`: wykrywa sprzęt, dobiera model (albo pobiera z `--hf <link>`), pobiera llama.cpp + GGUF,
    uruchamia i podpina."""
    from pathlib import Path
    from . import lokalny_instalator
    app = Path(__file__).resolve().parent.parent
    hf = (getattr(a, "hf", "") or "").strip()
    try:
        if hf:
            plan = lokalny_instalator.plan_hf(app, hf, u=u)
        else:
            plan = lokalny_instalator.plan_instalacji(app, model_id=a.model or "", u=u)
    except lokalny_instalator.BladInstalacjiLokalnej as e:
        print(e.komunikat)
        return 1
    if not plan["mozliwy"]:
        print(plan["powod"])
        return 1
    print(plan["zdanie"])
    if plan.get("ostrzezenie"):
        print(f"  uwaga: {plan['ostrzezenie']}")
    if a.plan:
        print(f"  backend: {plan['backend']}, port: {plan['port']}, alias: {plan['model']['id']}, kontekst: {plan['model']['kontekst']}")
        if hf:
            print(f"  parametry: {' '.join(plan['parametry'])}")
            if plan["model"].get("mmproj_plik"):
                print(f"  wizja (--mmproj): {plan['model']['mmproj_plik']}")
        for p in plan["pakiety"]:
            print(f"  pakiet: {p['nazwa']} {p['wersja']} ({p['rozmiar'] / 1e6:.0f} MB)")
        for f in plan["pliki_modelu"]:
            r_pl, _ = lokalny_instalator._format_rozmiar(int(f["rozmiar"]))
            suma = (f.get("sha256") or f.get("git_oid") or "")[:12]
            etyk = "sha256" if f.get("sha256") else "oid"
            print(f"  model:  {f['cel']} ({r_pl}, {etyk} {suma}...)")
        if hf and plan.get("hf"):
            wyb_id = plan["wybrana_kwantyzacja"]["id"]
            print("  kwantyzacje:")
            for k in plan["hf"]["kwantyzacje"]:
                zn = "*" if k["id"] == wyb_id else " "
                cz = f", {k['czesci']} pliki" if k["czesci"] > 1 else ""
                print(f"   {zn} {k['id']} ({k['rozmiar_tekst']}{cz}): {k['pamiec_tekst']}")
        return 0
    try:
        w = lokalny_instalator.zainstaluj(u, app, model_id=a.model or "", hf=hf, domyslny=bool(a.domyslny), pasek=True)
    except lokalny_instalator.BladInstalacjiLokalnej as e:
        print(e.komunikat)
        return 1
    print(f"Gotowe: {w['model']} działa pod {w['adres']} (usługa: {w['usluga']}).")
    return 0


def dodaj_polecenia(sub) -> None:
    s = sub.add_parser("local-ai", help="lokalne modele (wykrywanie, instalacja jednym kliknięciem): status, on, off, zainstaluj")
    s.set_defaults(funkcja=polecenie_status)
    t = s.add_subparsers(dest="local_ai_polecenie", metavar="polecenie", title="polecenia")
    t.add_parser("status", help="ustawienie i modele z serwera").set_defaults(funkcja=polecenie_status)
    k = t.add_parser("on", help="dostawca Local AI w profilach Jarva, restart bramy bez kart w toku")
    k.add_argument("--adres", help=f"adres API zgodnego z OpenAI (domyślnie {ADRES})")
    k.add_argument("--nazwa", help=f"nazwa w wyborze modelu (domyślnie {NAZWA})")
    k.set_defaults(funkcja=polecenie_on)
    t.add_parser("off", help="wyłącz (enabled: false), restart bramy bez kart w toku").set_defaults(funkcja=polecenie_off)
    z = t.add_parser("zainstaluj", help="wykryj sprzęt, pobierz llama.cpp i model GGUF, uruchom usługę i podepnij")
    z.add_argument("--model", default="", help="wymuś model z manifestu (qwen4-35b-a3b, qwen3-8b, qwen3-4b, qwen3-1-7b)")
    z.add_argument("--hf", default="", help="link albo nazwa repo Hugging Face z modelami GGUF (np. Qwen/Qwen3-8B-GGUF lub autor/repo:Q4_K_M)")
    z.add_argument("--plan", action="store_true", help="pokaż dobrany model i listę plików bez pobierania")
    z.add_argument("--domyslny", action="store_true", help="ustaw jako domyślny mózg wszystkich agentów")
    z.set_defaults(funkcja=polecenie_zainstaluj)
