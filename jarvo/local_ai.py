"""`jarvo local-ai on|off|status`: własne modele właściciela (serwer zgodny z OpenAI, np. llama-swap na karcie GPU)
jako dostawca „Local AI” w wyborze modelu Jarva i agentów (panel).

29.11 właściciel: modele z 7900 XTX (jaroserverai, przez tunel SSH na 127.0.0.1:18080) były w wyborze sesji omp,
a w rozmowie z Jarvem nie. Hermes czyta dostawców z `providers:` w config.yaml profilu, więc ten moduł:

  - zapisuje ustawienie w `<stan>/local-ai.json` ({wlaczony, nazwa, adres}); `jarvo update` je zachowuje, bo
    flota.ustawienia_profili dokłada `klucze(u)` do kluczy wszystkich profili;
  - `on` od razu ustawia wpis w zainstalowanych profilach (telefon.ustaw_w_profilach, kod install_fleet) i restartuje
    bramę, gdy nie ma kart w toku (telefon.restart_gdy_wolno);
  - lista modeli i ich okna kontekstu z `<adres>/models` (llama-swap podaje `context_length`); Hermes i tak odpytuje
    listę sam (`discover_models`), a zapisane okna chronią przed domyślnymi 128k. Gdy serwer jest wyłączony, wpis
    zostaje bez modeli i lista w panelu jest pusta, bez błędu;
  - serwer z kluczem (`z_kluczem`): klucz leży w `<dane>/.env` i idzie tylko pod adres, do którego właściciel go podał.
Sama biblioteka standardowa."""
from __future__ import annotations

import http.client
import json
import re
import urllib.error
import urllib.request

from . import angielski, przenosne, srodowisko
from .sciezki import Uklad

PLIK = "local-ai.json"
KLUCZ = "local-ai"                       # identyfikator dostawcy (część id modelu: local-ai/qwen3.8-27b)
NAZWA = "Local AI"
ADRES = "http://127.0.0.1:18080/v1"     # tunel xtx-tunel.service do llama-swap na jaroserverai
CZAS_S = 3.0
KLUCZ_ENV = "LOCAL_AI_API_KEY"         # opcjonalny klucz serwera (panel): w .env, rozdany profilom jak inne klucze API
_KLUCZ_RE = re.compile(rf"^\s*(?:export\s+)?{KLUCZ_ENV}\s*=(.*)$", re.M)
# dlaczego nie ma listy modeli (zapytaj)
BRAK = {
    "klucz": ("serwer nie wpuszcza bez klucza albo odrzucił zapisany klucz; podaj go w aplikacji (Model na tym "
              "komputerze, Inny adres)",
              "the server requires a key or rejected the saved key; enter it in the app (Model on this computer, "
              "Other address)"),
    "cisza": ("serwer nie odpowiada", "the server is not responding"),
    "pusto": ("serwer odpowiada, ale nie podaje żadnego modelu", "the server responds but lists no models"),
}


def _w_jezyku(pl: str, en: str) -> str:
    return en if angielski.jezyk() == "en" else pl


def ustawienie(u: Uklad) -> dict:
    d = srodowisko.wczytaj_json(u.stan / PLIK) or {}
    return d if isinstance(d, dict) else {}


def _zapisz_ustawienie(u: Uklad, d: dict) -> None:
    przenosne.zapisz_atomowo(u.stan / PLIK, json.dumps(d, ensure_ascii=False, indent=2) + "\n")


def zdejmij_domyslny(u: Uklad) -> None:
    """Flota przechodzi do dostawcy w chmurze: serwer zostaje podłączony, ale nie jest już domyślnym mózgiem. Bez tego
    `klucze` przy najbliższej aktualizacji wpisałyby model lokalny z powrotem wszystkim agentom."""
    d = ustawienie(u)
    if d.get("domyslny"):
        _zapisz_ustawienie(u, {**d, "domyslny": False})


def klucz_serwera(u: Uklad, d: dict, adres: str) -> str:
    """Zapisany klucz serwera z `<dane>/.env`, gdy ustawienie `d` mówi, że właściciel podał go dla `adres`; inaczej
    pusty: cudzy serwer nie dostaje klucza."""
    if not d.get("z_kluczem") or str(d.get("adres") or "").strip().rstrip("/") != adres.strip().rstrip("/"):
        return ""
    try:
        wpisy = _KLUCZ_RE.findall(przenosne.czytaj_tekst(u.dane / ".env"))
    except (OSError, ValueError):
        return ""
    klucz = wpisy[-1].strip() if wpisy else ""
    return klucz[1:-1] if len(klucz) > 1 and klucz[0] == klucz[-1] and klucz[0] in "\"'" else klucz


def zapytaj(adres: str, czas: float = CZAS_S, klucz: str = "") -> tuple[dict[str, dict], str]:
    """({id: {"context_length": n}}, powód braku z BRAK albo "") z `<adres>/models`. Klucz idzie w nagłówku, który
    nie przechodzi na adres z przekierowania."""
    prosba = urllib.request.Request(adres.rstrip("/") + "/models")
    if klucz:
        prosba.add_unredirected_header("Authorization", f"Bearer {klucz}")
    try:
        with urllib.request.urlopen(prosba, timeout=czas) as r:
            dane = json.loads(r.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        return {}, "klucz" if e.code in (401, 403) else "cisza"
    except (OSError, ValueError, http.client.HTTPException):
        return {}, "cisza"
    lista = dane.get("data") if isinstance(dane, dict) else None
    out: dict[str, dict] = {}
    for m in lista if isinstance(lista, list) else []:
        if not isinstance(m, dict) or not isinstance(m.get("id"), str):
            continue
        meta = m.get("meta") if isinstance(m.get("meta"), dict) else {}
        n = m.get("context_length") or m.get("context_window") or meta.get("n_ctx")
        out[m["id"]] = {"context_length": int(n)} if isinstance(n, int) and n > 0 else {}
        if m.get("owned_by") == "llamacpp":
            out[m["id"]]["owned_by"] = "llamacpp"
    return out, "" if out else "pusto"


def modele(adres: str, czas: float = CZAS_S, klucz: str = "") -> dict[str, dict]:
    """Modele serwera (zapytaj); serwer niedostępny albo bez wstępu = {}."""
    return zapytaj(adres, czas, klucz)[0]


def _modele_podlaczonego(u: Uklad, d: dict) -> dict[str, dict]:
    adres = str(d.get("adres") or ADRES)
    klucz = klucz_serwera(u, d, adres)
    return modele(adres, klucz=klucz) if klucz else modele(adres)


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
    # Hermes nie rozpoznaje własnej nazwy „local-ai” jako llama.cpp. Przy długim odczycie sam ping SSE
    # nie liczy się jako postęp: potrzebna jest ramka prompt_progress, inaczej po 900 s ponowi to samo pytanie.
    if d.get("llamacpp") or (lista and all(m.get("owned_by") == "llamacpp" for m in lista.values())):
        w["extra_body"] = {"return_progress": True}
    return w


def model_zapasowy(u: Uklad, d: dict, lista: dict[str, dict] | None = None) -> str:
    """Model Local AI do listy zapasowych Hermesa: zapamiętany w ustawieniu (`model`), jeśli serwer dalej go ma,
    pierwszy z `lista`, a bez listy zapamiętany albo nazwa z polecenia zainstalowanego serwera (`--alias`,
    `model_api_id` albo `--model` w `<stan>/llama-server.json`); pusty, gdy nie wiadomo."""
    if lista:
        return str(d["model"]) if d.get("model") in lista else next(iter(lista))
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
    out: dict[str, object] = {f"providers.{KLUCZ}": wpis(d, _modele_podlaczonego(u, d)), **zapasowy(u, d)}
    if d.get("wlaczony") and d.get("domyslny"):
        model = model_zapasowy(u, d)
        if model:
            out["model.provider"] = KLUCZ
            out["model.default"] = model
    return out


def polecenie_status(u: Uklad, a, _reszta, _ot) -> int:
    d = ustawienie(u)
    if not d:
        print(_w_jezyku("Local AI: wyłączone (jarvo local-ai on, żeby dodać własne modele do wyboru).",
                        "Local AI: off (run jarvo local-ai on to add your own models to the list)."))
        return 0
    adres = str(d.get("adres") or ADRES)
    lista, brak = zapytaj(adres, klucz=klucz_serwera(u, d, adres))
    stan = _w_jezyku("włączone", "on") if d.get("wlaczony") else _w_jezyku("wyłączone", "off")
    print(f"Local AI: {stan}, {d.get('nazwa') or NAZWA}, {adres}")
    opis = _w_jezyku(*BRAK[brak]) if brak else ", ".join(f"{k} ({v.get('context_length', '?')})"
                                                         for k, v in lista.items())
    print(f"  {_w_jezyku('modele', 'models')}: {opis}")
    return 0


def _zapisz(u: Uklad, d: dict, lista: dict[str, dict] | None = None, *, domyslny: bool = False) -> dict:
    """Ustawienie do `<stan>/local-ai.json` i wpis do config.yaml zainstalowanych profili: {profile (zmienione),
    agenci (wszystkie)}. Gdy `domyslny=True` (pierwsze spotkanie bez innego modelu), ustawia także
    `model.provider=local-ai` i `model.default=<pierwszy model>`."""
    from . import lekki_profil, telefon
    u.stan.mkdir(parents=True, exist_ok=True)
    model = model_zapasowy(u, d, lista)
    if model:
        d = {**d, "model": model}                 # do listy zapasowych także wtedy, gdy serwer akurat nie odpowiada
    if domyslny:
        d = {**d, "domyslny": True}
    _zapisz_ustawienie(u, d)
    agenci = sorted(p.parent.name for p in (u.dane / "profiles").glob("*/config.yaml")
                    if p.parent.name != lekki_profil.PROFIL)
    w = wpis(d, _modele_podlaczonego(u, d) if lista is None else lista)
    zmiany_agenta: dict[str, object] = {f"providers.{KLUCZ}": w, **zapasowy(u, d, lista)}
    if domyslny and model:
        zmiany_agenta["model.provider"] = KLUCZ
        zmiany_agenta["model.default"] = model
    zmienione = telefon.ustaw_w_profilach(u, {a: dict(zmiany_agenta) for a in agenci})
    lekki = lekki_profil.zapewnij(u, d_local_ai=d, lista=lista if lista is not None else {})
    if lekki.get("zmieniony"):
        zmienione = [*zmienione, lekki_profil.PROFIL]
    return {"profile": zmienione, "agenci": agenci}


def _nowe_ustawienie(u: Uklad, adres: str, nazwa: str, lista: dict[str, dict], z_kluczem: bool) -> tuple[dict, bool]:
    """(ustawienie serwera pod `adres`, czy agenci mają dostać jego model). Gdy flota już pracuje na modelu lokalnym,
    ponowne podłączenie albo inny serwer tego wyboru nie zdejmuje: agenci zostają przy swoim modelu, a zmieniają go
    tylko wtedy, gdy nowy serwer go nie ma."""
    stare = ustawienie(u)
    d: dict = {"wlaczony": True, "nazwa": nazwa or NAZWA, "adres": adres}
    if z_kluczem:
        d["z_kluczem"] = True
    ten_sam_adres = str(stare.get("adres") or "").rstrip("/") == adres.rstrip("/")
    if (lista and all(m.get("owned_by") == "llamacpp" for m in lista.values())) or (
            not lista and ten_sam_adres and stare.get("llamacpp")):
        d["llamacpp"] = True
    if stare.get("model") and (stare["model"] in lista or (ten_sam_adres and not lista)):
        d["model"] = stare["model"]
    if not (stare.get("wlaczony") and stare.get("domyslny")):
        return d, False
    d["domyslny"] = True
    return d, bool(lista) and "model" not in d


def wlacz(u: Uklad, adres: str, *, nazwa: str = "", lista: dict[str, dict] | None = None,
          z_kluczem: bool = False, domyslny: bool = False) -> dict:
    """Local AI pod `adres` we wszystkich profilach i restart bramy, gdy wolno (panel: „Model na tym komputerze” i
    pierwszy wybór wykrytego serwera w oknie MODEL). `lista`: modele już sprawdzone przez wołającego (serwer z kluczem:
    bez niej wpis szukałby modeli bez klucza). {lista, profile, agenci, restart: (wynik, szczegół) z
    telefon.restart_bramy_gdy_wolno albo None, gdy żaden profil się nie zmienił, szczegol_en: szczegół po angielsku}."""
    from . import telefon
    lista = modele(adres) if lista is None else lista
    d, zmien_model = _nowe_ustawienie(u, adres, nazwa, lista, z_kluczem)
    w = _zapisz(u, d, lista, domyslny=domyslny or zmien_model)
    restart = telefon.restart_bramy_gdy_wolno(u) if w["profile"] else None
    return {"lista": lista, **w, "restart": restart, "szczegol_en": telefon.szczegol_en(*restart) if restart else ""}


def _zapisz_i_ustaw(u: Uklad, d: dict, co: str, lista: dict[str, dict] | None = None, *,
                    domyslny: bool = False) -> int:
    from . import telefon
    w = _zapisz(u, d, lista, domyslny=domyslny)
    # Profil lekki ma osobną konfigurację, ale nie jest kolejnym agentem floty.
    zmienione, wszystkie = len(w["profile"]), len(w["agenci"]) + 1
    print(_w_jezyku(f"{co}: zmienione profile {zmienione} z {wszystkie}.",
                    f"{co}: {zmienione} of {wszystkie} profiles changed."))
    return telefon.restart_gdy_wolno(u, co, jezyk=angielski.jezyk()) if w["profile"] else 0


def polecenie_on(u: Uklad, a, _reszta, _ot) -> int:
    adres = a.adres or ADRES
    if not adres.lower().startswith(("http://", "https://")):
        print(_w_jezyku(f"Zły adres Local AI: {adres}. Podaj pełny, np. {ADRES}. Nic nie zmieniłem.",
                        f"Invalid Local AI address: {adres}. Enter the full one, e.g. {ADRES}. Nothing changed."))
        return 1
    klucz = klucz_serwera(u, ustawienie(u), adres)
    lista, brak = zapytaj(adres, klucz=klucz)
    opis = ""
    if brak == "cisza":
        opis = _w_jezyku(" (serwer teraz nie odpowiada: modele pojawią się, gdy wstanie)",
                         " (the server is not responding now: models will appear once it is up)")
    elif brak:
        opis = f" ({_w_jezyku(*BRAK[brak])})"
    print(_w_jezyku(f"Local AI: {adres}, liczba modeli: {len(lista)}", f"Local AI: {adres}, model count: {len(lista)}") + opis)
    d, zmien_model = _nowe_ustawienie(u, adres, a.nazwa or "", lista, bool(klucz))
    return _zapisz_i_ustaw(u, d, _w_jezyku("Local AI w wyborze modelu", "Local AI in the model list"), lista,
                           domyslny=zmien_model)


def polecenie_off(u: Uklad, _a, _reszta, _ot) -> int:
    d = {**ustawienie(u), "wlaczony": False, "domyslny": False}
    return _zapisz_i_ustaw(u, d, _w_jezyku("Local AI wyłączone", "Local AI off"))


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
