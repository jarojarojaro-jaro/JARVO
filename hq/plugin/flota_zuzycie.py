"""Kto naprawdę zajmuje komputer: procesor i pamięć z grup systemowych (cgroup v2) i drzewa procesów, przypisane do
agenta i zadania (docs/HQ.md „Kto, co, czym”).

Prawdą jest licznik grupy (`cpu.stat`): obejmuje też procesy, które skończyły się między pomiarami. Procesy grupy
dzielą go między siebie, a reszta należy do właściciela grupy, więc suma zgadza się z systemem. Właściciela procesu
daje kolejno: zgłoszona praca w tle, grupa zadania, plik sesji podagenta omp (`PI_SESSION_FILE`), rodzic, zadanie
i sesja Hermesa, profil. Z otoczenia procesu brane są tylko te cztery nazwy, reszta przepada w tej samej funkcji.

Tylko Linux z cgroup v2; gdzie indziej `Pomiar.nowy()` zwraca None, a oś pokazuje prace bez zużycia.
Czysty Python; testy: tests/test_flota_zuzycie.py.
"""

from __future__ import annotations

import math
import os
import re
import shlex
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

WYGLADZANIE_S = 15.0        # tyle pamięci ma średnia: jeden skok nie robi z wolnego komputera zajętego
PAMIEC_CO = 3               # pamięć procesów co tyle pomiarów, procesor w każdym
POLECENIE_MAKS = 120
PROCESOW_MAKS = 6
KROTKIE = "j:krotkie"       # praca krótsza niż przerwa między pomiarami: liczy się do sumy, ale nie wiadomo czyja
CGROUP = Path("/sys/fs/cgroup")
PROC = Path("/proc")
POWLOKI = frozenset(("bash", "sh", "dash", "zsh", "env", "nice", "timeout", "setsid", "python", "python3", "node", "bwrap"))
_KARTA = re.compile(r"hermes-worker-kanban-(t_[0-9a-f]+)-run-")
_OTOCZENIE = {b"PI_SESSION_FILE": "sesja_omp", b"HERMES_KANBAN_TASK": "karta", b"HERMES_SESSION_ID": "sesja",
              b"HERMES_HOME": "dom"}
_SSH_Z_WARTOSCIA = "BbcDEeFIiJLlmMOoPpQRSw"        # opcje ssh, które biorą wartość (autossh: M)
_KONKRETNY = ("w:", "s:", "karta:", "sesja:")


@dataclass
class Reguly:
    """Skąd wiadomo, czyj jest proces: katalogi transkryptów sesji omp, zgłoszone prace w tle, polecenia maszyn."""
    sesje: dict[str, str] = field(default_factory=dict)          # klucz rozmówcy omp → katalog transkryptów
    jednostki: dict[str, str] = field(default_factory=dict)      # jednostka systemd zgłoszonej pracy → właściciel
    korzenie: dict[int, str] = field(default_factory=dict)       # główny proces zgłoszonej pracy → właściciel
    zdalne: dict[str, tuple[str, ...]] = field(default_factory=dict)   # maszyna → napisy z jej poleceń


@dataclass
class Zuzycie:
    """Zużycie jednego właściciela: `cpu` w rdzeniach (1,0 = pełny rdzeń), pamięć w bajtach."""
    cpu: float = 0.0
    pamiec: int = 0
    zdalne: set[str] = field(default_factory=set)
    procesy: list[dict] = field(default_factory=list)            # {pid, polecenie, cpu, pamiec} od najcięższego


@dataclass
class Obraz:
    rdzenie: int = 1
    zajete: float = 0.0
    zabrane: float = 0.0             # rdzenie, których gospodarz maszyny wirtualnej teraz nie daje (`steal`)
    pamiec_razem: int = 0
    pamiec_zajeta: int = 0
    jarvo_czeka: float | None = None     # część ostatnich 10 s, w której żywy Jarvo czekał na procesor
    prace: dict[str, Zuzycie] = field(default_factory=dict)


def _sciezka(p: str) -> tuple[str, str]:
    """(ścieżka z `/`, postać do porównania): Windows ma `\\` i nie rozróżnia wielkości liter."""
    if re.match(r"[A-Za-z]:[\\/]|\\\\", p):
        p = p.replace("\\", "/")
        return p, p.lower()
    return p, p


def z_pliku_sesji(plik: str, sesje: dict[str, str]) -> str | None:
    """`<katalog>/<sesja>.jsonl` → `s:op`, `<katalog>/<sesja>/<Nazwa>…` → `s:op/Nazwa`."""
    plik, porownanie = _sciezka(plik)
    for klucz, katalog in sesje.items():
        katalog = _sciezka(katalog)[1].rstrip("/") + "/"
        if not porownanie.startswith(katalog):
            continue
        _sesja, jest, podagent = plik[len(katalog):].partition("/")
        return f"s:{klucz}/{podagent.split('/', 1)[0].removesuffix('.jsonl')}" if jest else f"s:{klucz}"
    return None


def skrot_polecenia(argi: list[str]) -> str:
    """Polecenie do pokazania: bez katalogów, powłoki i jej flag przed właściwym programem."""
    slowa = [s.rsplit("/", 1)[-1] if s.startswith("/") else s for a in argi for s in a.split()]
    slowa = [s for s in slowa if s]
    od = next((i for i, s in enumerate(slowa) if s not in POWLOKI and not s.startswith("-") and "=" not in s
               and not re.fullmatch(r"[\d.]+", s)), 0)
    return " ".join(slowa[od:])[:POLECENIE_MAKS]


def tunel_ssh(argi: list[str]) -> bool:
    """`ssh -N`, `-fN`, `-NT`, `-W`: samo połączenie. Flaga po nazwie hosta należy już do zdalnego polecenia."""
    if len(argi) >= 2 and argi[0].rsplit("/", 1)[-1] in ("bash", "sh", "dash", "zsh"):
        # ta sama linia w powłoce, która go uruchomiła (`sh -c "exec ssh -N …"`)
        try:
            argi = shlex.split(argi[-1])
        except ValueError:
            return False
    od = next((i for i, a in enumerate(argi) if a.rsplit("/", 1)[-1] in ("ssh", "autossh")), None)
    if od is None or any(a not in ("exec", "nohup", "setsid", "env") and "=" not in a for a in argi[:od]):
        return False
    reszta = iter(argi[od + 1:])
    for a in reszta:
        if not a.startswith("-") or a == "--":
            return False                         # host: dalej jest zdalne polecenie
        for i, flaga in enumerate(a[1:], 2):
            if flaga in "NW":
                return True
            if flaga in _SSH_Z_WARTOSCIA:
                if i == len(a):
                    next(reszta, None)           # wartość w następnym argumencie
                break
    return False


def _czytaj(plik) -> str | None:
    try:
        with open(plik, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return None


def _otoczenie(pid: int, proc: Path = PROC) -> dict[str, str]:
    try:
        surowe = (proc / str(pid) / "environ").read_bytes()
    except OSError:
        return {}
    out = {}
    for zmienna in surowe.split(b"\0"):
        nazwa, _, wartosc = zmienna.partition(b"=")
        if nazwa in _OTOCZENIE and wartosc.strip():
            out[_OTOCZENIE[nazwa]] = wartosc.decode("utf-8", "replace").strip()
    return out


def podagent_procesu(pid: int, sesje: dict[str, str]) -> str | None:
    """Podagent albo sesja omp, z której ruszył proces."""
    if not sys.platform.startswith("linux"):
        return None
    plik = _otoczenie(pid).get("sesja_omp")
    return z_pliku_sesji(plik, sesje) if plik else None


def stat_procesu(tekst: str) -> tuple[str, int, int, int, int] | None:
    """(nazwa, rodzic, własny czas, czas skończonych dzieci, start) z `/proc/<pid>/stat`, czasy w taktach."""
    try:
        nazwa, reszta = tekst[tekst.index("(") + 1:tekst.rindex(")")], tekst[tekst.rindex(")") + 2:].split()
        return nazwa, int(reszta[1]), int(reszta[11]) + int(reszta[12]), int(reszta[13]) + int(reszta[14]), int(reszta[19])
    except (ValueError, IndexError):
        return None


class _Proces:
    __slots__ = ("start", "rodzic", "nazwa", "kto", "wspolny", "pracownik", "grupa", "wlasne", "dzieci", "cpu",
                 "pamiec", "polecenie", "zdalna", "runda")

    def __init__(self, start: int):
        self.start, self.wlasne, self.dzieci, self.cpu, self.pamiec, self.runda = start, 0, 0, 0.0, 0, 0


class _Grupa:
    __slots__ = ("jednostka", "us", "runda", "kto")

    def __init__(self, sciezka: str, us: int, runda: int):
        self.jednostka = next((c for c in reversed(sciezka.split("/")) if c.endswith((".service", ".scope"))), "")
        self.us, self.runda, self.kto = us, runda, None


class Pomiar:
    """Kolejne pomiary jednego komputera; pierwszy tylko ustawia liczniki, zużycie jest od drugiego."""

    def __init__(self, korzen: Path, wlasna: str, rdzenie: int, *, cgroup: Path, proc: Path):
        self.korzen, self.wlasna, self.rdzenie = str(korzen), wlasna, rdzenie
        self.cgroup, self.proc = cgroup, proc
        self.takt = float(os.sysconf("SC_CLK_TCK") or 100)
        self.strona = int(os.sysconf("SC_PAGE_SIZE") or 4096)
        self.procesy: dict[int, _Proces] = {}
        self.grupy: dict[str, _Grupa] = {}
        self.zuzycie: dict[str, float] = {}
        self.zajete = self.zabrane = 0.0
        self.zegar = (0, 0, 0)
        self.korzen_us = 0
        self.kiedy: float | None = None
        self.ma_pomiar = False
        self.runda = 0
        self.reguly = Reguly()

    @classmethod
    def nowy(cls, *, cgroup: Path = CGROUP, proc: Path = PROC) -> "Pomiar | None":
        """None, gdy system nie daje liczników grup (macOS, Windows, stary Linux, zamknięty kontener)."""
        if not sys.platform.startswith("linux"):
            return None
        wlasna = next((x[3:] for x in (_czytaj(proc / "self" / "cgroup") or "").splitlines() if x.startswith("0::")), None)
        if wlasna is None:
            return None
        uzytkownika = cgroup / "user.slice" / f"user-{os.getuid()}.slice"
        korzen = uzytkownika if uzytkownika.is_dir() else cgroup
        rdzenie = sum(1 for x in (_czytaj(proc / "stat") or "").splitlines()[1:] if x.startswith("cpu"))
        p = cls(korzen, wlasna, rdzenie, cgroup=cgroup, proc=proc)
        return p if rdzenie and p._us(str(korzen)) is not None and p._us(str(cgroup)) is not None else None

    # ---- odczyty
    @staticmethod
    def _us(grupa: str) -> int | None:
        for linia in (_czytaj(f"{grupa}/cpu.stat") or "").splitlines():
            if linia.startswith("usage_usec "):
                return int(linia[11:])
        return None

    def _takty(self) -> tuple[int, int, int] | None:
        """Takty zajęte, zabrane przez gospodarza maszyny i wszystkie."""
        try:
            pola = [int(x) for x in (_czytaj(self.proc / "stat") or "").split("\n", 1)[0].split()[1:9]]
            razem, zabrane = sum(pola), pola[7] if len(pola) > 7 else 0
            return razem - pola[3] - pola[4] - zabrane, zabrane, razem
        except (ValueError, IndexError):
            return None

    def _pamiec(self) -> tuple[int, int]:
        d = {}
        for linia in (_czytaj(self.proc / "meminfo") or "").splitlines():
            nazwa, _, reszta = linia.partition(":")
            if nazwa in ("MemTotal", "MemAvailable"):
                d[nazwa] = int(reszta.split()[0]) * 1024
        razem = d.get("MemTotal", 0)
        return razem, max(0, razem - d["MemAvailable"]) if "MemAvailable" in d else 0

    @staticmethod
    def _cisnienie(grupa: str) -> float | None:
        m = re.match(r"some avg10=([\d.]+)", _czytaj(f"{grupa}/cpu.pressure") or "")
        return float(m[1]) / 100 if m else None

    # ---- grupy
    def _przejdz(self, sciezka: str, out: list[tuple[str, list[int], int]]) -> int:
        """Grupy z procesami: (grupa, procesy, zużycie od poprzedniego pomiaru). Skończona grupa zostawia swój czas
        w nadrzędnej, więc jej reszta wraca jako osobna pozycja na konto tej, która się skończyła."""
        us = self._us(sciezka)
        if us is None:
            return 0
        g = self.grupy.get(sciezka)
        if g is None:
            self.grupy[sciezka] = g = _Grupa(sciezka, us, self.runda)
            przyrost = us if self.runda > 1 else 0           # grupa nowa od poprzedniego pomiaru: cały czas jest z tego okna
        else:
            przyrost = max(0, us - g.us)
            g.us, g.runda = us, self.runda
        w_dzieciach = 0
        try:
            if os.stat(sciezka).st_nlink != 2:               # katalog bez podkatalogów ma dwa dowiązania
                with os.scandir(sciezka) as it:
                    podgrupy = [e.path for e in it if e.is_dir(follow_symlinks=False)]
                for p in podgrupy:
                    w_dzieciach += self._przejdz(p, out)
        except OSError:
            pass
        pidy = [int(x) for x in (_czytaj(f"{sciezka}/cgroup.procs") or "").split() if x.isdigit()]
        reszta = max(0, przyrost - w_dzieciach)
        czyja = sciezka
        if not pidy and reszta:
            # kilka skończonych naraz: nie wiadomo, która ile wzięła, więc żadna nie dostaje cudzego zużycia
            znikle = [k for k, x in self.grupy.items() if x.runda == self.runda - 1 and k.rpartition("/")[0] == sciezka]
            if len({self.grupy[k].kto or k for k in znikle}) == 1:
                czyja = znikle[0]
        if pidy or reszta:
            out.append((czyja, pidy, reszta))
        return przyrost

    def _kto_grupy(self, sciezka: str) -> str:
        """Właściciel tego, co w grupie zostaje bez procesu."""
        g = self.grupy[sciezka]
        if g.kto and g.runda != self.runda:
            return g.kto
        if sciezka.endswith(".slice"):
            return KROTKIE
        if g.jednostka in self.reguly.jednostki:
            return self.reguly.jednostki[g.jednostka]
        if m := _KARTA.match(g.jednostka):
            return f"karta:{m[1]}"
        for p in self.procesy.values():
            if p.grupa == sciezka and p.wspolny and p.kto.startswith("s:"):
                return p.kto
        if (self.wlasna != "/" and sciezka.endswith(self.wlasna)) or g.jednostka == "jarvo.service":
            return "silnik"
        return f"j:{g.jednostka or 'inne'}"

    # ---- procesy
    def _rozpoznaj(self, pid: int, rodzic: int, grupa: str, o: dict[str, str], argi: list[str]) -> str:
        if pid in self.reguly.korzenie:
            return self.reguly.korzenie[pid]
        # sam omp sesji: jego otoczenie jest otoczeniem usługi, a nie podagenta
        if "--session-dir" in argi[:-1]:
            katalog = argi[argi.index("--session-dir") + 1].rstrip("/")
            for klucz, k in self.reguly.sesje.items():
                if k.rstrip("/") == katalog:
                    return f"s:{klucz}"
        z_grupy = self._kto_grupy(grupa)
        if z_grupy.startswith(("w:", "karta:")):
            return z_grupy
        r = self.procesy.get(rodzic)
        z_rodzica = r.kto if r else ""
        if z_rodzica.startswith("w:"):
            return z_rodzica
        if "sesja_omp" in o and (k := z_pliku_sesji(o["sesja_omp"], self.reguly.sesje)):
            return k
        if z_rodzica.startswith(_KONKRETNY):
            return z_rodzica
        if z_grupy.startswith("j:") and not z_grupy.startswith("j:hermes-worker-"):
            return z_grupy
        if "karta" in o:
            return f"karta:{o['karta']}"
        if "sesja" in o:
            return f"sesja:{o['sesja']}"
        if "/profiles/" in o.get("dom", ""):
            return "profil:" + o["dom"].rsplit("/profiles/", 1)[1].strip("/")
        # rodzic spoza grupy (systemd użytkownika) nic nie mówi o właścicielu
        return r.kto if r and r.grupa == grupa else z_grupy

    def _poznaj(self, pid: int, nazwa: str, rodzic: int, start: int, grupa: str) -> None:
        """Nowy proces albo ten sam po `exec`: polecenie, otoczenie, właściciel. Rodzic musi być już rozpoznany."""
        o = _otoczenie(pid, self.proc)
        argi = [a for a in (_czytaj(self.proc / str(pid) / "cmdline") or "").split("\0") if a]
        kto = self._rozpoznaj(pid, rodzic, grupa, o, argi)
        r = self.procesy.get(rodzic)
        # pracownik Hermesa zna swoje zadanie dopiero w procesach, które sam uruchomi
        if ("karta" in o or "sesja" in o) and r and r.pracownik and kto.startswith(_KONKRETNY):
            r.kto = kto
        p = self.procesy.get(pid)
        if p is None or p.start != start:
            p = self.procesy[pid] = _Proces(start)
        elif p.kto.startswith(_KONKRETNY) and not kto.startswith(_KONKRETNY):
            kto = p.kto                          # rodzic już nie żyje: zostaje właściciel z czasu, gdy żył
        p.nazwa, p.rodzic, p.kto, p.grupa = nazwa, rodzic, kto, grupa
        # prowadzi wielu agentów naraz (omp, brama Hermesa): czas skończonych dzieci nie jest jego
        p.wspolny = bool({"--session-dir", "__omp_worker_daemon", "hermes_cli.main"} & set(argi))
        p.pracownik = "agent.managed_worker" in argi
        p.polecenie = skrot_polecenia(argi)
        # tunel i samo połączenie nie są pracą na tamtej maszynie
        tunel = tunel_ssh(argi) or "port-forward" in argi or any("w-tle-jednostka" in a for a in argi)
        p.zdalna = None if tunel else next((m for m, wzory in self.reguly.zdalne.items()
                                            if any(w and w in a for w in wzory for a in argi)), None)

    # ---- pomiar
    def zmierz(self, reguly: Reguly) -> Obraz | None:
        self.runda += 1
        if reguly != self.reguly:                # nowo zgłoszona praca zmienia właściciela działających procesów
            self.reguly = reguly
            for p in self.procesy.values():
                p.nazwa = ""
        teraz = time.monotonic()
        takty, korzen_us = self._takty(), self._us(str(self.cgroup))
        if takty is None or korzen_us is None or self._us(self.korzen) is None:
            return None
        grupy: list[tuple[str, list[int], int]] = []
        uzytkownik_us = self._przejdz(self.korzen, grupy)

        stany = []
        for grupa, pidy, _us in grupy:
            for pid in pidy:
                s = stat_procesu(_czytaj(f"{self.proc}/{pid}/stat") or "")
                if s:
                    stany.append((s[4], pid, grupa, s))
        stany.sort(key=lambda x: x[:2])          # rodzic przed dzieckiem: właściciel przechodzi w dół
        z_pamiecia = self.runda <= 2 or self.runda % PAMIEC_CO == 0
        przyrosty = []
        for start, pid, grupa, (nazwa, rodzic, wlasne, dzieci, _s) in stany:
            p = self.procesy.get(pid)
            nowy = p is None or p.start != start
            if nowy or p.nazwa != nazwa or p.grupa != grupa:
                self._poznaj(pid, nazwa, rodzic, start, grupa)
                p = self.procesy[pid]
            if z_pamiecia and (t := _czytaj(f"{self.proc}/{pid}/statm")):
                pola = t.split()
                p.pamiec = max(0, int(pola[1]) - int(pola[2])) * self.strona
            pierwszy = nowy and self.runda == 1
            przyrosty.append((p, pid, 0 if pierwszy else max(0, wlasne - p.wlasne),
                              0 if pierwszy else max(0, dzieci - p.dzieci)))
            p.wlasne, p.dzieci, p.rodzic, p.runda = wlasne, dzieci, rodzic, self.runda

        # skończone procesy: ich policzony już czas wchodzi do licznika dzieci rodzica
        skonczone: dict[int, tuple[int, list[str]]] = {}
        for pid in [k for k, p in self.procesy.items() if p.runda != self.runda]:
            p = self.procesy.pop(pid)
            czas, czyje = skonczone.get(p.rodzic, (0, []))
            skonczone[p.rodzic] = czas + p.wlasne + p.dzieci, [*czyje, p.kto]

        okno = teraz - self.kiedy if self.kiedy is not None else 0.0
        zegar0, korzen0, self.kiedy = self.zegar, self.korzen_us, teraz
        self.zegar, self.korzen_us = takty, korzen_us
        razem = takty[2] - zegar0[2]
        if okno <= 0.05 or razem <= 0:
            # Liczniki są nowym punktem odniesienia, nie dowodem, że maszyna jest wolna.
            self.ma_pomiar = False
            return None
        waga = 1.0 - math.exp(-okno / WYGLADZANIE_S) if self.ma_pomiar else 1.0
        self.ma_pomiar = True

        udzialy: dict[str, dict[str, float]] = {}
        for p, pid, dw, dd in przyrosty:
            p.cpu += (dw / self.takt / okno - p.cpu) * waga
            policzone, czyje = skonczone.get(pid, (0, []))
            czas = max(0, dd - policzone) / self.takt
            u = udzialy.setdefault(p.grupa, {})
            u[p.kto] = u.get(p.kto, 0.0) + dw / self.takt
            for kto in (czyje if p.wspolny and czyje else [p.kto]):
                u[kto] = u.get(kto, 0.0) + czas / (len(czyje) if p.wspolny and czyje else 1)
        chwilowe: dict[str, float] = {}
        for grupa, _pidy, us in grupy:
            kto_grupy = self._kto_grupy(grupa)
            self.grupy[grupa].kto = kto_grupy
            licznik, u = us / 1e6, udzialy.pop(grupa, {})
            suma = sum(u.values())
            skala = licznik / suma if suma > licznik else 1.0
            for kto, v in u.items():
                chwilowe[kto] = chwilowe.get(kto, 0.0) + v * skala / okno
            if licznik > suma:
                chwilowe[kto_grupy] = chwilowe.get(kto_grupy, 0.0) + (licznik - suma) / okno
        chwilowe["system"] = chwilowe.get("system", 0.0) + max(0, korzen_us - korzen0 - uzytkownik_us) / 1e6 / okno

        srednie = {kto: (v := self.zuzycie.get(kto, 0.0)) + (chwilowe.get(kto, 0.0) - v) * waga
                   for kto in self.zuzycie.keys() | chwilowe.keys()}
        self.zuzycie = {k: v for k, v in srednie.items() if v >= 0.001}
        self.zajete += (max(0, takty[0] - zegar0[0]) / razem * self.rdzenie - self.zajete) * waga
        self.zabrane += (max(0, takty[1] - zegar0[1]) / razem * self.rdzenie - self.zabrane) * waga
        self.grupy = {k: g for k, g in self.grupy.items() if g.runda == self.runda}
        return self._obraz()

    def _obraz(self) -> Obraz:
        razem, zajeta = self._pamiec()
        prace = {k: Zuzycie(cpu=v) for k, v in self.zuzycie.items()}
        for pid, p in self.procesy.items():
            z = prace.setdefault(p.kto, Zuzycie())
            z.pamiec += p.pamiec
            if p.zdalna:
                z.zdalne.add(p.zdalna)
            z.procesy.append({"pid": pid, "polecenie": p.polecenie, "cpu": p.cpu, "pamiec": p.pamiec})
        for z in prace.values():
            z.procesy.sort(key=lambda x: (-x["cpu"], -x["pamiec"]))
            del z.procesy[PROCESOW_MAKS:]
        jarvo = next((k for k, g in self.grupy.items() if g.jednostka == "jarvo.service"), None) \
            or next((k for k in self.grupy if self.wlasna != "/" and k.endswith(self.wlasna)), None)
        nazwane = sum(z.pamiec for z in prace.values())
        prace.setdefault("system", Zuzycie()).pamiec = max(0, zajeta - nazwane)
        return Obraz(rdzenie=self.rdzenie, zajete=self.zajete, zabrane=self.zabrane, pamiec_razem=razem,
                     pamiec_zajeta=zajeta, jarvo_czeka=self._cisnienie(jarvo) if jarvo else None, prace=prace)
