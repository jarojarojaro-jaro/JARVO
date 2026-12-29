"""API widoku Mózg: notatki, graf, wyszukiwanie, uwagi do notatek i pamięć agentów."""
from __future__ import annotations

import gzip
import hashlib
import importlib
import importlib.util
import json
import re
import sqlite3
import subprocess
import sys
import threading
from pathlib import Path
from typing import Callable, List, NamedTuple, Optional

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


def _tematy():
    """tematy.py wtyczki (katalog wyżej w repo i w buildzie): ten sam odczyt głównych tematów co u agenta."""
    mod = sys.modules.get("jarvo_tematy")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_tematy", _HERE.parent / "tematy.py")
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_tematy"] = mod
        spec.loader.exec_module(mod)
    return mod


# główny temat: `tematy/<nazwa>` albo `brands/<marka>/tematy/<nazwa>`; huby, pliki robocze i podkatalogi to nie tematy
TEMAT_RE = re.compile(r"(?:brands/([^/]+)/)?tematy/[^_./][^/]*")
NIEAKTUALNY_TEMAT = ("nieaktualne", "przestarzala", "wycofana", "sprzeczna", "do-sprawdzenia")
_DATA_WPISU_RE = re.compile(r"^- (?:\[\[[^|\]]*\|)?(\d{4}-\d\d-\d\d(?: \d\d:\d\d(?::\d\d)?)?)")
_ZRODLA_WPISU_RE = re.compile(r"\s*\((?:\[\[[^\]]*\]\](?:,\s*)?)+\)\s*$")
_MAX_ZDANIA = 240
SKANERY = ("approval.threat_patterns", "tools.threat_patterns")     # Hermes 1.0 i starszy
SKANER_PL = "Kontrola bezpieczeństwa wpisów nie odpowiada, więc nic nie zostało zapisane. Spróbuj jeszcze raz za chwilę."
SKANER_EN = "The entry safety check is not responding, so nothing was saved. Try again in a moment."


class Graf(NamedTuple):
    """Gotowa odpowiedź `/graph`."""
    etag: str
    dane: bytes
    gzip: bytes


def korzen_danych(hermes_home: str) -> Path:
    h = Path(hermes_home)
    return h.parent.parent if h.parent.name == "profiles" else h


class Panel:
    def __init__(self, skarbiec: str | Path, stan: str | Path, dane: str | Path | None = None):
        self.lib = _lib()
        self.sk = self.lib.Skarbiec(skarbiec, stan)
        self.dane = Path(dane) if dane else None
        self._graf: Optional[tuple[tuple, Graf]] = None
        self._zamek_grafu = threading.Lock()

    # ---- pomocnicze
    def _ix(self):
        ix = self.lib.Indeks(self.sk)
        ix.odswiez()
        return ix

    def note(self, sciezka: str) -> dict:
        n = self.sk.wczytaj(sciezka)
        czeka = False
        widok = {}
        cel = n.fm.get("pamiec")
        profil = None
        if n.typ == "tozsamosc" and n.fm.get("edycja") == "pamiec" and cel in ("memory", "user"):
            # Archiwum pozostaje migawką nawet po ponownej instalacji agenta o tej samej nazwie.
            if not n.sciezka.startswith(self.lib.ARCHIWUM + "/") and n.fm.get("status") != "wycofana":
                profil = self._profil_pamieci(n.fm.get("profil", ""), do_odczytu=True)
            if profil is None:
                widok["tylko_odczyt"] = True
        if profil is not None:
            katalog, agent, meta = profil
            if self.lib.notatka_pamieci(agent, cel, meta)[0] != n.sciezka:
                raise ValueError("Notatka nie należy do tej pamięci")
            stan = self.lib.stan_pamieci(katalog, cel, meta)
            _, _, aktualna = self.lib.tresc_notatki_pamieci(katalog, cel, stan, agent, meta)
            # Liczniki dotyczą pliku agenta, nie opóźnionej kopii. Same wpisy przechodzą tylko przez filtrowane lustro.
            widok["stan_pamieci"] = {"ile": len(stan["wpisy"]), "uzyte": stan["uzyte"], "limit": stan["limit"], "plik": stan["plik"]}
            if n.tresc.strip() != aktualna.strip():
                czeka = True
                n.tresc = aktualna
                n.streszczenie = self.lib.streszczenie_tresci(aktualna, aktualna.index("\n"))[:240]
                n.slowa = len(re.findall(r"\w+", aktualna))
                n.linki = self.sk._linki(aktualna)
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
                "zrodla": zrodla, "historia": self.historia(n.sciezka), **widok, **({"lustro": False} if czeka else {})}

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
        """Graf skarbca (`Indeks.graf`); węzeł głównego tematu ma też `opis` (jedno zdanie) i `temat` {ostatni, marka}.
        Temat połączony z innym albo wycofany zostaje zwykłą notatką."""
        ix = self._ix()
        try:
            graf = ix.graf()
        finally:
            ix.zamknij()
        flota = None
        for w in graf["wezly"]:
            if w["typ"] == "tozsamosc" and w.get("edycja") == "pamiec" and w.get("pamiec") in self.lib.PLIKI_PAMIECI:
                kto = "Jarvo"
                if profil := w.get("profil"):
                    if flota is None:
                        flota = self.lib.meta_agentow(self.sk.stan)
                    kto = self.lib.nazwy_agenta(profil, flota.get(profil))[2]
                w["tytul_en"] = f"What {kto} remembers about you" if w["pamiec"] == "user" else f"{kto}’s memory"
            m = TEMAT_RE.fullmatch(w["id"]) if w["typ"] == "temat" else None
            if m and w["status"] not in NIEAKTUALNY_TEMAT:
                w.update(self._skrot_tematu(w["id"], m[1] or ""))
        return graf

    def _skrot_tematu(self, sciezka: str, marka: str) -> dict:
        """Najnowsze obowiązujące ustalenie albo stan jako jedno zdanie i czas ostatniego wpisu tematu."""
        tematy = _tematy()
        try:
            n = self.sk.wczytaj(sciezka)
            reguly = tematy._reguly(n)
        except FileNotFoundError:           # połączony albo przeniesiony w trakcie budowy grafu
            return {}
        except (OSError, ValueError, TypeError):
            reguly = None                   # ręcznie zepsute pole decyzji nie zabiera tematu ze spisu
        if reguly is None:
            return {"temat": {"ostatni": "", "marka": marka}}
        if n.fm.get("polaczono_z"):
            return {}
        sekcje = tematy._sekcje(n)
        czasy = [m[1] for linie in sekcje.values() for linia in linie if (m := _DATA_WPISU_RE.match(linia))]
        czasy += [str(r["czas_decyzji"]) for r in reguly]
        mial_stan = bool(sekcje["stan"])
        tematy._odswiez_stan(sekcje, self.lib.dzis())
        zdania = [(str(r["czas_decyzji"]), r["propozycja"] or r["cytat_wlasciciela"]) for r in reguly if not r["wycofana"]]
        for linia in sekcje["stan"]:
            naglowek, _, tekst = linia.partition(" · ")
            if tekst.strip() and (data := _DATA_WPISU_RE.fullmatch(naglowek)):
                zdania.append((data[1], tekst))
        if n.fm.get("jezyk_tematu") and zdania:
            opis = max(zdania, key=lambda z: z[0])[1]
        elif n.fm.get("jezyk_tematu") and reguly:
            opis = "Withdrawn, no decision in force." if n.fm["jezyk_tematu"] == "en" else "Wycofano, brak obowiązującej decyzji."
        elif (mial_stan and not sekcje["stan"]) or tematy._DAWNIEJ.search(n.streszczenie):
            opis = ""
        else:                               # temat z innego Jarva albo pisany ręcznie: jego własne streszczenie
            opis = re.sub(r"^(?:W skrócie|In short):\s*", "", n.streszczenie)
            opis = "" if opis == n.tytul else opis
        opis = " ".join(self.lib.bez_markdown(_ZRODLA_WPISU_RE.sub("", str(opis or ""))).split())
        if len(opis) > _MAX_ZDANIA:
            opis = opis[:_MAX_ZDANIA].rsplit(" ", 1)[0] + "…"
        return {"opis": opis, "temat": {"ostatni": max(czasy, default=""), "marka": marka}}

    def _odcisk(self) -> tuple:
        """Wszystko, z czego powstaje graf: czas i rozmiar notatek, pliki specjalne (cele linków), spis zasianych błędów
        i dzień (stan tematu starszy niż 30 dni schodzi do dziennika)."""
        def sygnatura(plik):
            try:
                st = (self.sk.stan / plik).stat()
                return st.st_ino, st.st_mtime_ns, st.st_size
            except OSError:
                return None
        specjalne = tuple(sorted(n for n in self.lib.PLIKI_SPECJALNE if (self.sk.root / n).is_file()))
        return (self.sk.pliki_ze_stanem(), specjalne, sygnatura(self.lib.ZASIANE_BLEDY),
                sygnatura("wiedza-agenci.json"), self.lib.dzis())

    def graf_gotowy(self) -> Graf:
        """Graf z pamięci procesu, dopóki nie zmieni się skarbiec. Zamek trzyma się przez budowę, więc równoczesne
        pytania budują go raz, a odcisk sprzed budowy sprawia, że zmiana w jej trakcie odbuduje graf przy następnym
        pytaniu. ETag liczy też położenie skarbca: dwa profile o tej samej treści nie mają wspólnego znacznika."""
        with self._zamek_grafu:
            odcisk = self._odcisk()
            if self._graf is None or self._graf[0] != odcisk:
                dane = json.dumps(self.graph(), ensure_ascii=False, separators=(",", ":")).encode("utf-8")
                skrot = hashlib.sha256(str(self.sk.root).encode("utf-8", "surrogateescape") + b"\0" + dane).hexdigest()
                self._graf = odcisk, Graf(f'"{skrot[:32]}"', dane, gzip.compress(dane, 6, mtime=0))
            return self._graf[1]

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
    def _profil_pamieci(self, profil: str = "", *, do_odczytu: bool = False) -> tuple[Path, str, Optional[dict]] | None:
        """(katalog profilu, agent, wpis z wiedza-agenci.json) dla pamięci agenta `profil` (puste = Jarvo). Tylko agent
        floty z ostatniego zasiewu (state/wiedza-agenci.json) z katalogiem w <dane>/profiles; inna nazwa = ValueError (400),
        brak katalogu = FileNotFoundError (404). Nazwa nigdy nie staje się ścieżką, zanim nie trafi w listę floty."""
        if self.dane is None:
            if do_odczytu:
                return None
            raise FileNotFoundError("brak katalogu danych (profil agenta nieznany)")
        agent = str(profil or "").strip() or self.lib.PROFIL_TOZSAMOSCI
        meta = None
        if agent != self.lib.PROFIL_TOZSAMOSCI:
            flota = self.lib.meta_agentow(self.sk.stan)
            if do_odczytu and agent not in flota:
                return None
            if agent not in flota or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", agent):
                raise ValueError(f"`{agent[:64]}` nie jest agentem floty")
            meta = flota[agent]
        katalog = self.dane / "profiles" / agent
        if not katalog.is_dir():
            if do_odczytu:
                return None
            raise FileNotFoundError(f"profil `{agent}` nie jest zainstalowany")
        return katalog, agent, meta

    def _skaner(self) -> Callable[[str], Optional[str]]:
        """Skaner zagrożeń Hermesa (`first_threat_message`, zakres strict jak przy zapisie memory): wpis, który Hermes przy
        wczytaniu i tak zablokowałby w prompcie, odrzucamy od razu. Skaner, którego nie ma albo który się wywraca, to nie
        „brak zagrożeń”: zapis czeka (503 `skaner_niedostepny`)."""
        def skanuj(tekst: str) -> Optional[str]:
            blad = None
            for nazwa in SKANERY:
                try:
                    modul = importlib.import_module(nazwa)
                except ModuleNotFoundError as e:
                    blad = e
                    if e.name in (nazwa, nazwa.partition(".")[0]):
                        continue             # starszy Hermes ma tylko tools.threat_patterns
                    break
                except Exception as e:
                    blad = e
                    break
                try:
                    return modul.first_threat_message(tekst, scope="strict")
                except Exception as e:      # awaria aktywnego skanera nie jest zgodą na słabszą kontrolę
                    blad = e
                    break
            print(f"jarvo-wiedza: skaner wpisów pamięci nie działa ({type(blad).__name__})", file=sys.stderr)
            raise self.lib.BladPamieci("skaner_niedostepny", SKANER_PL, 503, komunikat=SKANER_PL, komunikat_en=SKANER_EN)
        return skanuj

    def pamiec(self, profil: str = "") -> dict:
        """GET /pamiec?profil=: {"memory": {...}, "user": {...}} (wiedza.stan_pamieci: wpisy, limit, uzyte, wersja, zmieniono,
        plik, notatka) agenta `profil` (puste = Jarvo)."""
        katalog, _agent, meta = self._profil_pamieci(profil)
        return {cel: self.lib.stan_pamieci(katalog, cel, meta) for cel in self.lib.PLIKI_PAMIECI}

    def zapisz_pamiec(self, cel: str, wpisy, wersja: str, profil: str = "") -> dict:
        """PUT /pamiec/{cel}?profil=: zapis listy wpisów (format i blokada Hermesa, wersja = sha256 z odczytu), potem lustro
        w skarbcu (notatka pamięci agenta i szkic nowych wpisów do kompilacji), indeks, a gdy skarbiec wolny: wpis w LOG
        i punkt zapisu. Błędy: wiedza.BladPamieci (409 zmieniona, 400 limit, pusty_wpis, zly_wpis, 503 zajeta,
        skaner_niedostepny). Agent widzi zmianę od następnej rozmowy (Hermes czyta pamięć na starcie sesji).

        Powtórzony zapis, którego odpowiedź nie doszła (na dysku stoi już dokładnie ta lista), to sukces, nie 409.
        Awaria lustra po zapisaniu pamięci też nie jest błędem zapisu: wynik ma wtedy `lustro: false`, a notatkę
        odświeży najbliższa tura agenta."""
        katalog, agent, meta = self._profil_pamieci(profil)
        if cel not in self.lib.PLIKI_PAMIECI:
            raise FileNotFoundError(f"nieznana pamięć `{cel}` (memory albo user)")
        przed = self.lib.czytaj_pamiec(self.lib.plik_pamieci(katalog, cel))["wpisy"]
        skaner = self._skaner()
        try:
            self.lib.zapisz_pamiec(katalog, cel, wpisy, wersja, skaner, meta)
        except self.lib.BladPamieci as e:
            if e.kod != "zmieniona" or e.dane["aktualna"]["wpisy"] != [w.replace("\r\n", "\n").strip() for w in wpisy]:
                raise
            # Pod zamkiem potwierdzono ten sam zapis. Nadrób tylko ewentualne opóźnienie lustra.
        try:
            lustro = self._odbij_pamiec(katalog, agent, cel, meta, przed)
        except (OSError, ValueError, sqlite3.Error, subprocess.SubprocessError, RuntimeError) as e:
            print(f"jarvo-wiedza: pamięć zapisana, lustro w skarbcu nie ({type(e).__name__})", file=sys.stderr)
            lustro = False
        wynik = self.lib.stan_pamieci(katalog, cel, meta)
        return wynik if lustro else {**wynik, "lustro": False}

    def _odbij_pamiec(self, katalog: Path, agent: str, cel: str, meta: Optional[dict], przed: List[str]) -> bool:
        """Lustro zapisanej pamięci w skarbcu, wpis w LOG, punkt zapisu i indeks. False = stan lustra trzyma inny proces."""
        zmiany = self.lib.synchronizuj_pamiec(self.sk, katalog, agent, str((meta or {}).get("marka") or ""))
        if zmiany.get("zajete"):
            return False
        if cel not in zmiany["zmienione"]:
            self._ix().zamknij()
            return True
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
        self._ix().zamknij()
        return True
