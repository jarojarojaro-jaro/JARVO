"""Telefony właściciela dla floty przez serwer MCP PHONEUSE: `jarvo telefon on|off|status|przydziel|zabierz|spis`
(docs/MOBILE.md „Telefon przez PHONEUSE”).

PHONEUSE (osobne repo właściciela) steruje telefonem z Androidem przez usługę dostępności na telefonie; jego serwer
MCP `tools/phone_mcp.py` (stdio) daje narzędzia list_phones, ping, screen, act, shot, wait, batch, find, read_list,
przepisy i task (wykonawca kroków na modelu z wykonawca_env). Jarvo dopisuje
go jako serwer `phone` w configu profilu `jarvo` ze wszystkimi narzędziami i telefonami (Jarvo sam steruje
telefonem), więc w Hermesie są `mcp__phone__screen`, `mcp__phone__act` itd. Agent biznesowy (np. `jarvo-sklep`)
dostaje ten sam serwer tylko z przydziałem właściciela i tylko na JEDEN telefon: env PHONEUSE_ONLY=<telefon>
(phone_mcp.py pokazuje wtedy tylko ten telefon i odrzuca każde wywołanie z inną nazwą). Bez `jarvo telefon on`
w żadnym configu nie ma wpisu `phone` (repo go nie zawiera); bez przydziału agent biznesowy nie ma serwera phone.

  jarvo telefon on --phoneuse KATALOG [--python PYTHON] [--telefon NAZWA]
        serwer KATALOG/tools/phone_mcp.py, Python z MCP SDK 2.x (domyślnie ~/.phoneuse/mcp-venv, zakłada go
        `python3 KATALOG/tools/mcp_setup.py`); sprawdza oba pliki i import SDK, zapisuje <stan>/telefon.json, od razu
        ustawia wpis w zainstalowanych profilach (ten sam kod co install_fleet.ustaw_klucze_profilu) i restartuje
        bramę, gdy żadna karta kanbana nie jest w toku
  jarvo telefon off
        wlaczony=false w <stan>/telefon.json i mcp_servers.phone.enabled: false w zainstalowanych profilach (ta sama
        zasada restartu); następna instalacja albo `jarvo update` nie dopisze już wpisu
  jarvo telefon status [--json]
        stan, pliki, SDK, adb, wpis w zainstalowanych profilach
  jarvo telefon przydziel PROFIL TELEFON
        przydział jednego telefonu agentowi biznesowemu (`profile` w telefon.json, np. {"jarvo-sklep": "fb"});
        przy włączonym telefonie od razu wpis phone z PHONEUSE_ONLY w tym profilu (ta sama zasada restartu)
  jarvo telefon zabierz PROFIL
        zdejmuje przydział: mcp_servers.phone.enabled: false w tym profilu, następne jarvo update usuwa wpis
  jarvo telefon spis [--json] [--bez-zapisu]
        spis telefonów floty z pomiaru adb (konta, SIM, model; numer z `numery` w telefon.json) w notatce
        <dane>/jarvo/knowledge/fleet/telefony.md między znacznikami spis; to odczyt, więc może każdy

Wpis przeżywa `jarvo update`: `flota.ustawienia_profili` bierze go z `klucze_profili` (jeden wzór, ten moduł), a
install_fleet.py ustawia go w tym samym zapisie co config z buildu. `env` serwera: ADB = adb
z platform-tools Jarva (jarvo/android.py), żeby działał jeden serwer adb jednej wersji; PHONEUSE_PHONE = --telefon
(u agenta z przydziałem: jego telefon, plus PHONEUSE_ONLY);
HOME (Windows: USERPROFILE) = prawdziwy katalog domowy właściciela z chwili `on` (`dom` w telefon.json), bo PHONEUSE
czyta `~/.phoneuse/` (token ciała, phones/*.env, stan) przez katalog domowy, a pracownik karty kanbana ma
HOME=<dane>/home (karta t_15a3d38c 14.11: „No such file or directory: <dane>/home/.phoneuse/body_token”).
`trust: full`, bo narzędzia PHONEUSE nie mają readOnlyHint: przy `untrusted` każde wywołanie czekałoby na zgodę,
a na karcie kanbana (bez człowieka) zawsze by odpadło.
Wykonawca kroków (`task`) pyta najpierw szybkich dostawców z `<dane>/jarvo/konfig/telefon-wykonawcy.json`
(PHONEUSE_TASK_PROVIDERS), a na końcu dostawcę głównego modelu profilu. We wpisie stoi treść sprawdzonej listy, nie
ścieżka: PHONEUSE z zepsutą listą nie pyta nikogo, więc późniejszy błąd w pliku nie może zabrać zapasu. Zmiana pliku
działa po `jarvo telefon on` albo `jarvo update`.
Zgoda: `confirm=true` w act albo batch (bramka needs_confirm telefonu) przechodzi tylko przez prośbę o zgodę
wtyczki jarvo-zgody albo z linią `ZGODA WŁAŚCICIELA` w karcie (płatność: po zgodzie klikniętej przez właściciela
w panelu), a bez człowieka jest zablokowane. Pod YOLO wtyczka
blokuje telefon w każdym profilu, tak jak computer_use.

`on`, `off`, `przydziel` i `zabierz` robi tylko właściciel w swoim terminalu: wywołane przez proces Jarva (agent,
rutyna, karta kanbana; znaczniki jak w jarvo/srodowisko.py) kończą się odmową. `status` może każdy. Restart bramy
przerwałby pracę kart, więc przy karcie w toku (status `running` w kanban.db którejkolwiek tablicy,
hq/plugin/prace.py karty_w_toku) zmiana czeka na następny restart bramy albo `jarvo update`.

YAML profili czyta i pisze Python Hermesa (ruamel, fleetlib.rt_yaml) z kodu aktywnej wersji Jarva; ten moduł działa
na bibliotece standardowej.
"""
from __future__ import annotations

import argparse
import contextlib
import importlib.util
import ipaddress
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if __package__ in (None, ""):                         # `python jarvo/telefon.py`: pakiet jarvo z katalogu wyżej
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from jarvo import android, angielski, flota, przenosne, przy_uzyciu, sciezki, srodowisko  # noqa: E402
from jarvo.nadzorca import zrestartuj_brame  # noqa: E402
from jarvo.sciezki import WINDOWS, Uklad  # noqa: E402
from jarvo.srodowisko import proces_floty  # noqa: E402
from jarvo.stan import z_yaml  # noqa: E402

STAN = "telefon.json"                                  # <stan>/telefon.json
SERWER = "phone"                                       # nazwa serwera MCP: narzędzia mcp__phone__<narzędzie>
KLUCZ = f"mcp_servers.{SERWER}"
PROFILE = ("jarvo",)                                                     # profile z serwerem phone (wszystkie narzędzia)
# agent biznesowy z przydziałem jednego telefonu (`jarvo telefon przydziel`); jarvo nie potrzebuje przydziału
PROFIL_BIZNESOWY = re.compile(r"^jarvo-[a-z0-9][a-z0-9-]{0,47}$")
DOM = "USERPROFILE" if WINDOWS else "HOME"                               # skąd os.path.expanduser bierze `~`
SDK = "mcp>=2.3,<3"
NAZWA_TELEFONU = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$")         # jak NAME w phone_mcp.py
CZAS_SDK = 60.0
CZAS_HERMESA = 300.0
PRACA_SWIEZA_S = 120.0                                 # panel odświeża praca.json co minutę
APP = Path(__file__).resolve().parent.parent
# import SDK jak phone_mcp.load_sdk (MCPServer jest od 2.0) i jego wersja
KOD_SDK = "import importlib.metadata as m, mcp.server.mcpserver; print(m.version('mcp'))"
# YAML profili Pythonem Hermesa: argv = katalog scripts/, <dane>, tryb ("czytaj" albo plik ustawień), agenci
KOD_KONFIGU = r'''
import json, sys
from pathlib import Path
skrypty, dane, tryb, agenci = sys.argv[1], Path(sys.argv[2]), sys.argv[3], sys.argv[4:]
sys.path.insert(0, skrypty)
if tryb == "czytaj":
    import fleetlib
    load, _ = fleetlib.rt_yaml()
    wynik = {}
    for agent in agenci:
        p = dane / "profiles" / agent / "config.yaml"
        cfg = load(p) if p.is_file() else None
        serwery = cfg.get("mcp_servers") if isinstance(cfg, dict) else None
        wpis = serwery.get("phone") if isinstance(serwery, dict) else None
        wynik[agent] = None if cfg is None else (wpis if isinstance(wpis, dict) else False)
    print(json.dumps(wynik, default=str))
else:
    import install_fleet
    a = install_fleet.parser().parse_args(["--dane", str(dane), "--bez-sekretow", "--ustawienia-profili", tryb])
    f = install_fleet.Flota(a, wypisz=lambda t: print(t.strip()))
    for agent in agenci:
        f.ustaw_klucze_profilu(agent, dane / "profiles" / agent / "config.yaml")
'''


class BladTelefonu(RuntimeError):
    """Krok `jarvo telefon` się nie udał (komunikat po polsku z radą)."""


def _wynik(nazwa: str, stan: str, opis: str, rada: str = "") -> dict:
    return {"nazwa": nazwa, "stan": stan, "opis": opis, "rada": rada}


def _w_jezyku(pl: str, en: str) -> str:
    return en if angielski.jezyk() == "en" else pl


# ---------------------------------------------------------------- stan i wzór wpisu

def stan_telefonu(u: Uklad) -> dict:
    """`<stan>/telefon.json`: {"wlaczony", "python", "serwer", "telefon", "dom", "kiedy", "profile"}; `profile` =
    przydziały {agent biznesowy: telefon}."""
    return srodowisko.wczytaj_json(u.stan / STAN)


def przydzialy(st: dict) -> dict[str, str]:
    """Poprawne przydziały z telefon.json (zły wpis, np. ręczna edycja, nie daje serwera nikomu)."""
    surowe = st.get("profile")
    if not isinstance(surowe, dict):
        return {}
    return {p: t for p, t in sorted(surowe.items()) if isinstance(p, str) and isinstance(t, str)
            and PROFIL_BIZNESOWY.fullmatch(p) and NAZWA_TELEFONU.fullmatch(t)}


def profile_z_telefonem(st: dict) -> list[str]:
    """Profile, które mogą mieć serwer phone: jarvo (wszystkie telefony) i agenci z przydziałem."""
    return [*PROFILE, *przydzialy(st)]


def zapisz_stan(u: Uklad, dane: dict) -> None:
    przenosne.zapisz_atomowo(u.stan / STAN, json.dumps(dane, ensure_ascii=False, indent=2, sort_keys=True) + "\n")


def python_domyslny() -> Path:
    """Venv, który zakłada PHONEUSE tools/mcp_setup.py: ~/.phoneuse/mcp-venv."""
    venv = Path.home() / ".phoneuse" / "mcp-venv"
    return venv / ("Scripts/python.exe" if WINDOWS else "bin/python")


def dom_wlasciciela(u: Uklad, st: dict) -> str | None:
    """Katalog domowy, w którym PHONEUSE ma `~/.phoneuse/`: zapisany przy `on`, a bez niego (telefon.json sprzed
    tego pola) katalog domowy tego procesu, chyba że to dom profilu pod <dane> (proces floty): wtedy None."""
    if st.get("dom"):
        return str(st["dom"])
    dom = Path.home().absolute()
    return None if dom.is_relative_to(Path(u.dane).absolute()) else str(dom)


def adb_floty(u: Uklad) -> Path | None:
    """adb serwera telefonu: ten sam co `jarvo android` (platform-tools Jarva), żeby działał jeden serwer adb jednej
    wersji; None = PHONEUSE weźmie swój (body.adb_binary)."""
    return android.adb(u)


# narzędzie `task` (wykonawca kroków na telefonie): dostawca głównego modelu profilu → API zgodne z OpenAI i zmienna klucza;
# klucz idzie do serwera MCP jako `${ZMIENNA}` (Hermes podstawia ją ze środowiska bramy), nigdy wartością
WYKONAWCA = {"commandcode": ("https://api.commandcode.ai/provider/v1", "COMMANDCODE_API_KEY")}
# lista szybkich dostawców pod <dane>: [{"name", "url", "model", "key_env", "key_file", "extra"}] (PHONEUSE
# tools/README.md); klucz wskazują key_env i key_file, więc wpis profilu go nie zawiera
DOSTAWCY_WYKONAWCY = ("jarvo", "konfig", "telefon-wykonawcy.json")
LISTA_DOSTAWCOW = "PHONEUSE_TASK_PROVIDERS"
# Bazowy URL API: bez danych logowania, zapytania i fragmentu. Sprawdzamy surowy tekst,
# bo urlsplit usuwa m.in. tabulatory i znaki końca wiersza.
_ADRES_DOSTAWCY = re.compile(
    r"https?://(\[[0-9a-fA-F:.]+\]|[A-Za-z0-9.-]+)(?::([0-9]{1,5}))?"
    r"(?:/(?:[A-Za-z0-9._~!$&'()*+,;=:@/-]|%[0-9a-fA-F]{2})*)?"
)


def _host_dostawcy(url: str) -> str:
    m = _ADRES_DOSTAWCY.fullmatch(url)
    if not m or (m[2] and not 1 <= int(m[2]) <= 65535):
        return ""
    host = m[1]
    try:
        if host.startswith("["):
            ipaddress.IPv6Address(host[1:-1])
            return host[1:-1]
        if re.fullmatch(r"[0-9.]+", host):
            ipaddress.IPv4Address(host)
        elif len(host.removesuffix(".")) > 253 or not all(
                re.fullmatch(r"(?!-)[A-Za-z0-9-]{1,63}(?<!-)", czesc)
                for czesc in host.removesuffix(".").split(".")):
            return ""
    except ValueError:
        return ""
    return host


def _dostawca_dobry(d) -> bool:
    def napis(k: str) -> bool:
        return isinstance(d.get(k), str) and bool(d[k].strip())

    if not isinstance(d, dict) or not all(map(napis, ("url", "model", "key_env"))):
        return False
    first_s = d.get("first_s", 1)
    return bool(_host_dostawcy(d["url"]) and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", d["key_env"])
                and all(k not in d or napis(k) for k in ("name", "key_file"))
                and ("extra" not in d or isinstance(d["extra"], dict))
                and type(first_s) in (int, float) and 0 < first_s < 3600)


def szybcy_dostawcy(u: Uklad) -> tuple[list[dict], str]:
    """(dostawcy z listy, błąd listy); brak pliku i pusta lista = ([], ""). Jedna zła pozycja unieważnia całą listę, jak
    w PHONEUSE. Błąd nie cytuje pliku, bo ktoś mógł wpisać do niego klucz."""
    try:
        lista = json.loads(przenosne.czytaj_tekst(u.dane.joinpath(*DOSTAWCY_WYKONAWCY)))
    except FileNotFoundError:
        return [], ""
    except OSError as e:
        return [], _w_jezyku(f"nie da się go odczytać ({type(e).__name__})", f"it cannot be read ({type(e).__name__})")
    except ValueError:
        return [], _w_jezyku("to nie jest poprawny JSON", "it is not valid JSON")
    if not isinstance(lista, list):
        return [], _w_jezyku("to nie jest lista dostawców", "it is not a list of providers")
    for nr, d in enumerate(lista, 1):
        if not _dostawca_dobry(d):
            return [], _w_jezyku(f"dostawca nr {nr} potrzebuje `url` (http albo https), `model` i `key_env` (nazwa "
                                 "zmiennej z kluczem); `name` i `key_file` to napisy, `extra` obiekt, a `first_s` liczba "
                                 "sekund", f"provider no. {nr} needs `url` (http or https), `model` and `key_env` (the "
                                 "name of the variable with the key); `name` and `key_file` are strings, `extra` is an "
                                 "object and `first_s` a number of seconds")
    return lista, ""


def _nazwy(dostawcy: list[dict]) -> list[str]:
    return [d.get("name") or _host_dostawcy(d["url"]) for d in dostawcy]


def _tekst_listy(dostawcy: list[dict]) -> str:
    return json.dumps(dostawcy, ensure_ascii=False)


def sterownik_zna_liste(serwer: Path | str | None) -> bool:
    """Czy ta wersja PHONEUSE czyta listę dostawców; starsza pomija ją bez słowa i pyta samego dostawcę głównego."""
    try:
        return bool(serwer) and LISTA_DOSTAWCOW in Path(serwer).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False


def wykonawca_env(u: Uklad, agent: str) -> dict:
    """Modele dla `task`: LISTA_DOSTAWCOW z pliku DOSTAWCY_WYKONAWCY, pytane po kolei, a za nimi dostawca
    głównego modelu profilu (PHONEUSE_TASK_URL, _MODEL, _KEY z `model.provider` i `model.default`). Uszkodzonej listy
    nie podajemy, żeby zapas działał; dostawcy głównego spoza WYKONAWCA albo bez modelu nie ma w zmiennych."""
    env = {}
    if dostawcy := szybcy_dostawcy(u)[0]:
        env[LISTA_DOSTAWCOW] = _tekst_listy(dostawcy)
    cfg = u.dane / "profiles" / agent / "config.yaml"
    dostawca, model = z_yaml(cfg, "model", "provider"), z_yaml(cfg, "model", "default")
    if dostawca in WYKONAWCA and model:
        url, klucz = WYKONAWCA[dostawca]
        env.update(PHONEUSE_TASK_URL=url, PHONEUSE_TASK_MODEL=model, PHONEUSE_TASK_KEY="${" + klucz + "}")
    return env


def wpis_serwera(st: dict, adb: Path | str | None, dom: str | None, tylko: str | None = None,
                 wykonawca: dict | None = None) -> dict:
    """Wpis `mcp_servers.phone` profilu (jeden wzór dla `jarvo telefon on` i flota.ustawienia_profili); `tylko` =
    jedyny telefon agenta biznesowego (PHONEUSE_ONLY, ten sam telefon domyślny); `wykonawca` = wykonawca_env."""
    wpis: dict = {"command": str(st["python"]), "args": [str(st["serwer"])],
                  # jak inspo (profiles/jarvo-web/config.yaml): bez readOnlyHint `untrusted` pytałby o każde wywołanie
                  "trust": "full",
                  "timeout": 360,          # samonaprawa łącza w body.py trwa do 300 s (PHONEUSE mcp_setup.HEAL_S)
                  # bez idle_timeout_seconds: gdy Hermes 1.0.8 uśpi serwer, następna sesja i rutyna tego procesu nie
                  # mają jego narzędzi („Unknown tool: mcp__phone__screen”) aż do restartu bramy
                  "connect_timeout": 60, "lazy": True,
                  # resources/prompts Hermes czyta tylko z `tools` (mcp_tool_registration._select_utility_schemas);
                  # na wierzchu wpisu nie działały: 4 zbędne narzędzia (list_resources, …) w schemacie każdej tury
                  "tools": {"resources": False, "prompts": False}}
    env = {}
    if adb:
        env["ADB"] = str(adb)
    if tylko:
        env["PHONEUSE_PHONE"] = tylko
        env["PHONEUSE_ONLY"] = tylko       # phone_mcp.py: lista i każde wywołanie tylko z tym telefonem
    elif st.get("telefon"):
        env["PHONEUSE_PHONE"] = str(st["telefon"])
    if dom:
        env[DOM] = dom                     # env wpisu wygrywa z HOME procesu (Hermes, mcp_tool_config._build_safe_env)
    env.update(wykonawca or {})
    if env:
        wpis["env"] = env
    return wpis


def klucze_profili(u: Uklad, agenci=None) -> dict[str, dict]:
    """{agent: {"mcp_servers.phone": wpis}} dla install_fleet.py --ustawienia-profili, gdy telefon jest włączony:
    jarvo ze wszystkimi telefonami, agent biznesowy z przydziałem tylko ze swoim; `agenci` None = wszyscy.
    Wyłączony albo bez <stan>/telefon.json: {} (instalacja bez PHONEUSE bez zmian)."""
    st = stan_telefonu(u)
    if not st.get("wlaczony") or not st.get("python") or not st.get("serwer"):
        return {}
    adb, dom = adb_floty(u), dom_wlasciciela(u, st)
    wynik = {a: {KLUCZ: wpis_serwera(st, adb, dom, wykonawca=wykonawca_env(u, a))}
             for a in PROFILE if agenci is None or a in agenci}
    for agent, tel in przydzialy(st).items():
        if agenci is None or agent in agenci:
            wynik[agent] = {KLUCZ: wpis_serwera(st, adb, dom, tylko=tel, wykonawca=wykonawca_env(u, agent))}
    return wynik


# ---------------------------------------------------------------- sprawdzenia plików i SDK

def wersja_sdk(python: Path) -> tuple[str | None, str]:
    """(wersja mcp, błąd): import MCP SDK 2.x tym Pythonem (-I: bez zmiennych i katalogu bieżącego, jak w bramie)."""
    try:
        w = subprocess.run([str(python), "-I", "-c", KOD_SDK], stdin=subprocess.DEVNULL, capture_output=True,
                           text=True, encoding="utf-8", errors="replace", timeout=CZAS_SDK)
    except (OSError, subprocess.TimeoutExpired) as e:
        return None, _w_jezyku(f"{python} się nie uruchamia ({e})", f"{python} does not start ({e})")
    wersja = w.stdout.strip().splitlines()[-1].strip() if w.stdout.strip() else ""
    if w.returncode or not wersja:
        ogon = (w.stderr.strip().splitlines() or [_w_jezyku("brak wyjścia", "no output")])[-1][:200]
        return None, _w_jezyku(f"ten Python nie importuje MCP SDK 2.x ({ogon})",
                               f"this Python cannot import MCP SDK 2.x ({ogon})")
    if wersja.split(".")[0] != "2":
        return None, _w_jezyku(f"ten Python ma mcp {wersja}, a phone_mcp.py potrzebuje {SDK}",
                               f"this Python has mcp {wersja}, but phone_mcp.py needs {SDK}")
    return wersja, ""


def sprawdz_pliki(python: Path, serwer: Path, phoneuse: Path | None = None) -> str | None:
    """Błąd z radą albo None, gdy serwer jest, a Python ma MCP SDK 2.x."""
    katalog = phoneuse or serwer.parent.parent
    zaloz = katalog / "tools" / "mcp_setup.py"
    rada = _w_jezyku(f"Załóż venv z SDK: python3 {zaloz} (albo podaj --python z {SDK}).",
                     f"Create the venv with the SDK: python3 {zaloz} (or give --python with {SDK}).")
    if not serwer.is_file():
        return _w_jezyku(f"Nie ma serwera MCP PHONEUSE: {serwer}. Podaj katalog repo PHONEUSE w --phoneuse.",
                         f"There is no PHONEUSE MCP server: {serwer}. Give the PHONEUSE repo folder in --phoneuse.")
    if not python.is_file():
        return _w_jezyku(f"Nie ma Pythona serwera: {python}. {rada}", f"The server's Python is missing: {python}. {rada}")
    _wersja, blad = wersja_sdk(python)
    return f"{blad}. {rada}" if blad else None


# ---------------------------------------------------------------- config zainstalowanych profili

def _python_hermesa(u: Uklad) -> Path:
    return flota.python_hermesa(u)[1]


def _konfig_hermesem(u: Uklad, tryb: str, agenci: list[str]) -> str:
    """KOD_KONFIGU Pythonem Hermesa ze scripts/ aktywnej wersji Jarva; wyjście albo BladTelefonu."""
    try:
        python = _python_hermesa(u)
    except flota.BladFloty as e:
        raise BladTelefonu(str(e)) from None
    skrypty = flota.katalog_kodu(u) / "scripts"
    argv = [str(python), "-c", KOD_KONFIGU, str(skrypty), str(u.dane), tryb, *agenci]
    try:
        w = subprocess.run(argv, cwd=str(u.dane), env=flota._env(u, os.environ, python), stdin=subprocess.DEVNULL,
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=CZAS_HERMESA)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise BladTelefonu(_w_jezyku(f"Python Hermesa ({python}): {e}", f"Hermes's Python ({python}): {e}")) from None
    if w.returncode:
        ogon = " / ".join(x for x in (w.stdout + w.stderr).splitlines()[-3:] if x.strip())
        raise BladTelefonu(_w_jezyku(f"config profili: kod {w.returncode}: {ogon}",
                                     f"profile config: code {w.returncode}: {ogon}"))
    return w.stdout


def config_profilu(u: Uklad, agent: str) -> Path:
    return u.dane / "profiles" / agent / "config.yaml"


def zainstalowane(u: Uklad) -> list[str]:
    """Zainstalowane profile, które mogą mieć serwer phone (jarvo i agenci z przydziałem)."""
    return [a for a in profile_z_telefonem(stan_telefonu(u)) if config_profilu(u, a).is_file()]


def wpisy_w_profilach(u: Uklad, agenci: list[str] | None = None) -> dict[str, dict | bool | None]:
    """{agent: wpis phone (dict), False = profil bez wpisu, None = brak profilu}; domyślnie jarvo i agenci
    z przydziałem."""
    agenci = list(agenci) if agenci is not None else profile_z_telefonem(stan_telefonu(u))
    wynik = json.loads(_konfig_hermesem(u, "czytaj", agenci).strip().splitlines()[-1])
    return {a: wynik.get(a) for a in agenci}


def ustaw_w_profilach(u: Uklad, klucze: dict[str, dict]) -> list[str]:
    """Klucze w config.yaml zainstalowanych profili kodem install_fleet.ustaw_klucze_profilu; zwraca profile, których
    plik się zmienił."""
    agenci = [a for a in klucze if config_profilu(u, a).is_file()]
    if not agenci:
        return []
    przed = {a: config_profilu(u, a).read_bytes() for a in agenci}
    u.stan.mkdir(parents=True, exist_ok=True)
    fd, nazwa = tempfile.mkstemp(prefix=".telefon-klucze.", suffix=".json", dir=str(u.stan))
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump({"wersja": 1, "wszystkie": {}, "profile": {a: klucze[a] for a in agenci}}, f, ensure_ascii=False)
        _konfig_hermesem(u, nazwa, agenci)
    finally:
        Path(nazwa).unlink(missing_ok=True)
    return [a for a in agenci if config_profilu(u, a).read_bytes() != przed[a]]


# ---------------------------------------------------------------- restart bramy

def _prace():
    """hq/plugin/prace.py tej wersji Jarva (karty_w_toku: to samo zapytanie co praca.json aktualizacji)."""
    sciezka = APP / "hq" / "plugin" / "prace.py"
    spec = importlib.util.spec_from_file_location("jarvo_hq_prace", sciezka)
    if spec is None or spec.loader is None:
        raise BladTelefonu(f"nie wczytam {sciezka}")
    modul = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modul)
    return modul


def karty_w_toku(u: Uklad) -> list[dict]:
    """Karty `running` wszystkich tablic: `<dane>/kanban.db` (default) i `<dane>/kanban/boards/<tablica>/kanban.db`.
    Tablica, której nie da się odczytać, to OSError: nie wiadomo, czy ktoś nad nią pracuje."""
    from .sprzatanie_kart import sciezki_tablic

    prace = _prace()
    return [k for b in sciezki_tablic(u.dane) for k in prace.karty_w_toku(b, scisle=True)]


def _tury_w_toku(u: Uklad) -> list[str]:
    """Rozmowy i tury agentów z `praca.json` panelu (świeżego); plik nieczytelny = OSError albo ValueError."""
    try:
        praca = json.loads(przenosne.czytaj_tekst(u.dane / "jarvo" / "state" / "praca.json"))
        opis, at = praca["opis"], praca["at"]
        if not (isinstance(opis, list) and all(isinstance(x, str) and x.strip() for x in opis)
                and type(at) in (int, float) and math.isfinite(at)):
            raise ValueError
        aktywne = praca.get("aktywne", len(opis))
        if type(aktywne) is not int or aktywne < len(opis):
            raise ValueError
    except FileNotFoundError:
        return []
    except (KeyError, TypeError, ValueError, OverflowError, RecursionError) as e:
        raise ValueError(f"praca.json ({type(e).__name__})") from None
    # sesje omp (Operator, Kernel: „s:<klucz>”) nie chodzą przez bramę, więc restart ich nie dotyczy
    trwa = [x for x in opis if not x.startswith("s:")]
    # Panel skraca opis do OPIS_MAKS pozycji. Za samymi sesjami omp może być jeszcze praca bramy.
    if not trwa and aktywne > len(opis):
        raise ValueError(_w_jezyku("niepełna lista pracy w praca.json", "incomplete list of work in praca.json"))
    if trwa and time.time() - at >= PRACA_SWIEZA_S:              # panel stoi, a brama mogła dalej pracować
        raise ValueError(_w_jezyku("panel od ponad 2 minut nie odświeża listy pracy: praca.json",
                                   "the panel has not refreshed the list of work for over 2 minutes: praca.json"))
    return trwa


def _kilka(opisy: list[str]) -> str:
    return ", ".join(opisy[:3]) + (f" +{len(opisy) - 3}" if len(opisy) > 3 else "")


def szczegol_en(wynik: str, opis: str) -> str:
    """Szczegół z `restart_bramy_gdy_wolno` po angielsku: rodzaje pracy z praca.json (hq/plugin/prace.py `praca`)
    i cudzysłowy; tytuły kart i nazwy agentów zostają."""
    if wynik == "blad":
        return angielski.opis(opis, "nadzorca")
    opis = re.sub(r"„([^”]*)”", r"“\1”", opis)
    for wzor, en in ((r": rozmowa(?=, | \+|$)", ": conversation"), (r": karta (?=“)", ": task "),
                     (r": tura (?=\()", ": turn ")):
        opis = re.sub(wzor, en, opis)
    return opis


def restart_bramy_gdy_wolno(u: Uklad) -> tuple[str, str]:
    """Restart bramy przez nadzorcę, ale tylko bez kart w toku i bez pracy agentów: (wynik,
    szczegół). Wynik: zrestartowana | nie_dziala | bez_nadzorcy | karty | praca | nie_sprawdze | blad."""
    try:
        karty = karty_w_toku(u)
        # 29.11 `jarvo local-ai on` zrestartowało bramę w środku tury Jarva, bo sprawdzało tylko karty kanbana
        trwa = [] if karty else _tury_w_toku(u)
    except (OSError, ValueError, BladTelefonu, ImportError) as e:
        return "nie_sprawdze", str(e)
    if karty:
        return "karty", _kilka([f"„{k['tytul']}” ({k['wykonawca'] or '?'})" for k in karty])
    if trwa:
        return "praca", _kilka(trwa)
    wynik = zrestartuj_brame(u)
    if wynik in ("zrestartowana", "nie_dziala", "bez_nadzorcy"):
        return wynik, ""
    return "blad", wynik[5:].strip()


_RESTART_OPIS = {
    "nie_sprawdze": ("Nie sprawdzę pracy agentów ({opis}), więc nie restartuję bramy. {co} zadziała po następnym "
                     "restarcie bramy albo po jarvo update; restart teraz: jarvo serwis --restart brama.",
                     "I can't check the agents' work ({opis}), so the gateway is not restarted. {co}: takes effect "
                     "after the next gateway restart or jarvo update; restart now: jarvo serwis --restart brama."),
    "karty": ("Brama Jarva bez restartu: w toku karty kanbana: {opis}, restart przerwałby ich pracę. {co} zadziała "
              "po następnym restarcie bramy albo po jarvo update. Gdy karty się skończą: jarvo serwis --restart brama.",
              "Jarvo's gateway is not restarted: tasks in progress: {opis}, a restart would interrupt them. {co}: "
              "takes effect after the next gateway restart or jarvo update. When the tasks finish: jarvo serwis "
              "--restart brama."),
    "praca": ("Brama Jarva bez restartu: trwa praca ({opis}), restart by ją przerwał. {co} zadziała po następnym "
              "restarcie bramy albo po jarvo update; gdy agenci skończą: jarvo serwis --restart brama.",
              "Jarvo's gateway is not restarted: agents are working ({opis}), a restart would interrupt them. {co}: "
              "takes effect after the next gateway restart or jarvo update; when they finish: jarvo serwis --restart "
              "brama."),
    "zrestartowana": ("Brama Jarva zrestartowana przez nadzorcę: {co} działa.",
                      "Jarvo's gateway was restarted by the supervisor. {co}: in effect."),
    "nie_dziala": ("Brama Jarva nie działa: {co} zadziała przy jej starcie (jarvo up).",
                   "Jarvo's gateway is not running. {co}: takes effect when it starts (jarvo up)."),
    "bez_nadzorcy": ("Brama Jarva działa bez nadzorcy: {co} zadziała po jej restarcie (jarvo serwis --restart brama "
                     "albo zatrzymaj i uruchom ją od nowa).",
                     "Jarvo's gateway runs without the supervisor. {co}: takes effect after it restarts (jarvo serwis "
                     "--restart brama, or stop it and start it again)."),
    "blad": ("Bramy Jarva nie udało się zrestartować ({opis}): zrób to sam, jarvo serwis --restart brama.",
             "Jarvo's gateway could not be restarted ({opis}): do it yourself, jarvo serwis --restart brama."),
}


def restart_gdy_wolno(u: Uklad, co: str, *, jezyk: str | None = None) -> int:
    """`restart_bramy_gdy_wolno` z komunikatem w terminalu; 1 tylko wtedy, gdy restart się nie udał."""
    if jezyk is None:
        jezyk = angielski.jezyk()
    wynik, opis = restart_bramy_gdy_wolno(u)
    if jezyk == "en":
        opis = szczegol_en(wynik, opis)
    print(_RESTART_OPIS[wynik][jezyk == "en"].format(opis=opis, co=co), file=sys.stderr if wynik == "blad" else sys.stdout)
    return int(wynik == "blad")


# ---------------------------------------------------------------- polecenia

def _odmowa_floty(u: Uklad, co: str) -> int | None:
    """Kod 1 z komunikatem, gdy polecenie wywołał proces Jarva (agent, rutyna, karta kanbana), a nie właściciel."""
    znak = proces_floty(dict(os.environ), u.dane)
    if znak is None:
        return None
    print(_w_jezyku(f"{co} tylko właściciel, w swoim terminalu. To polecenie wywołał proces Jarva ({znak}): odmowa. "
                    "Poproś właściciela o to polecenie.",
                    f"Refused: only the owner changes the team's phones, in their own terminal, and this command came "
                    f"from a Jarvo process ({znak}). Ask the owner to run it."), file=sys.stderr)
    return 1


def _bez_instalacji(u: Uklad) -> int:
    print(_w_jezyku(f"Jarvo nie jest zainstalowane natywnie w {u.root}: telefon przez PHONEUSE działa w instalacji "
                    "natywnej.", f"Jarvo is not installed natively in {u.root}: phones through PHONEUSE need a native "
                    "installation."), file=sys.stderr)
    return 1


def _zla_nazwa(telefon: str, przed: str = "") -> int:
    print(przed + _w_jezyku(f"{telefon!r}: nazwa telefonu z PHONEUSE (litery, cyfry, - i _; lista: list_phones).",
                            f"{telefon!r}: a phone name from PHONEUSE is expected (letters, digits, - and _; list: "
                            "list_phones)."), file=sys.stderr)
    return 2


def _uwaga_o_liscie(serwer: Path | str | None, dostawcy: list[dict], blad: str) -> tuple[str, str] | None:
    plik = "konfig/" + DOSTAWCY_WYKONAWCY[-1]
    if blad:
        return (_w_jezyku(f"lista szybkich dostawców {plik}: {blad}. Ta wersja listy nie trafi do narzędzia `task`",
                          f"the list of fast providers {plik}: {blad}. This version will not reach the `task` tool"),
                _w_jezyku("Popraw listę i ponów jarvo telefon on", "Fix the list and run jarvo telefon on again"))
    if dostawcy and not sterownik_zna_liste(serwer):
        return (_w_jezyku(f"ta wersja PHONEUSE nie obsługuje listy szybkich dostawców ({plik}), więc `task` ich nie pyta",
                          f"this version of PHONEUSE does not support the list of fast providers ({plik}), so `task` "
                          "does not ask them"),
                _w_jezyku("Zaktualizuj PHONEUSE i ponów jarvo telefon on", "Update PHONEUSE and run jarvo telefon on again"))
    return None


def polecenie_on(u: Uklad, a, _reszta=(), _ot=None) -> int:
    if not przy_uzyciu.natywnie(u):
        return _bez_instalacji(u)
    if (kod := _odmowa_floty(u, "Telefon dla floty włącza")) is not None:
        return kod
    if a.telefon is not None and not NAZWA_TELEFONU.fullmatch(a.telefon):
        return _zla_nazwa(a.telefon, "--telefon ")
    phoneuse = Path(a.phoneuse).expanduser().absolute()
    serwer = phoneuse / "tools" / "phone_mcp.py"
    python = Path(a.python).expanduser().absolute() if a.python else python_domyslny()
    if (blad := sprawdz_pliki(python, serwer, phoneuse)) is not None:
        print(_w_jezyku("BŁĄD: ", "ERROR: ") + blad, file=sys.stderr)
        return 1
    # przydziały, adresy i numery telefonów przeżywają off i on
    st = {**stan_telefonu(u), "wlaczony": True, "python": str(python), "serwer": str(serwer), "telefon": a.telefon,
          "dom": dom_wlasciciela(u, {}), "kiedy": time.strftime("%Y-%m-%dT%H:%M:%S")}
    zapisz_stan(u, st)
    print(_w_jezyku(f"Telefon dla floty włączony: serwer MCP {serwer} ({python}).",
                    f"Phones for the team are on: MCP server {serwer} ({python})."))
    if uwaga := _uwaga_o_liscie(serwer, *szybcy_dostawcy(u)):
        print(_w_jezyku("Uwaga: ", "Note: ") + ". ".join(uwaga) + ".", file=sys.stderr)
    try:
        zmienione = ustaw_w_profilach(u, klucze_profili(u))
    except BladTelefonu as e:
        print(_w_jezyku(f"BŁĄD: stan zapisany, ale profili nie zmieniłem: {e}. Wpis dopisze następne jarvo update albo "
                        "jarvo telefon on jeszcze raz.",
                        f"ERROR: the setting is saved, but the profiles were not changed: {e}. The next jarvo update "
                        "or another jarvo telefon on adds the entry."), file=sys.stderr)
        return 1
    if not zainstalowane(u):
        print(_w_jezyku("Profil jarvo (ani agent z przydziałem) nie jest jeszcze zainstalowany: wpis dopisze instalacja "
                        "floty.", "The jarvo profile is not installed yet: installing the team adds the entry."))
        return 0
    if not zmienione:
        print(_w_jezyku("Profile miały już ten wpis: bez restartu bramy.",
                        "The profiles already had this entry: no gateway restart."))
        return 0
    opis = {ag: _w_jezyku(f"tylko telefon {tel}", f"phone {tel} only") for ag, tel in przydzialy(st).items()}
    wszystkie = _w_jezyku("wszystkie telefony", "all phones")
    print(_w_jezyku(f"Wpis mcp_servers.{SERWER} w profilach: ", f"Entry mcp_servers.{SERWER} in profiles: ")
          + ", ".join(f"{ag} ({opis.get(ag, wszystkie)})" for ag in zmienione) + ".")
    return _restart(u, "telefon w profilach", "phones in the profiles")


def polecenie_off(u: Uklad, a, _reszta=(), _ot=None) -> int:
    if not przy_uzyciu.natywnie(u):
        return _bez_instalacji(u)
    if (kod := _odmowa_floty(u, "Telefon dla floty wyłącza")) is not None:
        return kod
    st = stan_telefonu(u)
    st.update(wlaczony=False, kiedy=time.strftime("%Y-%m-%dT%H:%M:%S"))
    zapisz_stan(u, st)
    print(_w_jezyku("Telefon dla floty wyłączony: następna instalacja floty nie dopisze serwera phone. Włączenie: "
                    "jarvo telefon on --phoneuse KATALOG.",
                    "Phones for the team are off: the next installation does not add the phone server. To turn them "
                    "on: jarvo telefon on --phoneuse FOLDER."))
    if not zainstalowane(u):
        return 0
    try:
        z_wpisem = [ag for ag, w in wpisy_w_profilach(u).items() if isinstance(w, dict)]
        zmienione = ustaw_w_profilach(u, {ag: {f"{KLUCZ}.enabled": False} for ag in z_wpisem})
    except BladTelefonu as e:
        print(_w_jezyku(f"BŁĄD: profili nie zmieniłem: {e}. Serwer phone zniknie z nich przy następnym jarvo update.",
                        f"ERROR: the profiles were not changed: {e}. The next jarvo update removes the phone server "
                        "from them."), file=sys.stderr)
        return 1
    if not zmienione:
        return 0
    print(f"mcp_servers.{SERWER}.enabled: false" + _w_jezyku(" w profilach: ", " in profiles: ")
          + f"{', '.join(zmienione)}.")
    return _restart(u, "wyłączenie telefonu", "turning the phones off")


def _zly_profil(profil: str) -> bool:
    if PROFIL_BIZNESOWY.fullmatch(profil):
        return False
    print(_w_jezyku(f"{profil!r}: przydział dostaje agent biznesowy floty (jarvo-<nazwa>, np. jarvo-sklep); Jarvo ma "
                    "wszystkie telefony bez przydziału.",
                    f"{profil!r}: a phone is assigned to a business agent (jarvo-<name>, e.g. jarvo-sklep); Jarvo has "
                    "all phones without an assignment."), file=sys.stderr)
    return True


def _restart(u: Uklad, co_pl: str, co_en: str) -> int:
    return restart_gdy_wolno(u, _w_jezyku(co_pl, co_en))


def polecenie_przydziel(u: Uklad, a, _reszta=(), _ot=None) -> int:
    """Jeden telefon dla agenta biznesowego: serwer phone z PHONEUSE_ONLY tylko w jego profilu."""
    if not przy_uzyciu.natywnie(u):
        return _bez_instalacji(u)
    if (kod := _odmowa_floty(u, "Telefon agentowi przydziela")) is not None:
        return kod
    if _zly_profil(a.profil):
        return 2
    if not NAZWA_TELEFONU.fullmatch(a.telefon):
        return _zla_nazwa(a.telefon)
    st = stan_telefonu(u)
    st["profile"] = {**przydzialy(st), a.profil: a.telefon}
    zapisz_stan(u, st)
    print(_w_jezyku(f"{a.profil}: przydzielony telefon {a.telefon} (serwer phone tylko z tym telefonem, PHONEUSE_ONLY).",
                    f"{a.profil}: phone {a.telefon} assigned (the phone server shows only this phone, PHONEUSE_ONLY)."))
    if not st.get("wlaczony"):
        print(_w_jezyku("Telefon dla floty nie jest włączony: wpis w profilu dopisze jarvo telefon on --phoneuse KATALOG.",
                        "Phones for the team are off: jarvo telefon on --phoneuse FOLDER adds the entry to the profile."))
        return 0
    if not config_profilu(u, a.profil).is_file():
        print(_w_jezyku(f"Profil {a.profil} nie jest jeszcze zainstalowany: wpis dopisze instalacja floty.",
                        f"Profile {a.profil} is not installed yet: installing the team adds the entry."))
        return 0
    try:
        zmienione = ustaw_w_profilach(u, klucze_profili(u, [a.profil]))
    except BladTelefonu as e:
        print(_w_jezyku(f"BŁĄD: przydział zapisany, ale profilu nie zmieniłem: {e}. Wpis dopisze następne jarvo update.",
                        f"ERROR: the assignment is saved, but the profile was not changed: {e}. The next jarvo update "
                        "adds the entry."), file=sys.stderr)
        return 1
    if not zmienione:
        print(_w_jezyku(f"Profil {a.profil} miał już ten wpis: bez restartu bramy.",
                        f"Profile {a.profil} already had this entry: no gateway restart."))
        return 0
    return _restart(u, f"telefon {a.telefon} w profilu {a.profil}", f"phone {a.telefon} in profile {a.profil}")


def polecenie_zabierz(u: Uklad, a, _reszta=(), _ot=None) -> int:
    """Bez przydziału agent biznesowy nie ma serwera phone: enabled: false teraz, jarvo update usuwa wpis."""
    if not przy_uzyciu.natywnie(u):
        return _bez_instalacji(u)
    if (kod := _odmowa_floty(u, "Telefon agentowi zabiera")) is not None:
        return kod
    if _zly_profil(a.profil):
        return 2
    st = stan_telefonu(u)
    zostaja = {ag: tel for ag, tel in przydzialy(st).items() if ag != a.profil}
    if zostaja:
        st["profile"] = zostaja
    else:
        st.pop("profile", None)
    zapisz_stan(u, st)
    print(_w_jezyku(f"{a.profil}: bez telefonu (przydział zdjęty).", f"{a.profil}: no phone (assignment removed)."))
    if not config_profilu(u, a.profil).is_file():
        return 0
    try:
        if not isinstance(wpisy_w_profilach(u, [a.profil]).get(a.profil), dict):
            return 0
        zmienione = ustaw_w_profilach(u, {a.profil: {f"{KLUCZ}.enabled": False}})
    except BladTelefonu as e:
        print(_w_jezyku(f"BŁĄD: profilu nie zmieniłem: {e}. Serwer phone zniknie z niego przy następnym jarvo update.",
                        f"ERROR: the profile was not changed: {e}. The next jarvo update removes the phone server from "
                        "it."), file=sys.stderr)
        return 1
    if not zmienione:
        return 0
    print(f"mcp_servers.{SERWER}.enabled: false" + _w_jezyku(" w profilu ", " in profile ") + f"{a.profil}.")
    return _restart(u, f"zabranie telefonu profilowi {a.profil}", f"taking the phone from profile {a.profil}")


def opis_stanu(u: Uklad) -> dict:
    st = stan_telefonu(u)
    python = Path(st["python"]) if st.get("python") else python_domyslny()
    serwer = Path(st["serwer"]) if st.get("serwer") else None
    wersja, blad_sdk = wersja_sdk(python) if python.is_file() else (None, _w_jezyku("brak pliku", "file missing"))
    adb = adb_floty(u)
    try:
        profile, blad_profili = wpisy_w_profilach(u), None
    except (BladTelefonu, ValueError, IndexError) as e:
        profile, blad_profili = None, str(e)
    szybcy, blad = szybcy_dostawcy(u)
    uwaga = _uwaga_o_liscie(serwer, szybcy, blad)
    # wpisy profili, w których stoi inna lista niż w pliku
    stare = [ag for ag, w in (profile or {}).items() if isinstance(w, dict) and w.get("enabled") is not False
             and ((w.get("env") or {}).get(LISTA_DOSTAWCOW) or "") != (_tekst_listy(szybcy) if szybcy else "")]
    return {"wlaczony": bool(st.get("wlaczony")), "wlaczano": bool(st), "kiedy": st.get("kiedy"),
            "szybcy_dostawcy": _nazwy(szybcy), "uwaga_dostawcow": ". ".join(uwaga) if uwaga else None,
            "stara_lista": stare,
            "python": str(python), "python_jest": python.is_file(), "sdk": wersja, "blad_sdk": blad_sdk or None,
            "serwer": str(serwer) if serwer else None, "serwer_jest": bool(serwer and serwer.is_file()),
            "telefon": st.get("telefon"), "adb": str(adb) if adb else None, "przydzialy": przydzialy(st),
            "profile": profile, "blad_profili": blad_profili}


def _opis_wpisu(w) -> str:
    if w is None:
        return _w_jezyku("profil niezainstalowany", "profile not installed")
    if w is False:
        return _w_jezyku("bez serwera phone", "no phone server")
    stan = (_w_jezyku("wyłączony (enabled: false)", "off (enabled: false)") if w.get("enabled") is False
            else _w_jezyku("włączony", "on"))
    include = (w.get("tools") or {}).get("include") if isinstance(w.get("tools"), dict) else None
    env = w.get("env") if isinstance(w.get("env"), dict) else {}
    tylko = env.get("PHONEUSE_ONLY")
    modele = [_w_jezyku("szybcy dostawcy", "fast providers")] if env.get(LISTA_DOSTAWCOW) else []
    modele += [str(env.get("PHONEUSE_TASK_MODEL") or _w_jezyku("bez zapasu (dostawca głównego modelu nie ma API dla "
                                                               "`task`)", "no fallback (the main model's provider has "
                                                               "no API for `task`)"))]
    return (_w_jezyku("serwer phone ", "phone server ") + f"{stan}, "
            + (_w_jezyku("narzędzia: ", "tools: ") + ", ".join(include) if include
               else _w_jezyku("wszystkie narzędzia", "all tools"))
            + (_w_jezyku(f", tylko telefon {tylko}", f", phone {tylko} only") if tylko else "")
            + f", task: {' → '.join(modele)}")


def polecenie_status(u: Uklad, a, _reszta=(), _ot=None) -> int:
    if not przy_uzyciu.natywnie(u):
        return _bez_instalacji(u)
    s = opis_stanu(u)
    if getattr(a, "json", False):
        print(json.dumps(s, ensure_ascii=False, indent=2))
        return 0
    stan = (_w_jezyku("włączony", "on") if s["wlaczony"]
            else _w_jezyku("wyłączony", "off") if s["wlaczano"] else _w_jezyku("jeszcze nie włączony", "not turned on yet"))
    print(_w_jezyku(f"Telefon dla floty (PHONEUSE, serwer MCP {SERWER}): ",
                    f"Phones for the team (PHONEUSE, MCP server {SERWER}): ") + stan
          + ("" if s["wlaczony"] else _w_jezyku(" (jarvo telefon on --phoneuse KATALOG)",
                                                " (jarvo telefon on --phoneuse FOLDER)")))
    if s["serwer"]:
        print(_w_jezyku("  serwer: ", "  server: ") + s["serwer"]
              + ("" if s["serwer_jest"] else _w_jezyku(" (BRAK PLIKU)", " (FILE MISSING)")))
    print(f"  python: {s['python']}" + (f", mcp {s['sdk']}" if s["sdk"] else f" ({s['blad_sdk']})"))
    print("  adb: " + (s["adb"] + _w_jezyku(" (ten sam co jarvo android)", " (the same as jarvo android)") if s["adb"]
                       else _w_jezyku("platform-tools Jarva nie ma (jarvo android on): PHONEUSE weźmie swój adb",
                                      "no platform-tools from Jarvo (jarvo android on): PHONEUSE uses its own adb")))
    if s["telefon"]:
        print(_w_jezyku("  telefon domyślny: ", "  default phone: ") + str(s["telefon"]))
    if s["szybcy_dostawcy"]:
        print(_w_jezyku("  szybcy dostawcy dla task: ", "  fast providers for task: ") + ", ".join(s["szybcy_dostawcy"]))
    if s["uwaga_dostawcow"]:
        print(_w_jezyku("  UWAGA: ", "  NOTE: ") + s["uwaga_dostawcow"])
    elif s["stara_lista"]:
        print(_w_jezyku("  UWAGA: lista szybkich dostawców zmieniła się po ostatnim jarvo telefon on; ponów je, żeby "
                        "działała w: ", "  NOTE: the list of fast providers changed after the last jarvo telefon on; run "
                        "it again to use it in: ") + ", ".join(s["stara_lista"]))
    for agent, tel in s["przydzialy"].items():
        print(_w_jezyku("  przydział: ", "  assignment: ") + f"{agent} → {tel} (jarvo telefon zabierz {agent})")
    if s["profile"] is None:
        print(_w_jezyku("  profile: nie sprawdzę", "  profiles: could not check") + f" ({s['blad_profili']})")
    else:
        for agent, w in s["profile"].items():
            print(f"  {agent}: {_opis_wpisu(w)}")
    return 0


# ---------------------------------------------------------------- spis telefonów floty

NOTATKA_SPISU = ("jarvo", "knowledge", "fleet", "telefony.md")          # pod <dane>
POCZATEK_SPISU, KONIEC_SPISU = "<!-- spis:start -->", "<!-- spis:koniec -->"
CZAS_SPISU = 20.0                                                       # sekundy na jedno polecenie adb
USLUGI = {"com.google": "Google", "com.github.android": "GitHub", "com.reddit.account": "Reddit",
          "com.twitter.android.auth.login": "X", "com.facebook.auth.login": "Facebook",
          "www.instagram.com": "Instagram", "com.linkedin.android": "LinkedIn", "org.telegram.messenger": "Telegram",
          "com.whatsapp": "WhatsApp", "com.microsoft.workaccount": "Microsoft"}
POMIJANE_TYPY = {"com.google.android.apps.tachyon", "USIM Account", "com.android.localphone",
                 "com.android.sim", "com.google.android.apps.meetings"}
POMIJANE_NAZWY = {"Reddit for Android", "Meet", "USIM1", "USIM2", "SIM1", "SIM2"}
KONTO = re.compile(r"Account \{name=(.*?), type=([^}]*)\}")
NIE_ODPOWIADA = "- nie odpowiada, dane z poprzedniego spisu"
# subskrypcja w `dumpsys isub` (Android 13: `{id=…`, nowsze: `[SubscriptionInfoInternal: id=…`); wiersze dziennika
# („… - Active subscription info list changed. [{id=…”) zaczynają się datą i są pomijane; iccId się nie czyta
SUBSKRYPCJA = re.compile(r"^\s*(?:\{|\[SubscriptionInfoInternal:\s*)id=(\d+)\b")
SLOT = re.compile(r"\bsimSlotIndex=(-?\d+)")
NAZWA_SIM = re.compile(r"\bdisplayName=(.*?)\s+\w+=")
WIDOCZNA = {"READY", "LOADED"}


def _powloka(adb: str, adres: str, polecenie: str) -> str | None:
    """`adb -s ADRES shell POLECENIE`: wyjście albo None (telefon nie odpowiada, błąd, przekroczony czas)."""
    try:
        r = subprocess.run([adb, "-s", adres, "shell", polecenie], capture_output=True, text=True,
                           errors="replace", timeout=CZAS_SPISU)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return r.stdout if r.returncode == 0 else None


def konta_z_dumpsys(tekst: str) -> tuple[list[str], list[dict]]:
    """Konta Google i konta w aplikacjach z `dumpsys account` (bez powtórzeń i kont systemowych)."""
    google: list[str] = []
    aplikacje: list[dict] = []
    for nazwa, typ in KONTO.findall(tekst):
        nazwa, typ = nazwa.strip(), typ.strip()
        if typ in POMIJANE_TYPY or nazwa in POMIJANE_NAZWY:
            continue
        if typ == "com.google":
            if nazwa not in google:
                google.append(nazwa)
            continue
        wpis = {"usluga": USLUGI.get(typ, typ), "login": nazwa}
        if wpis not in aplikacje:
            aplikacje.append(wpis)
    return google, aplikacje


def subskrypcje_z_isub(tekst: str) -> list[dict]:
    """Subskrypcje SIM z `dumpsys isub`: [{"id", "slot", "nazwa"}] bez powtórzeń; przy kilku wpisach jednej
    subskrypcji wygrywa ten z gniazdem (slot ≥ 0)."""
    subs: dict[str, dict] = {}
    for linia in tekst.splitlines():
        m = SUBSKRYPCJA.match(linia)
        if not m:
            continue
        slot, nazwa = SLOT.search(linia), NAZWA_SIM.search(linia)
        wpis = {"id": m.group(1), "slot": int(slot.group(1)) if slot else -1,
                "nazwa": nazwa.group(1).strip() if nazwa else ""}
        if m.group(1) not in subs or (subs[m.group(1)]["slot"] < 0 <= wpis["slot"]):
            subs[m.group(1)] = wpis
    return list(subs.values())


def opis_sim(subs: list[dict], stany: list[str], operator: str) -> str | None:
    """Tekst SIM: „SIM X”, „SIM niewidoczna dla telefonu (…)” albo None (bez SIM). `stany` = gsm.sim.state po
    gniazdach; subskrypcja bez gniazda (simSlotIndex -1) to stary wpis i nie daje nazwy operatora."""
    if WIDOCZNA & set(stany):
        nazwa = next((s["nazwa"] for s in subs if 0 <= s["slot"] < len(stany) and stany[s["slot"]] in WIDOCZNA
                      and s["nazwa"]), operator)
        return f"SIM {nazwa or 'bez nazwy'}"
    return "SIM niewidoczna dla telefonu (sprawdź SIM w gnieździe)" if subs else None


def zmierz_telefon(adb: str, nazwa: str, adres: str, numer: str | None) -> dict:
    wynik = {"nazwa": nazwa, "adres": adres, "numer": numer, "odpowiada": False, "model": None, "sim": None,
             "google": [], "aplikacje": [], "kiedy": time.strftime("%Y-%m-%d %H:%M")}
    konta = _powloka(adb, adres, "dumpsys account")
    props = _powloka(adb, adres, "getprop gsm.sim.state; getprop gsm.operator.alpha; getprop ro.product.model")
    if konta is None or props is None:
        return wynik
    isub = _powloka(adb, adres, "dumpsys isub") or ""
    linie = [*props.splitlines(), "", "", ""]
    stany = [s.strip() for s in linie[0].split(",")]
    operator = next((o.strip() for o in linie[1].split(",") if o.strip()), "")
    wynik["google"], wynik["aplikacje"] = konta_z_dumpsys(konta)
    wynik.update(odpowiada=True, model=linie[2].strip() or None,
                 sim=opis_sim(subskrypcje_z_isub(isub), stany, operator))
    return wynik


def _sekcja_en(t: dict) -> str:
    """`_sekcja` dla terminala po angielsku; notatka w skarbcu zostaje po polsku, bo po niej poznaje się stare sekcje."""
    apl = "; ".join(f"{a['usluga']}: {a['login']}" for a in t["aplikacje"]) or "none"
    sim = (t["sim"] or "no SIM").replace("SIM niewidoczna dla telefonu (sprawdź SIM w gnieździe)",
                                         "the phone does not see the SIM (check the SIM slot)")
    return "\n".join([f"### {t['nazwa']}", f"- adb address: {t['adres']}", f"- model: {t['model'] or 'unknown'}",
                      f"- {sim.replace('SIM bez nazwy', 'SIM without a name')}", f"- number: {t['numer'] or 'unknown'}",
                      f"- Google accounts: {', '.join(t['google']) or 'none'}", f"- app accounts: {apl}",
                      f"- measured: {t['kiedy']}"])


def _sekcja(t: dict) -> str:
    apl = "; ".join(f"{a['usluga']}: {a['login']}" for a in t["aplikacje"]) or "brak"
    return "\n".join([f"### {t['nazwa']}", f"- adres adb: {t['adres']}", f"- model: {t['model'] or 'nieznany'}",
                      f"- {t['sim'] or 'bez SIM'}", f"- numer: {t['numer'] or 'numer nieustalony'}",
                      f"- konta Google: {', '.join(t['google']) or 'brak'}", f"- konta w aplikacjach: {apl}",
                      f"- pomiar: {t['kiedy']}"])


def _stare_sekcje(notatka: str) -> dict[str, str]:
    """Sekcje `### nazwa` z poprzedniego bloku spisu (bez starej linii „nie odpowiada”)."""
    if POCZATEK_SPISU not in notatka or KONIEC_SPISU not in notatka:
        return {}
    blok = notatka.split(POCZATEK_SPISU, 1)[1].split(KONIEC_SPISU, 1)[0]
    sekcje = {}
    for kawalek in re.split(r"(?m)^(?=### )", blok):
        if kawalek.startswith("### "):
            linie = [x for x in kawalek.strip().splitlines() if not x.startswith(NIE_ODPOWIADA)]
            sekcje[linie[0][4:].strip()] = "\n".join(linie)
    return sekcje


def blok_spisu(pomiar: list[dict], stara_notatka: str = "") -> str:
    stare = _stare_sekcje(stara_notatka)
    czesci = []
    for t in pomiar:
        if t["odpowiada"]:
            czesci.append(_sekcja(t))
        else:
            czesci.append((stare.get(t["nazwa"]) or f"### {t['nazwa']}\n- adres adb: {t['adres']}")
                          + f"\n{NIE_ODPOWIADA} (próba {t['kiedy']})")
    return (f"{POCZATEK_SPISU}\n_Blok generuje `jarvo telefon spis` z pomiaru adb; nie edytuj go ręcznie._\n\n"
            + "\n\n".join(czesci) + f"\n{KONIEC_SPISU}")


def nowa_notatka(blok: str) -> str:
    dzis = time.strftime("%Y-%m-%d")
    return (f"---\ntyp: fakt\ntagi: [telefony, flota, konta, sim]\nutworzono: {dzis}\nzmieniono: {dzis}\n"
            "status: aktualna\nzrodlo: pomiar `jarvo telefon spis` (adb dumpsys account, getprop) i wpisy agentów\n"
            "---\n# Telefony floty\n\n**Działasz na telefonie, którego konto jest potrzebne, a polecenie „na każdym "
            "telefonie” robisz po kolei na każdym; numer do SMS tylko z tego spisu.**\n\n## Spis z pomiaru\n" + blok
            + "\n\n## Konta założone w serwisach\n"
            "Każde konto założone na telefonie floty dopisujesz tu od razu: serwis, login lub mail, telefon, data.\n")


def zapisz_spis(sciezka: Path, pomiar: list[dict]) -> None:
    stara = sciezka.read_text(encoding="utf-8") if sciezka.is_file() else ""
    blok = blok_spisu(pomiar, stara)
    if POCZATEK_SPISU in stara and KONIEC_SPISU in stara:
        przed, reszta = stara.split(POCZATEK_SPISU, 1)
        nowa = przed + blok + reszta.split(KONIEC_SPISU, 1)[1]
    elif stara:
        nowa = stara.rstrip("\n") + "\n\n## Spis z pomiaru\n" + blok + "\n"
    else:
        nowa = nowa_notatka(blok)
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    przenosne.zapisz_atomowo(sciezka, nowa)


def polecenie_spis(u: Uklad, a, _reszta=(), _ot=None) -> int:
    st = stan_telefonu(u)
    adresy = st.get("adresy") if isinstance(st.get("adresy"), dict) else {}
    numery = st.get("numery") if isinstance(st.get("numery"), dict) else {}
    if not adresy:
        przyklad = "{\"first\": \"100.99.219.95:5555\"}"
        print(_w_jezyku(f"BŁĄD: brak adresów telefonów (klucz `adresy` w <stan>/telefon.json, np. {przyklad}).",
                        f"ERROR: no phone addresses (key `adresy` in <stan>/telefon.json, e.g. {przyklad})."),
              file=sys.stderr)
        return 1
    adb = adb_floty(u)
    if not adb:
        print(_w_jezyku("BŁĄD: brak adb Jarva (jarvo android on).", "ERROR: Jarvo's adb is missing (jarvo android on)."),
              file=sys.stderr)
        return 1
    pomiar = [zmierz_telefon(str(adb), n, str(adr), numery.get(n)) for n, adr in sorted(adresy.items())]
    sciezka = Path(u.dane).joinpath(*NOTATKA_SPISU)
    if not getattr(a, "bez_zapisu", False):
        zapisz_spis(sciezka, pomiar)
    if getattr(a, "json", False):
        print(json.dumps(pomiar, ensure_ascii=False, indent=2))
    else:
        for t in pomiar:
            print(_w_jezyku(_sekcja(t), _sekcja_en(t)) if t["odpowiada"] else f"### {t['nazwa']}\n" + _w_jezyku(
                NIE_ODPOWIADA[2:], "not answering, data from the previous list"))
        if not getattr(a, "bez_zapisu", False):
            print(_w_jezyku(f"\nZapisane w {sciezka}", f"\nSaved in {sciezka}"))
    return 0


# ---------------------------------------------------------------- jarvo doctor

def sprawdzenia(u: Uklad, ot=None) -> list[dict]:
    """Wyniki dla `jarvo doctor` (niczego nie zapisują). Telefon nie jest wymagany."""
    if not przy_uzyciu.natywnie(u):
        return []
    st = stan_telefonu(u)
    if not st.get("wlaczony"):
        return [_wynik("telefon (PHONEUSE)", "ok", _w_jezyku(
            "nie włączony (opcjonalny): jarvo telefon on --phoneuse <katalog PHONEUSE>",
            "not turned on (optional): jarvo telefon on --phoneuse <PHONEUSE folder>"))]
    python, serwer = Path(str(st.get("python") or "")), Path(str(st.get("serwer") or ""))
    blad = sprawdz_pliki(python, serwer)
    if blad:
        return [_wynik("telefon (PHONEUSE)", "uwaga", blad, _w_jezyku(
            "Potem jarvo telefon on --phoneuse <katalog PHONEUSE> albo jarvo telefon off.",
            "Then jarvo telefon on --phoneuse <PHONEUSE folder> or jarvo telefon off."))]
    dostawcy, blad = szybcy_dostawcy(u)
    if uwaga := _uwaga_o_liscie(serwer, dostawcy, blad):
        return [_wynik("telefon (PHONEUSE)", "uwaga", *uwaga)]
    przydzialy_ = ", ".join(f"{ag} → {tel}" for ag, tel in przydzialy(st).items())
    szybcy = ", ".join(_nazwy(dostawcy))
    return [_wynik("telefon (PHONEUSE)", "ok",
                   _w_jezyku(f"serwer MCP {SERWER} włączony: jarvo, wszystkie narzędzia",
                             f"MCP server {SERWER} is on: jarvo, all tools")
                   + (_w_jezyku("; przydziały: ", "; assignments: ") + przydzialy_ if przydzialy_ else "")
                   + (_w_jezyku("; szybcy dostawcy: ", "; fast providers: ") + szybcy if szybcy else ""))]


# ---------------------------------------------------------------- parser

def dodaj_polecenia(sub) -> None:
    """Polecenie `telefon` w parserze jarvo (cli._parser); funkcje biorą (u, a, reszta, ot). Samo `jarvo telefon` =
    status."""
    s = sub.add_parser("telefon", help="telefon przez PHONEUSE: status, on, off, przydziel, zabierz",
                       description="Serwer MCP PHONEUSE (phone_mcp.py) w profilu jarvo (wszystkie narzędzia) i w "
                                   "profilach agentów biznesowych z przydziałem (jeden telefon).")
    s.set_defaults(funkcja=polecenie_status, json=False)
    t = s.add_subparsers(dest="telefon_polecenie", metavar="polecenie", title="polecenia")
    k = t.add_parser("status", help="stan, pliki, SDK, adb, wpis w profilach")
    k.add_argument("--json", action="store_true")
    k.set_defaults(funkcja=polecenie_status)
    k = t.add_parser("on", help="włącz: sprawdza PHONEUSE i SDK, wpis w profilach, restart bramy bez kart w toku")
    k.add_argument("--phoneuse", required=True, metavar="KATALOG", help="katalog repo PHONEUSE (z tools/phone_mcp.py)")
    k.add_argument("--python", metavar="PYTHON", help=f"Python z {SDK} (domyślnie ~/.phoneuse/mcp-venv)")
    k.add_argument("--telefon", metavar="NAZWA", help="domyślny telefon serwera (PHONEUSE_PHONE; domyślnie pierwszy)")
    k.set_defaults(funkcja=polecenie_on)
    k = t.add_parser("off", help="wyłącz: enabled: false w profilach, restart bramy bez kart w toku")
    k.set_defaults(funkcja=polecenie_off)
    k = t.add_parser("przydziel", help="jeden telefon dla agenta biznesowego (PHONEUSE_ONLY), restart bez kart w toku")
    k.add_argument("profil", metavar="PROFIL", help="agent biznesowy, np. jarvo-sklep")
    k.add_argument("telefon", metavar="TELEFON", help="nazwa telefonu z PHONEUSE (list_phones)")
    k.set_defaults(funkcja=polecenie_przydziel)
    k = t.add_parser("zabierz", help="zdejmij przydział: enabled: false w profilu agenta")
    k.add_argument("profil", metavar="PROFIL")
    k.set_defaults(funkcja=polecenie_zabierz)
    k = t.add_parser("spis", help="spis telefonów floty z pomiaru adb do notatki fleet/telefony.md")
    k.add_argument("--json", action="store_true", help="wypisz wynik pomiaru jako JSON")
    k.add_argument("--bez-zapisu", action="store_true", help="nie zapisuj notatki")
    k.set_defaults(funkcja=polecenie_spis)


def main(argv: list[str] | None = None) -> int:
    """`python -I -X utf8 jarvo/telefon.py <status|on|off|przydziel|zabierz> …` bez reszty CLI."""
    for strumien in (sys.stdout, sys.stderr):
        with contextlib.suppress(AttributeError, ValueError):
            strumien.reconfigure(errors="replace")
    p = argparse.ArgumentParser(prog="jarvo", description="Telefon przez PHONEUSE (docs/MOBILE.md).")
    sub = p.add_subparsers(dest="polecenie", metavar="polecenie", title="polecenia")
    sub.required = True
    dodaj_polecenia(sub)
    a = p.parse_args(["telefon", *(sys.argv[1:] if argv is None else argv)])
    try:
        u = przy_uzyciu.uklad()
    except sciezki.BladUkladu as e:
        print(f"BŁĄD: {e}", file=sys.stderr)
        return 1
    try:
        return int(a.funkcja(u, a, [], None) or 0)
    except KeyboardInterrupt:
        print()
        return 130


if __name__ == "__main__":
    sys.exit(main())
