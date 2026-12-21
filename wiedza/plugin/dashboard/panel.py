"""API widoku Mózg: notatki, graf, wyszukiwanie, uwagi do notatek i pamięć agentów."""
from __future__ import annotations

import importlib.util
import re
import sys
from pathlib import Path
from typing import List, Optional

_HERE = Path(__file__).resolve().parent


def _lib():
    mod = sys.modules.get("jarvo_wiedza_lib")
    if mod is not None:
        return mod
    for kandydat in (_HERE / "wiedza.py", _HERE.parent / "wiedza.py", _HERE.parent.parent / "wiedza.py"):
        if kandydat.exists():
            spec = importlib.util.spec_from_file_location("jarvo_wiedza_lib", kandydat)
            mod = importlib.util.module_from_spec(spec)
            sys.modules["jarvo_wiedza_lib"] = mod
            spec.loader.exec_module(mod)
            return mod
    raise ImportError("jarvo-wiedza: brak wiedza.py")


def korzen_danych(hermes_home: str) -> Path:
    h = Path(hermes_home)
    return h.parent.parent if h.parent.name == "profiles" else h


class Panel:
    def __init__(self, skarbiec: str | Path, stan: str | Path, dane: str | Path | None = None):
        self.lib = _lib()
        self.sk = self.lib.Skarbiec(skarbiec, stan)
        self.dane = Path(dane) if dane else None

    # ---- pomocnicze
    def _ix(self):
        ix = self.lib.Indeks(self.sk)
        ix.odswiez()
        return ix

    def note(self, sciezka: str) -> dict:
        n = self.sk.wczytaj(sciezka)
        ix = self._ix()
        try:
            we = [dict(r) for r in ix.db.execute("SELECT l.z, p.tytul, l.auto FROM linki l JOIN pliki p ON p.sciezka = l.z WHERE l.do_ = ? AND l.rozwiazany = 1 ORDER BY l.auto, l.z", (n.sciezka,))]
            tytuly = {r["sciezka"]: r["tytul"] for r in ix.notatki()}
        finally:
            ix.zamknij()
        wy = []
        zbior, znane = self.sk.mapa()
        for cel, etykieta, auto in n.linki:
            r = self.sk.rozwiaz(cel, znane, zbior)
            wy.append({"cel": r or cel, "etykieta": etykieta, "istnieje": r is not None, "auto": auto, "tytul": tytuly.get(r or "", "")})
        zrodlo = str(n.fm.get("zrodlo") or "")
        zrodla = [{"tekst": z.strip(), "sciezka": z.strip() if self.sk.istnieje(z.strip()) else None} for z in zrodlo.split(";") if z.strip()]
        return {"sciezka": n.sciezka, "tytul": n.tytul, "streszczenie": n.streszczenie, "frontmatter": n.fm, "tresc": n.tresc,
                "slowa": n.slowa, "hub": n.hub, "folder": n.folder, "linki_wy": wy,
                "linki_we": [{"z": r["z"], "tytul": r["tytul"], "auto": bool(r["auto"])} for r in we],
                "zrodla": zrodla, "historia": self.historia(n.sciezka)}

    def historia(self, sciezka: str, n: int = 8) -> List[dict]:
        if not (self.sk.root / ".git").exists():
            return []
        r = self.sk.git("log", f"-{n}", "--format=%h%x09%ad%x09%s", "--date=short", "--", f"{sciezka}.md")
        if r is None or r.returncode != 0:
            return []
        out = []
        for linia in r.stdout.splitlines():
            czesci = linia.split("\t", 2)
            if len(czesci) == 3:
                out.append({"rev": czesci[0], "data": czesci[1], "opis": czesci[2]})
        return out

    def graph(self) -> dict:
        ix = self._ix()
        try:
            return ix.graf()
        finally:
            ix.zamknij()

    def search(self, q: str, folder: Optional[str] = None, limit: int = 12) -> List[dict]:
        ix = self._ix()
        try:
            return ix.szukaj(q[:300], limit=max(1, min(limit, 30)), folder=folder or None)
        finally:
            ix.zamknij()

    def add_remark(self, sciezka: str, uwaga: str) -> dict:
        n = self.sk.wczytaj(sciezka)
        uwaga = " ".join(str(uwaga or "").split())[:2000]
        if len(uwaga) < 5:
            raise ValueError("uwaga jest za krótka")
        typ = n.typ if n.typ in self.lib.TYPY - {"hub", "orzeczenia", "zrodlo"} else "fakt"
        rel = self.lib.zapisz_szkic(self.sk, typ, f"Poprawka: {n.tytul}"[:70], f"{uwaga}\n\nDotyczy notatki [[{n.sciezka}]].",
                                    f"człowiek, Mózg ({self.lib.dzis()})", "czlowiek", ["uwaga"], skad="Mózg")
        return {"szkic": rel}

    # ---- pamięć agentów (Mózg: edytor wpisów; docs/WIEDZA.md §2a): ten sam plik i format, który czyta Hermes
    def _profil_pamieci(self, profil: str = "") -> tuple[Path, str, Optional[dict]]:
        """(katalog profilu, agent, wpis z wiedza-agenci.json) dla pamięci agenta `profil` (puste = Jarvo). Tylko agent
        floty z ostatniego zasiewu (state/wiedza-agenci.json) z katalogiem w <dane>/profiles; inna nazwa = ValueError (400),
        brak katalogu = FileNotFoundError (404). Nazwa nigdy nie staje się ścieżką, zanim nie trafi w listę floty."""
        if self.dane is None:
            raise FileNotFoundError("brak katalogu danych (profil agenta nieznany)")
        agent = str(profil or "").strip() or self.lib.PROFIL_TOZSAMOSCI
        meta = None
        if agent != self.lib.PROFIL_TOZSAMOSCI:
            flota = self.lib.meta_agentow(self.sk.stan)
            if agent not in flota or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", agent):
                raise ValueError(f"`{agent[:64]}` nie jest agentem floty")
            meta = flota[agent]
        katalog = self.dane / "profiles" / agent
        if not katalog.is_dir():
            raise FileNotFoundError(f"profil `{agent}` nie jest zainstalowany")
        return katalog, agent, meta

    @staticmethod
    def _skaner():
        """Skaner zagrożeń Hermesa (tools/threat_patterns.first_threat_message, zakres strict jak przy zapisie memory):
        wpis, który Hermes przy wczytaniu i tak zablokowałby w prompcie, odrzucamy od razu. Bez Hermesa (testy) brak skanera."""
        try:
            from tools.threat_patterns import first_threat_message
        except Exception:
            return None
        return lambda tekst: first_threat_message(tekst, scope="strict")

    def pamiec(self, profil: str = "") -> dict:
        """GET /pamiec?profil=: {"memory": {...}, "user": {...}} (wiedza.stan_pamieci: wpisy, limit, uzyte, wersja, zmieniono,
        plik, notatka) agenta `profil` (puste = Jarvo)."""
        katalog, _agent, meta = self._profil_pamieci(profil)
        return {cel: self.lib.stan_pamieci(katalog, cel, meta) for cel in self.lib.PLIKI_PAMIECI}

    def zapisz_pamiec(self, cel: str, wpisy, wersja: str, profil: str = "") -> dict:
        """PUT /pamiec/{cel}?profil=: zapis listy wpisów (format i blokada Hermesa, wersja = sha256 z odczytu), potem lustro
        w skarbcu (notatka pamięci agenta i szkic nowych wpisów do kompilacji), indeks, a gdy skarbiec wolny: wpis w LOG
        i punkt zapisu. Błędy: wiedza.BladPamieci (409 zmieniona, 400 limit, pusty_wpis, zly_wpis, 503 zajeta). Agent
        widzi zmianę od następnej rozmowy (Hermes czyta pamięć na starcie sesji)."""
        katalog, agent, meta = self._profil_pamieci(profil)
        if cel not in self.lib.PLIKI_PAMIECI:
            raise FileNotFoundError(f"nieznana pamięć `{cel}` (memory albo user)")
        przed = self.lib.czytaj_pamiec(self.lib.plik_pamieci(katalog, cel))["wpisy"]
        self.lib.zapisz_pamiec(katalog, cel, wpisy, wersja, self._skaner(), meta)
        self.lib.synchronizuj_pamiec(self.sk, katalog, agent, str((meta or {}).get("marka") or ""))
        wynik = self.lib.stan_pamieci(katalog, cel, meta)
        kto = "Jarva" if agent == self.lib.PROFIL_TOZSAMOSCI else agent
        blok = self.lib.Blokada(self.sk.stan, 2.0)
        if blok.wez():
            try:
                self.sk.dopisz_log("pamiec", f"zmiana z Mózgu: {self.lib.PLIKI_PAMIECI[cel]} {kto}, wpisów {len(przed)} → "
                                             f"{len(wynik['wpisy'])} (lustro: {wynik['notatka']})")
                self.sk.punkt_zapisu(f"pamięć z Mózgu: {self.lib.PLIKI_PAMIECI[cel]} {kto}")
            finally:
                blok.zwolnij()
        ix = self.lib.Indeks(self.sk)
        try:
            ix.odswiez()
        finally:
            ix.zamknij()
        return wynik
