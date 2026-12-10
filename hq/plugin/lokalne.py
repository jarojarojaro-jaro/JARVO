"""Modele na tym komputerze w oknie MODEL (docs/HQ.md „Model na tym komputerze”; 8.12 właściciel: lokalny model ma się
wykrywać sam, bez wpisywania adresu ani polecenia).

- **Wykrywanie.** Serwer zgodny z OpenAI na standardowym porcie 127.0.0.1 (llama-server 8080 i 9931, domyślny port
  llama-server b13077 bez --port; Ollama 11434, LM Studio 1234, vLLM 8000, llama-swap 18080) panel znajduje krótkim
  `GET /v1/models` (0,5 s, wszystkie porty naraz, wynik
  w pamięci 45 s) przy starcie i przy otwarciu okna MODEL. Jego modele stoją w oknie w sekcji „Na tym komputerze”
  (komendy.Wykonawca.opcje) z adresem do podpięcia.
- **Podpięcie.** Pierwszy wybór takiego modelu albo ręczne „Model na tym komputerze” z adresem (`POST /app/lokalne`,
  trasy_aplikacji.py) idzie tym samym kodem co `jarvo local-ai on` (jarvo/local_ai.wlacz aktywnej wersji Jarva:
  dostawca `local-ai` w `providers:` config.yaml każdego profilu, restart bramy tylko bez pracy w toku). Opcjonalny
  klucz serwera trafia do głównego .env jako LOCAL_AI_API_KEY i do profili jak inne klucze API (share_keys).
- **Adres.** Ścieżka pusta = `/v1`. Przez http tylko ten komputer (localhost, 127.0.0.0/8, ::1) i sieć prywatna
  (Tailscale 100.64.0.0/10, 10.0.0.0/8, 192.168.0.0/16; nazwa komputera musi się tam rozwiązać); poza nią tylko https.
  Sprawdzenie to jedno `GET <adres>/models` bez generowania.
"""
from __future__ import annotations

import ipaddress
import json
import os
import socket
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any, Callable

PORTY = ((8080, "llama-server"), (8091, "MLX"), (9931, "llama-server"), (11434, "Ollama"), (1234, "LM Studio"),
         (8000, "vLLM"), (18080, "llama-swap"))
DOSTAWCA = "local-ai"                    # = jarvo/local_ai.KLUCZ (dostawca Hermesa w providers: profili)
CZAS_WYKRYCIA_S = 0.5
PAMIEC_S = 45.0
CZAS_SPRAWDZENIA_S = 5.0
MODELE_MAKS = 200
ODPOWIEDZ_MAKS = 2_000_000
SIECI_PRYWATNE = tuple(ipaddress.ip_network(s) for s in ("100.64.0.0/10", "10.0.0.0/8", "192.168.0.0/16"))
KLUCZ_ENV = "LOCAL_AI_API_KEY"           # = jarvo/local_ai.KLUCZ_ENV

BLEDY = {
    "zly_adres": ("To nie jest adres serwera modelu. Wpisz na przykład http://127.0.0.1:8080/v1.",
                  "This is not a model server address. Enter for example http://127.0.0.1:8080/v1."),
    "adres_zewnetrzny": ("Bez https łączę się tylko z tym komputerem i siecią prywatną (Tailscale, 192.168.x.x, "
                         "10.x.x.x). Inny adres podaj z https.",
                         "Without https I only connect to this computer and the private network (Tailscale, "
                         "192.168.x.x, 10.x.x.x). Give any other address with https."),
    "brak_serwera": ("Pod {adres} nic nie odpowiada. Sprawdź, czy serwer modelu działa (np. llama-server --port 8080).",
                     "Nothing answers at {adres}. Check that the model server is running (e.g. llama-server --port 8080)."),
    "klucz": ("Serwer pod {adres} nie wpuszcza bez klucza albo odrzucił ten klucz. Wpisz klucz API serwera.",
              "The server at {adres} needs a key or rejected this one. Enter the server's API key."),
    "nie_openai": ("Pod {adres} działa coś innego niż API zgodne z OpenAI (nie ma listy /models).",
                   "Something other than an OpenAI compatible API runs at {adres} (no /models list)."),
    "brak_modeli": ("Serwer pod {adres} odpowiada, ale nie ma żadnego modelu. Wczytaj model i spróbuj jeszcze raz.",
                    "The server at {adres} answers but has no model. Load a model and try again."),
    "brak_instalacji": ("Ta instalacja nie ma kodu Jarva do zapisu ustawień modelu (kontener albo testy).",
                        "This installation has no Jarvo code to save model settings (container or tests)."),
}
# wynik restartu bramy po podpięciu (jarvo/telefon.restart_bramy_gdy_wolno) → zdanie dla właściciela
RESTART = {
    "zrestartowana": ("Brama Jarva wstała na nowo z tym serwerem: modele działają od następnej wiadomości.",
                      "Jarvo's gateway restarted with this server: the models work from the next message."),
    "bez_zmian": ("Ten serwer był już podłączony.", "This server was already connected."),
    "nie_dziala": ("Brama Jarva teraz nie działa: modele zadziałają, gdy wstanie.",
                   "Jarvo's gateway is not running: the models work once it starts."),
    "bez_nadzorcy": ("Brama Jarva działa bez nadzorcy: modele zadziałają po jej restarcie.",
                     "Jarvo's gateway runs without the supervisor: the models work after it restarts."),
    "karty": ("Agenci teraz pracują ({opis}), więc brama zostaje bez restartu. Modele zadziałają po jej następnym "
              "restarcie.", "Agents are working ({opis}), so the gateway is not restarted. The models work after "
                            "its next restart."),
    "praca": ("Agenci teraz pracują ({opis}), więc brama zostaje bez restartu. Modele zadziałają po jej następnym "
              "restarcie.", "Agents are working ({opis}), so the gateway is not restarted. The models work after "
                            "its next restart."),
    "nie_sprawdze": ("Nie sprawdziłem pracy agentów, więc brama zostaje bez restartu. Modele zadziałają po jej "
                     "następnym restarcie.", "I could not check the agents' work, so the gateway is not restarted. "
                                             "The models work after its next restart."),
    "blad": ("Restart bramy się nie udał ({opis}). Modele zadziałają po jej następnym restarcie.",
             "The gateway restart failed ({opis}). The models work after its next restart."),
}


class BladLokalnego(Exception):
    """kod z BLEDY; komunikat po polsku i angielsku z adresem."""

    def __init__(self, kod: str, adres: str = ""):
        pl, en = BLEDY[kod]
        super().__init__(pl.format(adres=adres))
        self.kod, self.komunikat, self.komunikat_en = kod, pl.format(adres=adres), en.format(adres=adres)


def _prywatny(ip: str) -> bool:
    a = ipaddress.ip_address(ip.split("%", 1)[0])
    if isinstance(a, ipaddress.IPv6Address) and a.ipv4_mapped:
        a = a.ipv4_mapped
    return a.is_loopback or any(a.version == n.version and a in n for n in SIECI_PRYWATNE)


def _host_lokalny(host: str, rozwiaz: Callable) -> bool:
    if host.lower() == "localhost":
        return True
    try:
        return _prywatny(host)
    except ValueError:
        pass
    try:
        adresy = {x[4][0] for x in rozwiaz(host, None)}
    except OSError:
        return False
    return bool(adresy) and all(_prywatny(str(a)) for a in adresy)


def adres_serwera(tekst: str, *, rozwiaz: Callable = socket.getaddrinfo) -> str:
    """Adres API do zapisu (`schemat://host[:port]/ścieżka`, pusta ścieżka = /v1) albo BladLokalnego `zly_adres` /
    `adres_zewnetrzny`."""
    t = (tekst or "").strip()
    if not t or len(t) > 300 or any(c.isspace() for c in t):
        raise BladLokalnego("zly_adres")
    if "://" not in t:
        t = "http://" + t
    try:
        p = urllib.parse.urlsplit(t)
        p.port                                          # noqa: B018  zły port = ValueError
    except ValueError:
        raise BladLokalnego("zly_adres") from None
    if p.scheme not in ("http", "https") or not p.hostname or p.username or p.password or p.query or p.fragment:
        raise BladLokalnego("zly_adres")
    if p.scheme == "http" and not _host_lokalny(p.hostname, rozwiaz):
        raise BladLokalnego("adres_zewnetrzny")
    return urllib.parse.urlunsplit((p.scheme, p.netloc, p.path.rstrip("/") or "/v1", "", ""))


def _okno_z_katalogu_mlx(model_id: str) -> int:
    """Jeśli `model_id` z `/v1/models` serwera MLX to ścieżka lokalnego katalogu z `config.json`, odczytuje
    `max_position_embeddings` (albo 0, gdy to nie katalog modelu)."""
    if not model_id or ("\n" in model_id) or ("\0" in model_id):
        return 0
    if not (model_id.startswith("/") or (len(model_id) > 2 and model_id[1] == ":")):
        return 0
    cfg_p = Path(model_id) / "config.json"
    if not cfg_p.is_file():
        return 0
    try:
        cfg = json.loads(cfg_p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 0
    if not isinstance(cfg, dict):
        return 0
    txt = cfg.get("text_config") if isinstance(cfg.get("text_config"), dict) else cfg
    for zrodlo in (txt, cfg):
        n = zrodlo.get("max_position_embeddings") or zrodlo.get("max_sequence_length")
        if isinstance(n, int) and not isinstance(n, bool) and n > 0:
            return n
    return 0


def sprawdz(adres: str, klucz: str = "", czas: float = CZAS_SPRAWDZENIA_S) -> dict[str, dict]:
    """Modele serwera z `GET <adres>/models` (kształt jarvo/local_ai.modele: {id: {"context_length": n}}) albo
    BladLokalnego `brak_serwera` / `klucz` / `nie_openai` / `brak_modeli`. Bez przekierowań (adres sprawdzony
    wyżej nie może prowadzić gdzie indziej)."""
    prosba = urllib.request.Request(adres.rstrip("/") + "/models",
                                    headers={"Accept": "application/json",
                                             **({"Authorization": f"Bearer {klucz}"} if klucz else {})})
    otwieracz = urllib.request.build_opener(_BezPrzekierowan)
    try:
        with otwieracz.open(prosba, timeout=czas) as r:
            surowe = r.read(ODPOWIEDZ_MAKS + 1)
    except urllib.error.HTTPError as e:
        raise BladLokalnego("klucz" if e.code in (401, 403) else "nie_openai", adres) from None
    except (OSError, ValueError):
        raise BladLokalnego("brak_serwera", adres) from None
    try:
        dane = json.loads(surowe[:ODPOWIEDZ_MAKS].decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        raise BladLokalnego("nie_openai", adres) from None
    if not isinstance(dane, dict) or not isinstance(dane.get("data"), list):
        raise BladLokalnego("nie_openai", adres)
    out: dict[str, dict] = {}
    for m in dane["data"][:MODELE_MAKS]:
        if not isinstance(m, dict) or not isinstance(m.get("id"), str) or not m["id"].strip():
            continue
        meta = m.get("meta") if isinstance(m.get("meta"), dict) else {}
        n = m.get("context_length") or m.get("context_window") or meta.get("n_ctx") or meta.get("n_ctx_train")
        if not (isinstance(n, int) and n > 0):
            n = _okno_z_katalogu_mlx(m["id"])
        out[m["id"]] = {"context_length": int(n)} if isinstance(n, int) and n > 0 else {}
    if not out:
        raise BladLokalnego("brak_modeli", adres)
    return out


class _BezPrzekierowan(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_a, **_k):
        return None


class Lokalne:
    """Wykrywanie serwerów na tym komputerze i podpięcie (jarvo/local_ai.py aktywnej wersji: JARVO_ROOT i JARVO_REPO
    w otoczeniu panelu). `modul`: () → (moduł local_ai, Uklad) zamiast kodu z JARVO_REPO (testy). `zapisz_klucz`:
    klucz serwera do głównego .env i profili (plugin_api). Wołać przez asyncio.to_thread."""

    Blad = BladLokalnego

    def __init__(self, env: dict | None = None, *, porty=PORTY, host: str = "127.0.0.1",
                 czas: float = CZAS_WYKRYCIA_S, pamiec_s: float = PAMIEC_S,
                 modul: Callable[[], tuple[Any, Any]] | None = None,
                 zapisz_klucz: Callable[[str], None] | None = None,
                 instalator: Callable[[], tuple[Any, Any, Path]] | None = None):
        self.env = dict(os.environ if env is None else env)
        root, app = self.env.get("JARVO_ROOT"), self.env.get("JARVO_REPO")
        self.app = Path(app) if root and app and (Path(app) / "jarvo" / "local_ai.py").is_file() else None
        self.porty, self.host, self.czas, self.pamiec_s = tuple(porty), host, czas, pamiec_s
        self._modul_z, self.zapisz_klucz, self._instalator_z = modul, zapisz_klucz, instalator
        self._zamek = threading.Lock()
        self._wynik: list[dict] | None = None
        self._t = 0.0
        self._plan_cache: dict | None = None
        self._plan_t = 0.0
        self._inst_zamek = threading.Lock()
        self._naprawa_trwa = False
        self._instalacja: dict[str, Any] = {"trwa": False, "etap": "", "opis": "", "opis_en": "",
                                            "procent": 0, "pobrano": 0, "razem": 0,
                                            "predkosc_bps": 0, "eta_s": None,
                                            "blad": "", "blad_en": "", "kod_bledu": "", "wynik": None}

    @property
    def dostepne(self) -> bool:
        return self._modul_z is not None or self._instalator_z is not None or self.app is not None

    def _modul_instalatora(self):
        if self._instalator_z is not None:
            return self._instalator_z()
        if self.app is None:
            raise BladLokalnego("brak_instalacji")
        if str(self.app) not in sys.path:
            sys.path.append(str(self.app))
        from jarvo import lokalny_instalator, przy_uzyciu
        return lokalny_instalator, przy_uzyciu.uklad(self.env), self.app

    def _modul(self):
        if self._modul_z is not None:
            return self._modul_z()
        if self.app is None:
            raise BladLokalnego("brak_instalacji")
        if str(self.app) not in sys.path:
            sys.path.append(str(self.app))            # na końcu: moduły Hermesa wygrywają z katalogami repo Jarva
        from jarvo import local_ai, przy_uzyciu
        return local_ai, przy_uzyciu.uklad(self.env)

    # ------------------------------------------------------------------------------------------- wykrywanie
    def _port(self, wpis: tuple[int, str]) -> dict | None:
        port, nazwa = wpis
        adres = f"http://{self.host}:{port}/v1"
        try:
            lista = sprawdz(adres, "", self.czas)
        except BladLokalnego:
            return None
        return {"adres": adres, "nazwa": nazwa, "port": port, "modele": list(lista),
                "okna": {k: v["context_length"] for k, v in lista.items() if v.get("context_length")}}

    def _porty_skanowania(self) -> list[tuple[int, str]]:
        lista = list(self.porty)
        if not self.dostepne:
            return lista
        try:
            mod, u, _app = self._modul_instalatora()
            stan = mod.wczytaj_stan_uslugi(u)
        except Exception:
            return lista
        port_s = int(stan.get("port") or 0)
        if port_s <= 0:
            return lista
        et = "MLX" if stan.get("silnik") == "mlx" else "llama-server"
        for i, (p, _n) in enumerate(lista):
            if p == port_s:
                if stan.get("silnik") == "mlx":
                    lista[i] = (p, et)
                return lista
        lista.insert(0, (port_s, et))
        return lista

    def serwery(self, *, odswiez: bool = False) -> list[dict]:
        """Serwery odpowiadające teraz: [{adres, nazwa, port, modele, okna}], w kolejności PORTY (oraz port
        zapisanej usługi z `<stan>/llama-server.json`, np. MLX na dynamicznym wolnym porcie). Jedno skanowanie
        naraz; kolejne pytania w ciągu PAMIEC_S dostają ten sam wynik."""
        with self._zamek:
            if not odswiez and self._wynik is not None and time.monotonic() - self._t < self.pamiec_s:
                return self._wynik
            porty = self._porty_skanowania()
            with ThreadPoolExecutor(max_workers=max(1, len(porty)), thread_name_prefix="jarvo-lokalne") as ex:
                self._wynik = [s for s in ex.map(self._port, porty) if s]
            self._t = time.monotonic()
            return self._wynik

    def ustawienie(self) -> dict:
        """`<stan>/local-ai.json` ({wlaczony, nazwa, adres}) albo {} (bez instalacji, bez ustawienia)."""
        if not self.dostepne:
            return {}
        try:
            local_ai, u = self._modul()
            d = local_ai.ustawienie(u)
        except Exception:
            return {}
        return d if isinstance(d, dict) else {}

    def stan(self) -> dict:
        """`GET /app/lokalne`: wykryte serwery, podpięty adres i to, czy instalacja umie zapisać ustawienie."""
        d = self.ustawienie()
        return {"serwery": self.serwery(), "dostepne": self.dostepne,
                "podlaczony": str(d.get("adres") or "") if d.get("wlaczony") else ""}

    def sprawdz_podlaczony(self) -> dict[str, dict]:
        """Modele odpowiadającego podpiętego serwera `local-ai` (`<stan>/local-ai.json`), albo {} gdy wyłączony/nie odpowiada."""
        d = self.ustawienie()
        if not d.get("wlaczony"):
            return {}
        adres = str(d.get("adres") or "").strip()
        if not adres:
            return {}
        try:
            return sprawdz(adres, czas=1.5)
        except Exception:
            return {}

    def uruchom(self) -> dict[str, Any]:
        """Uruchamia zainstalowany lokalny serwer `llama-server` zapisany w `<stan>/llama-server.json`."""
        mod, u, _app = self._modul_instalatora()
        wynik = mod.uruchom_zainstalowany(u)
        with self._zamek:
            self._wynik = None
        with self._inst_zamek:
            self._plan_cache = None
        return wynik

    def samonapraw(self, powod: str = "") -> dict[str, Any] | None:
        """Jednorazowa samonaprawa lokalnego serwera (obniża kandydata w `<stan>/llama-server.json` i restartuje;
        limit raz na 10 min w `lokalny_instalator.samonapraw_serwer`)."""
        if not self.dostepne:
            return None
        mod, u, _app = self._modul_instalatora()
        wynik = mod.samonapraw_serwer(u, powod=powod)
        if wynik is not None:
            with self._zamek:
                self._wynik = None
            with self._inst_zamek:
                self._plan_cache = None
        return wynik

    def samonapraw_w_tle(self, powod: str = "") -> bool:
        """Uruchamia `samonapraw` w tle bez blokowania pętli silnika (najwyżej jedno zadanie naraz)."""
        if not self.dostepne:
            return False
        with self._inst_zamek:
            if self._naprawa_trwa:
                return False
            self._naprawa_trwa = True

        def praca() -> None:
            try:
                self.samonapraw(powod)
            except Exception:
                pass
            finally:
                with self._inst_zamek:
                    self._naprawa_trwa = False

        threading.Thread(target=praca, name="jarvo-lokalne-naprawa", daemon=True).start()
        return True

    # ------------------------------------------------------------------------------------------- podpięcie
    def podlacz(self, adres: str, klucz: str = "", *, domyslny: bool = False) -> dict:
        """Sprawdzenie (jedno GET /models) i podpięcie serwera we wszystkich profilach: {adres, modele, restart,
        uwaga, uwaga_en}. Błędy: BladLokalnego."""
        adres = adres_serwera(adres)
        klucz = (klucz or "").strip()
        lista = sprawdz(adres, klucz)
        local_ai, u = self._modul()
        if klucz and self.zapisz_klucz is not None:
            self.zapisz_klucz(klucz)
        w = local_ai.wlacz(u, adres, lista=lista, z_kluczem=bool(klucz), domyslny=domyslny)
        wynik, opis = w.get("restart") or ("bez_zmian", "")
        pl, en = RESTART.get(wynik, RESTART["blad"])
        with self._zamek:
            self._wynik = None                         # następne okno MODEL pyta porty na nowo
        return {"adres": adres, "modele": list(lista), "restart": wynik,
                "uwaga": pl.format(opis=opis), "uwaga_en": en.format(opis=opis)}

    # ------------------------------------------------------------------------------------------- instalacja jednym kliknięciem
    def stan_instalacji(self) -> dict[str, Any]:
        with self._inst_zamek:
            return dict(self._instalacja)

    def plan(self, *, odswiez: bool = False) -> dict[str, Any]:
        """`GET /app/lokalne/plan`: dobrany model do sprzętu, rozmiar, jedno zdanie i bieżący postęp instalacji."""
        inst_stan = self.stan_instalacji()
        teraz = time.monotonic()
        with self._inst_zamek:
            bufor = self._plan_cache if (not odswiez and self._plan_cache and teraz - self._plan_t < 60.0) else None
        if bufor is None:
            if not self.dostepne:
                bufor = {
                    "mozliwy": False, "dostepne": False, "sprzet": None, "model": None,
                    "pobranie_bajty": 0, "pobranie_tekst": "", "pobranie_tekst_en": "",
                    "zdanie": BLEDY["brak_instalacji"][0], "zdanie_en": BLEDY["brak_instalacji"][1],
                    "powod": BLEDY["brak_instalacji"][0], "powod_en": BLEDY["brak_instalacji"][1],
                    "zainstalowany": False,
                }
            else:
                try:
                    mod, u, app = self._modul_instalatora()
                    p = mod.plan_instalacji(app, u=u)
                    bufor = {
                        "mozliwy": bool(p.get("mozliwy")), "dostepne": True,
                        "sprzet": p.get("sprzet"), "backend": p.get("backend", ""),
                        "model": p.get("model"), "pobranie_bajty": int(p.get("pobranie_bajty") or 0),
                        "pobranie_tekst": p.get("pobranie_tekst", ""), "pobranie_tekst_en": p.get("pobranie_tekst_en", ""),
                        "zdanie": p.get("zdanie", ""), "zdanie_en": p.get("zdanie_en", ""),
                        "powod": p.get("powod", ""), "powod_en": p.get("powod_en", ""),
                        "port": int(p.get("port") or 8080), "adres": p.get("adres", "http://127.0.0.1:8080/v1"),
                        "zainstalowany": bool(p.get("zainstalowany")),
                    }
                except Exception as e:
                    bufor = {
                        "mozliwy": False, "dostepne": False, "sprzet": None, "model": None,
                        "pobranie_bajty": 0, "pobranie_tekst": "", "pobranie_tekst_en": "",
                        "zdanie": f"Nie sprawdziłem sprzętu ({type(e).__name__}).",
                        "zdanie_en": f"Could not inspect hardware ({type(e).__name__}).",
                        "powod": f"Nie sprawdziłem sprzętu ({type(e).__name__}).",
                        "powod_en": f"Could not inspect hardware ({type(e).__name__}).",
                        "zainstalowany": False,
                    }
            with self._inst_zamek:
                self._plan_cache = bufor
                self._plan_t = teraz
        serwery = [] if inst_stan.get("trwa") else self.serwery()
        ust = {} if inst_stan.get("trwa") else self.ustawienie()
        return {**bufor, "dziala": bool(serwery), "serwery": serwery,
                "podlaczony": str(ust.get("adres") or "") if ust.get("wlaczony") else "",
                "instalacja": inst_stan}

    def sprawdz_hf(self, link: str) -> dict[str, Any]:
        """`GET /app/lokalne/hf`: sprawdza repo albo plik GGUF na Hugging Face (jedno zapytanie do API HF)
        i ocenia kwantyzacje pod pamięć tego komputera."""
        mod, _u, _app = self._modul_instalatora()
        info = mod.sprawdz_hf(link)
        kwanty = [
            {
                "id": k["id"], "kwantyzacja": k["kwantyzacja"],
                "rozmiar": int(k["rozmiar"]), "rozmiar_tekst": k["rozmiar_tekst"],
                "rozmiar_tekst_en": k["rozmiar_tekst_en"], "czesci": int(k["czesci"]),
                "ma_wizje": bool(k["ma_wizje"]), "miesci_sie": bool(k["miesci_sie"]),
                "z_zapasem": bool(k["z_zapasem"]), "tryb": k["tryb"],
                "pamiec_tekst": k["pamiec_tekst"], "pamiec_tekst_en": k["pamiec_tekst_en"],
                "polecana": bool(k["polecana"]), "glowny_plik": k["glowny_plik"],
                "mmproj_plik": k.get("mmproj_plik", ""),
            }
            for k in info["kwantyzacje"]
        ]
        return {
            "repo_id": info["repo_id"], "org": info["org"], "repo": info["repo"],
            "rewizja": info["rewizja"],
            "format": str(info.get("format") or "gguf"),
            "format_etykieta": str(info.get("format_etykieta") or "GGUF"),
            "obslugiwany": bool(info.get("obslugiwany", True)),
            "powod": str(info.get("powod") or ""),
            "powod_en": str(info.get("powod_en") or ""),
            "podpowiedz_gguf": str(info.get("podpowiedz_gguf") or ""),
            "ma_wizje": bool(info["ma_wizje"]),
            "moe": bool(info["moe"]), "sprzet": info["sprzet"],
            "sprzet_etykieta": info["sprzet_etykieta"],
            "kwantyzacje": kwanty, "domyslna": info["domyslna"],
            "wybrana": info["wybrana"], "wymuszona": bool(info["wymuszona"]),
        }

    def zacznij_instalacje(self, *, domyslny: bool = False, model_id: str = "",
                           hf: str = "", kwantyzacja: str = "",
                           po_sukcesie: Callable[[dict], None] | None = None) -> dict[str, Any]:
        """`POST /app/lokalne/zainstaluj`: uruchamia instalację w wątku w tle (jedna naraz) i zwraca jej stan."""
        mod, u, app = self._modul_instalatora()
        hf_czysty = (hf or "").strip()
        kwant_czysty = (kwantyzacja or "").strip()
        if hf_czysty:
            mod.parsuj_link_hf(hf_czysty)
        with self._inst_zamek:
            if self._instalacja.get("trwa"):
                return dict(self._instalacja)
            self._instalacja = {
                "trwa": True, "etap": "start",
                "opis": "Przygotowuję instalację…", "opis_en": "Preparing installation…",
                "procent": 0, "pobrano": 0, "razem": 0,
                "predkosc_bps": 0, "eta_s": None,
                "blad": "", "blad_en": "", "kod_bledu": "", "wynik": None,
            }
            stan_pocz = dict(self._instalacja)

        tempo = {"t": time.monotonic(), "b": 0, "v": 0.0}

        def _postep(dane: dict[str, Any]) -> None:
            etap = str(dane.get("etap") or "")
            pob = int(dane.get("pobrano") or 0)
            raz = int(dane.get("razem") or 0)
            teraz = time.monotonic()
            if "predkosc_bps" in dane and dane["predkosc_bps"] is not None:
                predkosc = max(0, int(dane["predkosc_bps"]))
            elif etap in ("uruchamianie", "podpinanie", "gotowe"):
                predkosc = 0
                tempo["v"] = 0.0
            else:
                dt = teraz - tempo["t"]
                if pob > tempo["b"] and dt >= 0.4:
                    chwilowa = (pob - tempo["b"]) / dt
                    tempo["v"] = chwilowa if tempo["v"] <= 0 else (0.35 * chwilowa + 0.65 * tempo["v"])
                    tempo["t"] = teraz
                    tempo["b"] = pob
                predkosc = int(round(tempo["v"])) if tempo["v"] > 0 else 0
            if "eta_s" in dane:
                eta_s = dane["eta_s"]
            elif predkosc > 1000 and raz > pob and etap not in ("uruchamianie", "podpinanie", "gotowe"):
                eta_s = max(1, int(round((raz - pob) / predkosc)))
            else:
                eta_s = None
            with self._inst_zamek:
                self._instalacja.update({
                    "trwa": True, "etap": etap,
                    "opis": dane.get("opis", ""), "opis_en": dane.get("opis_en", ""),
                    "procent": int(dane.get("procent") or 0),
                    "pobrano": pob, "razem": raz,
                    "predkosc_bps": predkosc, "eta_s": eta_s,
                })

        def _praca() -> None:
            try:
                if hf_czysty:
                    wynik = mod.zainstaluj(u, app, hf=hf_czysty, kwantyzacja=kwant_czysty,
                                           domyslny=domyslny, pasek=False, postep=_postep)
                else:
                    wynik = mod.zainstaluj(u, app, model_id=model_id, domyslny=domyslny,
                                           pasek=False, postep=_postep)
                with self._zamek:
                    self._wynik = None
                if po_sukcesie is not None:
                    try:
                        po_sukcesie(wynik)
                    except Exception:
                        pass
                with self._inst_zamek:
                    self._plan_cache = None
                    self._instalacja.update({
                        "trwa": False, "etap": "gotowe", "procent": 100,
                        "predkosc_bps": 0, "eta_s": None,
                        "opis": f"Gotowe: {wynik.get('model', 'model lokalny')} działa.",
                        "opis_en": f"Ready: {wynik.get('model', 'local model')} is running.",
                        "blad": "", "blad_en": "", "kod_bledu": "", "wynik": wynik,
                    })
            except Exception as e:
                kod = getattr(e, "kod", "blad_instalacji")
                pl = getattr(e, "komunikat", str(e))
                en = getattr(e, "komunikat_en", pl)
                with self._inst_zamek:
                    self._instalacja.update({
                        "trwa": False, "etap": "blad", "predkosc_bps": 0, "eta_s": None,
                        "blad": pl, "blad_en": en, "kod_bledu": kod,
                    })

        threading.Thread(target=_praca, name="jarvo-lokalny-instalator", daemon=True).start()
        return stan_pocz
