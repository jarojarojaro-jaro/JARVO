"""Teraz we flocie: kto pracuje, nad czym, na czym i ile naprawdę zajmuje (docs/HQ.md „Kto, co, czym”).

Jeden obraz z czterech źródeł: pomiar grup systemowych i drzewa procesów (flota_zuzycie.py), otwarte wpisy osi (rozmowy,
zadania, rutyny), listy podagentów i prac w tle sesji omp oraz stan pozostałych maszyn (flota_miejsce.py). Obraz leży
w `<dane>/jarvo/state/flota-teraz.json`: czytają go widok osi (`GET /flota/teraz`), `jarvo flota miejsce` i blok „Teraz
we flocie” przed turą agenta (wiedza/plugin/flota_teraz.py), więc wszyscy widzą to samo.

`Teraz.runda(zbieracz, teraz)` woła zbieracz osi (os_floty.Zbieracz.runda) co 5 s, a gdy nikt nie patrzy na oś, pomiar
jest co drugą rundę. Pozostałe maszyny mierzy polecenie z konfiguracji, przy otwartym widoku albo zajętym serwerze.
Czysty Python; testy: tests/test_flota_obraz.py.
"""

import importlib.util
import re
import subprocess
import sys
import threading
import time
from collections import Counter
from pathlib import Path
from typing import Any, Callable, Iterable

WIDOCZNE_CPU = 0.1              # praca bez wpisu na osi ma własny wiersz od tylu rdzeni albo takiej pamięci
WIDOCZNA_USLUGA = 0.4
WIDOCZNA_PAMIEC = 400 << 20
LICZY_CPU = 0.05                # praca poniżej tego na serwerze tylko czeka na inną maszynę
OGLADANY_S = 45.0
ZDALNE_CO_S = 170.0             # pomiar pozostałych maszyn kosztuje ponad sekundę procesora
PRZERWA_S = 120.0               # krótsza przerwa między poleceniami na maszynie to dalej ta sama praca na niej
ODCZYT_ZRODLA = ("same-origin", "none")
_PRACA = re.compile(r"p:(\d+):")


def _obok(nazwa: str):
    """Moduł wtyczki HQ z tego samego katalogu (`_load` w plugin_api.py), jeden na proces."""
    pelna = f"jarvo_hq_{nazwa}"
    if pelna not in sys.modules:
        spec = importlib.util.spec_from_file_location(pelna, Path(__file__).with_name(f"{nazwa}.py"))
        sys.modules[pelna] = mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
    return sys.modules[pelna]


def opis_uslugi(opis: str, jednostka: str) -> str:
    """Opis jednostki systemd bez dopisku w nawiasie; bez niego systemd podaje jej nazwę, a `systemd-run` polecenie."""
    opis = opis.split(" (", 1)[0].strip()
    return "" if not opis or opis == jednostka or opis.startswith(("/", "[")) else opis


def agent_sesji(sesja: str) -> str:
    """Agent z nazwy sesji Hermesa, którą założył panel (`jarvo_r_<agent>`, `jarvo_<wątek>_<agent>`); inna sesja jest Jarva."""
    m = re.match(r"jarvo_(?:r|wp?_[0-9a-f]+)_([a-z0-9][a-z0-9-]*?)(?:-lekki-|_|$)", sesja)
    return m[1] if m and m[1] != "nadzor" else "jarvo"


def _numer_pracy(p: dict) -> int | None:
    """Główny proces pracy w tle z identyfikatora listy (`p:<pid>:<znak>:<od>`); podagent go nie ma."""
    m = _PRACA.match(str(p.get("id") or ""))
    return int(m[1]) if m else None


def _kto_z_listy(klucz: str, p: dict) -> str:
    nr = _numer_pracy(p)
    return f"w:{klucz}/{nr}" if nr is not None else f"s:{klucz}/{p.get('nazwa') or ''}"


def _pracuje(p: dict) -> bool:
    return p.get("stan") == "pracuje"


def _urzadzenia(zasoby) -> list[str]:
    return [z for z in zasoby if isinstance(z, str) and (z.startswith("telefon:") or z in ("komputer", "pulpit"))]


class Teraz:
    def __init__(self, jarvo_dir: Path | str, *, profile: Path | str, model_profilu: Callable[[str], str] | None = None,
                 utajnij: Callable[[str], str] = str, log: Callable[[str], None] | None = None,
                 zegar: Callable[[], float] = time.time):
        self.m, self.z = _obok("flota_miejsce"), _obok("flota_zuzycie")
        self.stan, self.konfig = Path(jarvo_dir) / "state", Path(jarvo_dir) / "konfig"
        self.plik = self.stan / self.m.PLIK_OBRAZU
        self.profile, self._model_profilu = Path(profile), model_profilu
        self.utajnij, self.log, self.zegar = utajnij, log or (lambda _m: None), zegar
        self.pomiar = self.z.Pomiar.nowy()
        self._w_tle: dict[str, tuple[str, str]] = {}      # praca → (jednostka systemd, podagent, który ją puścił)
        self._modele: dict[str, tuple[int | None, str]] = {}
        self._uslugi: dict[str, str] = {}
        self._start = zegar()
        self._ogladany = float("-inf")
        self._odpoczynek = False
        self._zdalne = threading.Lock()
        # po starcie panelu praca na maszynie trwa dalej, a nie zaczyna się od nowa
        d = self.m.czytaj(self.plik)
        at = self.m.liczba(d.get("at"))
        od = d.get("zajete_od") if isinstance(d.get("zajete_od"), dict) else {}
        self._zajete = {z: (float(x), at) for z, x in od.items() if self.m.liczba(x, None) is not None}

    def ktos_patrzy(self) -> None:
        self._ogladany = self.zegar()

    def _patrzy(self) -> bool:
        return self.zegar() - self._ogladany < OGLADANY_S

    # ---- runda
    def runda(self, zb, teraz: float) -> list[dict]:
        """Runda osi z obrazem: listy i pomiar najpierw (z nich są wpisy podagentów), potem wpisy i zapis obrazu.
        Błąd obrazu nie zatrzymuje osi."""
        self._odpoczynek = not self._odpoczynek and not self._patrzy() and teraz - self._start > 30
        if self._odpoczynek:
            return zb.zbierz(teraz)
        konf, obraz, listy = None, None, {}
        try:
            wpisy = zb._wpisy_omp()
        except Exception as exc:
            self.log(f"jarvo-hq: obraz floty, sesje: {type(exc).__name__}")
            return zb.zbierz(teraz)
        if zb.zrodlo_prac is not None:
            for klucz in wpisy:
                try:
                    lista = zb.zrodlo_prac(klucz)
                    if lista is not None:
                        if not isinstance(lista, list) or any(
                                not isinstance(p, dict) or any(p.get(k) is not None and self.m.liczba(p[k], None) is None
                                                               for k in ("od", "koniec")) for p in lista):
                            raise ValueError("niepoprawna lista prac")
                        listy[klucz] = [dict(p) for p in lista]
                except Exception as exc:
                    self.log(f"jarvo-hq: obraz floty, lista {klucz}: {type(exc).__name__}")
        zb.prace = listy
        try:
            konf = self.m.Konfiguracja.wczytaj(self.konfig)
            obraz = self.zmierz(konf, wpisy, listy)
        except Exception as exc:
            self.log(f"jarvo-hq: obraz floty, pomiar: {type(exc).__name__}")
        zmiany = zb.zbierz(teraz)
        if konf is None:
            return zmiany
        try:
            d = self.zloz(konf, wpisy, listy, zb, obraz, teraz)
            self.m.zapisz(self.plik, d)
            self._zmierz_zdalne(konf, d["maszyny"])
        except Exception as exc:
            self.log(f"jarvo-hq: obraz floty: {type(exc).__name__}")
        return zmiany

    def _zmierz_zdalne(self, konf, maszyny: list[dict]) -> None:
        """Obciążenie pozostałych maszyn w tle: gdy ktoś patrzy na oś albo gdy serwer jest zajęty, bo wtedy agent przed
        turą dostaje listę wolnych maszyn."""
        if not konf.pomiar:
            return
        czeka = any(m["id"] != self.m.SERWER and m.get("kto") and m["stan"] == "nieznana" for m in maszyny)
        if not (czeka or self._patrzy() or any(m["id"] == self.m.SERWER and m["stan"] != "wolna" for m in maszyny)):
            return
        if not self._zdalne.acquire(blocking=False):
            return

        def mierz() -> None:
            try:
                self.m.odswiez_zdalne(self.stan, konf, self.m.ZDALNE_CO_S if czeka else ZDALNE_CO_S, zegar=self.zegar)
            except Exception as exc:
                self.log(f"jarvo-hq: pomiar maszyn: {type(exc).__name__}")
            finally:
                self._zdalne.release()
        threading.Thread(target=mierz, name="jarvo-pomiar-maszyn", daemon=True).start()

    # ---- pomiar
    def zmierz(self, konf, wpisy: dict, listy: dict[str, list[dict]]):
        """Pomiar tego komputera; do prac z list dokłada maszyny (idą też na oś jako zasoby wpisu)."""
        sesje = {k: str(w.sesje) for k, w in wpisy.items() if w.sesje is not None}
        reguly = self.z.Reguly(sesje=sesje, zdalne=konf.zdalne())
        zywe = set()
        for klucz, lista in listy.items():
            for p in lista:
                nr = _numer_pracy(p)
                if nr is None or not _pracuje(p):
                    continue
                kto = _kto_z_listy(klucz, p)
                if kto not in self._w_tle:
                    self._w_tle[kto] = self._zgloszenie(wpisy[klucz], nr, sesje)
                jednostka, puscil = self._w_tle[kto]
                if puscil:
                    p["rodzic"] = puscil
                if jednostka:
                    reguly.jednostki[jednostka] = kto
                else:
                    reguly.korzenie[nr] = kto
                zywe.add(kto)
        self._w_tle = {k: v for k, v in self._w_tle.items() if k in zywe}
        obraz = self.pomiar.zmierz(reguly) if self.pomiar is not None else None
        if obraz:
            for klucz, lista in listy.items():
                zdalne = {}
                for p in filter(_pracuje, lista):
                    kto = _kto_z_listy(klucz, p)
                    z = obraz.prace.get(kto)
                    if z and z.zdalne:
                        zdalne[kto] = p if kto not in zdalne else None
                for kto, p in zdalne.items():
                    if p is not None:
                        zasoby = obraz.prace[kto].zdalne
                        if p.get("zasoby"):
                            zasoby = zasoby.union(z for z in p["zasoby"] if isinstance(z, str))
                        p["zasoby"] = sorted(zasoby)
        return obraz

    def _zgloszenie(self, w, nr: int, sesje: dict[str, str]) -> tuple[str, str]:
        """(jednostka systemd, podagent, który puścił pracę) z rejestru `<skrzynka>/w-tle`."""
        for plik in (w.skrzynka / "w-tle").glob("*.json"):
            d = self.m.czytaj(plik)
            if d.get("praca", d.get("pid")) != nr:
                continue
            kto = self.z.podagent_procesu(d["pid"], sesje) if type(d.get("pid")) is int else None
            return str(d.get("jednostka") or ""), kto if kto and "/" in kto else ""
        return "", ""

    # ---- nazwy i modele
    def model_agenta(self, agent: str) -> str:
        """Model z ustawień agenta Hermesa (`config.yaml` profilu), czytany po zmianie pliku."""
        if self._model_profilu is None:
            return ""
        try:
            syg = (self.profile / agent / "config.yaml").stat().st_mtime_ns
        except OSError:
            syg = None
        if self._modele.get(agent, (0, ""))[0] != syg:
            self._modele[agent] = syg, self._model_profilu(agent) if syg is not None else ""
        return self._modele[agent][1]

    def _nazwa_uslugi(self, jednostka: str, wpisy: dict) -> str:
        """Nazwa usługi dla właściciela: rozmówca jej sesji albo opis jednostki; bez opisu nazwa jednostki."""
        krotka = re.sub(r"\.(service|scope)$", "", jednostka)
        sesja = krotka.removeprefix("jarvo-sesja@")
        if sesja != krotka and sesja in wpisy:
            return wpisy[sesja].nazwa
        if jednostka not in self._uslugi:
            try:
                r = subprocess.run(["systemctl", "--user", "show", "-p", "Description", "--value", "--", jednostka],
                                   capture_output=True, text=True, timeout=5)
                if r.returncode:
                    return krotka
                opis = opis_uslugi(r.stdout.strip(), jednostka)
            except (OSError, UnicodeError, subprocess.TimeoutExpired):
                return krotka
            if len(self._uslugi) > 200:
                self._uslugi.clear()
            self._uslugi[jednostka] = self.utajnij(opis) if opis else krotka
        return self._uslugi[jednostka]

    # ---- obraz
    def zloz(self, konf, wpisy: dict, listy: dict[str, list[dict]], zb, obraz, teraz: float) -> dict:
        zuzycie = dict(obraz.prace) if obraz is not None else {}
        prace = self._z_osi(wpisy, zb, teraz) + self._z_list(listy, zb, zuzycie)
        rezerwacje = self.m.rezerwacje(self.stan, teraz)
        for p in prace:                                 # pod kluczem rozmowy może być kilka sesji
            klucze = (p["id"], *p.get("klucze", ()))
            z = self._razem(zuzycie.pop(k, None) for k in klucze)
            r = next((r for r in rezerwacje if r.get("kto") in klucze and self.m.liczba(r.get("do"), None)), None)
            if r:
                p["do"] = r["do"]
            self._wpisz(p, z)
        prace += self._reszta(zuzycie, wpisy, zb, obraz is not None)

        maszyny = []
        if obraz is not None:
            maszyny.append({**self.m.serwer_json(obraz, konf.limit), "kto": self._kto_na(prace, self.m.SERWER)})
        maszyny += [{"id": m.id, "nazwa": m.nazwa, "rdzenie": m.rdzenie, "ciezka": m.ciezka, "kto": self._kto_na(prace, m.id)}
                    for m in konf.maszyny]
        d = {"at": teraz, "maszyny": maszyny, "prace": prace, "zajete_od": self.zajete_od(prace, teraz)}
        self.m.doloz_zdalne(self.stan, konf, d, teraz)
        for m in maszyny:
            if m["id"] != self.m.SERWER and any(r.get("maszyna") == m["id"] for r in rezerwacje):
                m["zarezerwowana"] = True
        return d

    def _z_osi(self, wpisy: dict, zb, teraz: float) -> list[dict]:
        """Rozmowy, zadania i rutyny z osi; dopisek do trwającej tury to ta sama praca."""
        prace: list[dict] = []
        otwarte = [w for w in zb.otwarte() if w["rodzaj"] not in ("podagent", "praca")]
        wg = {w["id"]: w for w in otwarte}
        for w in otwarte:
            klucz, agent = w["klucz"] or "", w["agent"]
            sesja = wpisy.get(agent) if w["omp"] else None
            rodzic = wg.get(w["rodzic"]) if w["id"].startswith("p:") else None
            glowna = None
            if rodzic and rodzic["agent"] == agent and rodzic["omp"] == w["omp"]:
                glowna = next((p for p in prace if p["zadanie"] == w["rodzic"]), None)
            if glowna is not None:
                if w["wlasciciela"]:                    # praca idzie dalej z tym, co właściciel dopisał ostatnio
                    glowna.update(opis=w["opis"], wlasciciel=not w["omp"])
                if klucz and klucz != glowna["id"] and klucz not in glowna["klucze"]:
                    glowna["klucze"].append(klucz)
                for zasob in _urzadzenia(w["zasoby"]):
                    if zasob not in glowna["gdzie"]:
                        glowna["gdzie"].append(zasob)
                continue
            id_ = f"s:{agent}" if sesja else w["id"] if not klucz or klucz.startswith("rutyna:") else klucz
            if any(p["id"] == id_ for p in prace):
                continue
            p = {"id": id_, "agent": agent, "zadanie": w["id"], "watek_id": w["watek_id"],
                 "rodzaj": {"karta": "karta", "rutyna": "rutyna"}.get(w["rodzaj"], "rozmowa"),
                 "nazwa": sesja.nazwa if sesja else agent, "opis": w["opis"], "od": w["start_at"],
                 "model": self._model_sesji(zb, sesja) if sesja else zb.model_pracy(w) or self.model_agenta(agent),
                 "stan": "pytanie" if w["stan"] == "pytanie" else "pracuje", "zlecil": w["zlecil"], "klucze": [],
                 # sesja omp pracuje cały dzień: jej prace w tle nie blokują reszcie zapasu serwera
                 "wlasciciel": w["wlasciciela"] and not w["omp"],
                 "gdzie": _urzadzenia(w["zasoby"])}
            if w["rodzaj"] == "rutyna" and (ile := zb.zwykle_trwa(w["tytul"])):
                p["do"] = (w["start_at"] or teraz) + ile
            prace.append(p)
        return prace

    def _z_list(self, listy: dict[str, list[dict]], zb, zuzycie: dict) -> list[dict]:
        """Podagenci i prace w tle sesji omp. Liczniki rozróżniają nazwy, nie równoległe biegi tej samej nazwy."""
        prace = []
        for klucz, lista in listy.items():
            ile_biegow = Counter(_kto_z_listy(klucz, p) for p in filter(_pracuje, lista))
            widziane = set()
            for p in filter(_pracuje, lista):
                w_tle = _numer_pracy(p) is not None
                nazwa, opis = str(p.get("nazwa") or ""), str(p.get("opis") or "")
                n = {"id": _kto_z_listy(klucz, p), "agent": klucz, "rodzaj": "praca" if w_tle else "podagent",
                     "nazwa": nazwa, "opis": opis, "model": str(p.get("model") or ""), "poziom": str(p.get("poziom") or ""),
                     "od": p.get("od"), "stan": "pracuje", "wlasciciel": False, "gdzie": _urzadzenia(p.get("zasoby") or ()),
                     "rodzic": p.get("rodzic") or f"s:{klucz}",
                     **{k: p[k] for k in ("faza", "narzedzie", "krok_at", "powtarza", "teraz") if p.get(k)}}
                kto = n["id"]
                if ile_biegow[kto] > 1:
                    if kto in zuzycie and kto not in widziane:
                        prace.append({"id": kto, "agent": klucz, "rodzaj": n["rodzaj"], "stan": "wspolne",
                                      "nazwa": f"{nazwa} ×{ile_biegow[kto]}", "rodzic": n["rodzic"], "opis": "",
                                      "model": "", "wlasciciel": False, "gdzie": []})
                        widziane.add(kto)
                    ident = f"{kto}/{p.get('od')}"
                    if ident in widziane:
                        ident += f":{len(prace)}"
                    n["id"] = ident
                    widziane.add(ident)
                tytul = _obok("os_floty").tytul_pracy(nazwa, opis)
                if w_tle and self.m.liczba(p.get("od"), None) and (ile := zb.zwykle_trwa(tytul)):
                    n["do"] = p["od"] + ile
                prace.append(n)
        return prace

    def _reszta(self, zuzycie: dict, wpisy: dict, zb, zmierzone: bool) -> list[dict]:
        """Praca bez wpisu, która naprawdę coś zajmuje, i tło serwera (`silnik`, `uslugi`, `system`)."""
        prace, tlo = [], {"silnik": self.z.Zuzycie(), "uslugi": self.z.Zuzycie()}
        for kto, z in sorted(zuzycie.items()):
            if kto == "system":
                continue
            przedrostek, _, reszta = kto.partition(":")
            # Po wyjściu ostatniego procesu zostaje średnia CPU, ale nie ma już wykonawcy ani zajętego urządzenia.
            if not z.procesy and kto != "silnik":
                tlo.setdefault("zakonczone", self.z.Zuzycie()).cpu += z.cpu
                continue
            usluga = przedrostek == "j"
            widac = z.cpu >= WIDOCZNA_USLUGA if usluga else z.cpu >= WIDOCZNE_CPU or z.pamiec >= WIDOCZNA_PAMIEC
            if kto == "silnik" or kto == self.z.KROTKIE or not widac:
                cel = "uslugi" if usluga and kto != self.z.KROTKIE else "silnik"
                tlo[cel] = self._razem((tlo[cel], z))
                continue
            p: dict[str, Any] = {"id": kto, "rodzaj": "rozmowa", "opis": "", "stan": "po_pracy", "model": "",
                                 "wlasciciel": False, "gdzie": []}
            if usluga:
                p.update(rodzaj="usluga", agent="", nazwa=self._nazwa_uslugi(reszta, wpisy))
            elif przedrostek == "w":
                agent, _, pid = reszta.partition("/")
                p.update(rodzaj="praca", agent=agent, nazwa=f"PID {pid}", rodzic=f"s:{agent}")
            elif przedrostek == "karta":
                karta = zb._stary(f"k:{reszta}")
                agent = karta["agent"] if karta else ""
                p.update(rodzaj="karta", agent=agent, nazwa=agent or reszta)
            elif przedrostek == "s":
                agent, _, podagent = reszta.partition("/")
                sesja = wpisy.get(agent)
                if podagent:
                    p.update(rodzaj="podagent", agent=agent, nazwa=podagent, rodzic=f"s:{agent}")
                else:
                    p.update(agent=agent, nazwa=sesja.nazwa if sesja else agent,
                             model=self._model_sesji(zb, sesja) if sesja else "")
            else:
                agent = reszta if przedrostek == "profil" else agent_sesji(reszta) if przedrostek == "sesja" else "jarvo"
                # agent bez tury: model, na którym pójdzie następna
                sesja_id = reszta if przedrostek == "sesja" else ""
                p.update(agent=agent, nazwa=agent, model=zb.model_rozmowcy(agent, sesja_id) or self.model_agenta(agent))
            self._wpisz(p, z)
            prace.append(p)
        if zmierzone:
            for id_, z in (*tlo.items(), ("system", zuzycie.get("system") or self.z.Zuzycie())):
                p = {"id": id_, "rodzaj": "system" if id_ == "system" else "tlo", "nazwa": id_}
                self._wpisz(p, z)
                prace.append(p)
        return prace

    @staticmethod
    def _model_sesji(zb, w) -> str:
        """Model sesji omp jak pod jej rozmową (komendy.py `licznik`): wybór z panelu, bez niego z licznika sesji."""
        return zb.omp.model_skrzynki(w) or str(zb.omp.licznik(w).get("model") or "")

    def _razem(self, zuzycia: Iterable):
        suma = self.z.Zuzycie()
        for z in filter(None, zuzycia):
            suma.cpu += z.cpu
            suma.pamiec += z.pamiec
            suma.zdalne |= z.zdalne
            suma.procesy = sorted([*suma.procesy, *z.procesy], key=lambda x: -x["cpu"])[:self.z.PROCESOW_MAKS]
        return suma

    def _wpisz(self, p: dict, z) -> None:
        p["cpu"], p["pamiec"] = round(z.cpu, 2), z.pamiec
        p["procesy"] = [{"polecenie": self.utajnij(x["polecenie"]), "cpu": round(x["cpu"], 2), "pamiec": x["pamiec"]}
                        for x in z.procesy if x["cpu"] >= 0.01 or x["pamiec"] >= 50 << 20]
        if "gdzie" in p:
            gdzie = [*sorted(z.zdalne), *p["gdzie"]]
            p["gdzie"] = [self.m.SERWER, *gdzie] if z.cpu >= LICZY_CPU or not gdzie else gdzie

    def _kto_na(self, prace: list[dict], maszyna: str) -> list[str]:
        """Prace na maszynie od najcięższej; na serwerze tylko te, które naprawdę liczą."""
        na = [p for p in prace if maszyna in p.get("gdzie", ()) and (maszyna != self.m.SERWER or p["cpu"] >= WIDOCZNE_CPU)]
        return [p["id"] for p in sorted(na, key=lambda p: -p["cpu"])[:6]]

    def zajete_od(self, prace: list[dict], teraz: float) -> dict[str, float]:
        """Od kiedy ktoś pracuje na każdej maszynie i urządzeniu poza serwerem, na których teraz widać pracę. Przerwa
        między poleceniami zostaje w pamięci, ale nie w obrazie: obciążenie spoza floty nie dostaje początku
        skończonej pracy."""
        self._zajete = {z: x for z, x in self._zajete.items() if teraz - x[1] < PRZERWA_S}
        for z in {z for p in prace for z in p.get("gdzie", ()) if z != self.m.SERWER}:
            self._zajete[z] = (self._zajete.get(z, (teraz,))[0], teraz)
        return {z: od for z, (od, widac) in self._zajete.items() if widac == teraz}


# ----------------------------------------------------------------------------------------------- trasa

def dolacz(router, *, obraz: Teraz, log: Callable[[str], None] | None = None) -> None:
    """`GET /flota/teraz` → {at, teraz (zegar serwera), maszyny, prace, zajete_od}; bez obrazu (panel dopiero wstał) `at: null`. Tylko z karty
    panelu, jak pozostałe odczyty osi."""
    import asyncio

    from fastapi import Request
    from fastapi.responses import JSONResponse

    log = log or (lambda _m: None)

    @router.get("/flota/teraz")
    async def flota_teraz(request: Request):
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in ODCZYT_ZRODLA:
            log(f"jarvo-hq: odczyt odrzucony GET {request.url.path} (sec-fetch-site={skad[:20]})")
            return JSONResponse({"blad": {"kod": "csrf",
                                          "komunikat": "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                                          "komunikat_en": "Read refused: the request did not come from the Jarvo dashboard."}},
                                status_code=403)
        obraz.ktos_patrzy()
        d = await asyncio.to_thread(obraz.m.czytaj, obraz.plik) or {"at": None, "maszyny": [], "prace": []}
        return {**d, "teraz": obraz.zegar()}
