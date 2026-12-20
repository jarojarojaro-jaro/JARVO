"""Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki, sesja tematu i stan na bieżąco.

- **Lista**: `agenci.rozmowcy` (flota z `telegram_topic`, wpisy sesje.json z `panel.zaplecze = omp` przez
  `omp_sesje.rozmowcy`); temat Telegrama rozmówcy floty z `tematy.temat`. `synchronizuj` zapisuje ją w rozmowy.db
  (`zsynchronizuj_rozmowcow`: wątek na rozmówcę, zniknięty = Archiwum) przy starcie i co minutę.
- **Sesja tematu** (Hermes): bieżąca sesja bramy tematu zostaje sesją członka wątku (`przejecie`); nowa sesja tej
  samej trasy (`/new`, automatyczny reset) = `rotacja` i linia „Nowa sesja” na osi. Temat bez sesji: panel zaczyna
  `jarvo_r_<profil>` (przebiegi._sesja), a pierwsza sesja tematu dochodzi do rodowodu (D5).
- **Stan** (wspólny słownik): `pracuje | czeka | wolny | terminal | kolejka | offline`. Hermes z przebiegów wątku
  (zgoda albo pytanie `[[czeka-na-tak]]` = czeka); omp z `omp_sesje.stan` (blokada, dzierżawa, skrzynka). Zmiana
  idzie zdarzeniem `rozmowca.stan` w strumieniu (bez odpytywania przeglądarki); `czeka`/`kolejka` dłużej niż 2 min
  (D2: „nigdy ciche czekanie”) dostaje w zdarzeniu `powiadom: true` raz. Rundę `stany` silnik woła co 2 s i od razu
  po zmianie stanu przebiegu w wątku rozmówcy (`watki`) albo plików omp (`sygnatura_omp`: sam `stat` stan.json,
  `nowe/`, `zrobione/`, `bledy/` skrzynki i pliku sesji); wpisy sesje.json czytane ponownie tylko po zmianie pliku.
  Trwające tury sesji omp z ostatniej rundy daje `tury_omp` (silnik zakłada przebieg turze bez wiadomości z panelu:
  `Rejestr.tura_omp`).
- **Raporty rutyn** (`raporty`, z archiwum Aktualizacji): rutyna z `attach_to_session` trafia do sesji tematu
  lustrem Hermesa (`[Cron delivery: …]`, oś: `rutyna`). Temat bez trasy bramy (nikt w nim jeszcze nie pisał) nie ma
  sesji, więc lustro przepada; wtedy raport rozmówcy floty (bez koordynatora, temat General) idzie do jego wątku jako
  wpis systemu `{typ: rutyna, agent, nazwa}` (oś: ta sama pozycja `rutyna`), raz na raport (klucz `raport:<id>`),
  z aktywnością i nieprzeczytanymi jak odpowiedź agenta. Patrol (`TYLKO_DECYZJE`) zostaje w Aktualizacjach, a do wątku
  idzie tylko jego linia „Do decyzji: …” (`do_rozmowy`).
Testy: tests/test_rozmowcy.py.
"""

from __future__ import annotations

import re
import time
from pathlib import Path
from typing import Any, Callable, Iterable, Mapping

STANY = ("pracuje", "czeka", "wolny", "w_tle", "terminal", "kolejka", "offline", "limit")
AKTYWNE = ("wysylanie", "przyjety", "pracuje", "czeka_na_ture", "zatrzymywanie")
POWIADOM_PO_S = 120.0
SYNCHRONIZUJ_S = 60.0
TEMAT_S = 10.0
# Rutyny, których raport zostaje w „Aktualizacjach”, a do rozmowy agenta idzie tylko decyzja właściciela (1.12: patrol
# co 30 min wpisywał do rozmowy z Jarvem listę zablokowanych zadań z żargonem): linia „Do decyzji: …” odpowiedzi
# (profiles/jarvo/cron/jobs.yaml, skill `patrol`); bez niej nic nie idzie do rozmowy.
TYLKO_DECYZJE = frozenset({"jarvo-patrol"})
DECYZJA = re.compile(r"^[\s>*_-]*(?:do decyzji|decision needed)[*_]*\s*:[*_]*\s*(.+?)\s*$", re.I | re.M)


_BLAD_KLASA = re.compile(r"^\s*(?:[\w.]+(?:Error|Exception|Timeout|Interrupt)):\s*")
_MODEL_MILCZY = re.compile(r"unresponsive|no response|timed? ?out|stale", re.I)
_SLAD_LINIA = re.compile(r'^(?:Traceback\b|File\s+")', re.I)
_MYSLNIK_RE = re.compile(r"\s*[\u2014\u2013]\s*")


def zdanie_bledu(rap: Mapping) -> str:
    """Błąd rutyny jednym zdaniem zamiast śladu stosu Pythona (11.12 Mac właściciela: w rozmowie Jarva stał
    „Traceback … cron/scheduler.py …”); pełny tekst zostaje w pliku raportu (`dane.plik`, „Szczegóły”)."""
    linie = [x.strip() for x in str(rap.get("tekst") or "").splitlines() if x.strip()]
    i = next((j for j in range(len(linie) - 1, -1, -1) if _BLAD_KLASA.match(linie[j])), len(linie) - 1)
    ostatnia = _BLAD_KLASA.sub("", " ".join(linie[i:])) if linie else ""
    if _SLAD_LINIA.match(ostatnia):
        ostatnia = ""
    ostatnia = _MYSLNIK_RE.sub(": ", ostatnia).strip()
    nazwa = str(rap.get("nazwa") or "Rutyna")
    if _MODEL_MILCZY.search(ostatnia):
        return f"{nazwa}: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie."
    return f"{nazwa}: nie zrobiłem jej ({ostatnia[:160].rstrip('. ')})." if ostatnia else f"{nazwa}: nie zrobiłem jej."


def do_rozmowy(rap: Mapping) -> str:
    """Tekst raportu rutyny do wątku rozmówcy: cały raport (błąd jednym zdaniem), a przy rutynie z TYLKO_DECYZJE samo
    zdanie z linii „Do decyzji:” (pusto, gdy jej nie ma albo raport to błąd rutyny: ten zostaje w Aktualizacjach)."""
    tekst = str(rap.get("tekst") or "")
    if rap.get("rodzaj") not in TYLKO_DECYZJE:
        return zdanie_bledu(rap) if rap.get("blad") else tekst
    m = None if rap.get("blad") else DECYZJA.search(tekst)
    return m.group(1).strip() if m else ""


def telegram_wlaczony(dane: Path) -> bool:
    """Brama łączy Telegram (`platforms.telegram.enabled` w `<dane>/config.yaml`; od 30.11 build wyłącza go bez
    JARVO_TELEGRAM=1): bez niego rozmówcy nie mają tematu Telegrama, a nagłówek nie pokazuje go we „wspólnej rozmowie”."""
    try:
        try:
            import hermes_yaml as yaml          # Hermes 1.0: ruamel; PyYAML-a w jego środowisku nie ma
        except ImportError:
            import yaml
        cfg = yaml.safe_load((dane / "config.yaml").read_text(encoding="utf-8")) or {}
    except Exception:                                # brak albo zły config: jak Hermes, Telegram według tokenu
        return True
    tg = ((cfg.get("platforms") or {}).get("telegram") or {}) if isinstance(cfg, dict) else {}
    return tg.get("enabled") is not False


class Serwis:
    def __init__(self, *, db, agenci, hub, dane: Path | str, tematy, omp=None, czytnik=None, czytnik_omp=None,
                 log: Callable[[str], None] | None = None, zegar: Callable[[], float] = time.time):
        self.db, self.agenci, self.hub = db, agenci, hub
        self.dane = Path(dane)
        self.tematy, self.omp, self.czytnik, self.czytnik_omp = tematy, omp, czytnik, czytnik_omp
        self._pliki: dict[str, tuple] = {}             # klucz → (sygnatura pliku sesji omp, odpowiedzi w nim)
        self.log = log or (lambda _m: None)
        self.zegar = zegar
        self._lista: list[dict] = []
        self._stany: dict[str, dict] = {}
        self._powiadomione: set[str] = set()
        self._sync_at = 0.0
        self._temat_at = 0.0
        self._wpisy: dict[str, Any] = {}
        self._wpisy_syg: tuple | None = None
        self._cele_omp: list[str] = []                   # cele rozmówców omp z ostatniej rundy (czujnik plików)
        self._sesje_pliki: dict[str, tuple] = {}        # klucz wpisu → (sygnatura katalogu sesji, plik sesji)
        self.watki: frozenset[str] = frozenset()        # wątki rozmówców (silnik: budzenie po zmianie przebiegu)
        self._tury: dict[str, dict] = {}                 # klucz rozmówcy omp → {watek_id, agent, tura} trwającej tury
        self.podagenci = None                            # podagenci_omp.Czujnik (silnik): podagenci sesji omp rozmówców

    # ------------------------------------------------------------------------------------------- lista
    def konfiguracja(self) -> list[dict]:
        wpisy = []
        if self.omp is not None:
            try:
                wpisy = self.omp.rozmowcy(self.dane)
            except Exception as exc:                 # zły sesje.json nie psuje floty
                self.log(f"jarvo-hq: rozmówcy omp: {type(exc).__name__}")
        lista = self.agenci.rozmowcy(wpisy)
        telegram = telegram_wlaczony(Path(self.dane))
        for r in lista:
            if not telegram:                         # sesje omp też mają wątek Telegrama w sesje.json
                r["czat"], r["watek_tg"] = "", ""
            elif r["zaplecze"] == "hermes":
                t = self.tematy.temat(self.dane, r.get("temat") or "", r["nazwa"])
                r["czat"], r["watek_tg"] = t if t else ("", "")
        return lista

    def synchronizuj(self) -> dict:
        self._lista = self.konfiguracja()
        wynik = self.db.zsynchronizuj_rozmowcow(self._lista)
        self._sync_at = self.zegar()
        if wynik["nowe"] or wynik["usuniete"]:
            self.log(f"jarvo-hq: rozmówcy: nowi {len(wynik['nowe'])}, usunięci {len(wynik['usuniete'])}")
            self.hub.nadaj("rozmowcy.lista", {"rozmowcy": self.lista()})
        return wynik

    def lista(self) -> list[dict]:
        """Rozmówcy dla aplikacji (GET /rozmowcy, GET /app): konfiguracja + zapis w bazie + stan."""
        konfig = {r["klucz"]: r for r in self._lista}
        out = []
        for r in self.db.rozmowcy():
            k = konfig.get(r["klucz"], {})
            w = self.db.watek(r["watek_id"]) if r.get("watek_id") else None
            st = self._stany.get(r["klucz"], {})
            out.append({"klucz": r["klucz"], "nazwa": r["nazwa"], "nazwa_en": r["nazwa_en"] or r["nazwa"],
                        "opis": k.get("opis", ""), "opis_en": k.get("opis_en", ""), "zaplecze": r["zaplecze"],
                        "cel": r["cel"], "pokoj": k.get("pokoj", ""), "temat": bool(r.get("czat") and r.get("watek_tg")),
                        "lustro": bool(r["lustro"]), "kolejnosc": r["kolejnosc_wlasna"] if r["kolejnosc_wlasna"] is not None
                        else r["kolejnosc"], "potwierdzenia": bool(k.get("potwierdzenia")), "watek_id": r.get("watek_id"),
                        "stan": r["stan"], "stan_od": r.get("stan_od"), "czeka": st.get("czeka", 0),
                        "powod": st.get("powod") or k.get("blad") or "", "terminal_od": st.get("terminal_od"),
                        "limit_do": st.get("limit_do"),
                        "nieprzeczytane": (w or {}).get("nieprzeczytane", 0), "podglad": (w or {}).get("podglad", ""),
                        "aktywnosc_at": (w or {}).get("aktywnosc_at"),
                        **(self.podagenci.stan(r["klucz"]) if self.podagenci is not None and r["zaplecze"] == "omp" else {})})
        return out

    # ------------------------------------------------------------------------------------------- sesja tematu
    def sesje_tematow(self) -> int:
        """Bieżąca sesja bramy każdego tematu → rodowód wątku rozmówcy; zwraca liczbę zmian."""
        zmiany = 0
        for r in self.db.rozmowcy():
            if r["zaplecze"] != "hermes" or not (r.get("czat") and r.get("watek_tg") and r.get("watek_id")):
                continue
            try:
                s = self.tematy.sesja_tematu(self.dane, r["cel"], r["czat"], r["watek_tg"])
            except ValueError:
                continue
            if not s:
                continue
            wid, agent, sid = r["watek_id"], r["cel"], s["session_id"]
            czl = self.db.zapewnij_czlonka(wid, agent)
            tip = czl.get("sesja_tip") or czl.get("sesja_id")
            if tip == sid or self.db.watek_sesji(agent, sid):
                continue
            # poprzednia sesja tematu jest w rodowodzie tego wątku (panel pisze do własnej sesji, więc nie musi być ostatnia)
            poprzednia = s.get("prev_session_id")
            rotacja = bool(tip and poprzednia and (poprzednia == tip or (self.db.watek_sesji(agent, poprzednia) or ("",))[0] == wid))
            try:
                self.db.ustaw_sesje(wid, agent, sid, powod="rotacja" if rotacja else "przejecie", rodzic=tip)
            except ValueError:
                continue
            if rotacja:
                self.db.dodaj_wpis(wid, rodzaj="system", tekst="Nowa sesja", dane={"typ": "nowa_sesja"},
                                   klucz=f"sesja:{sid}")
            zmiany += 1
        self._temat_at = self.zegar()
        return zmiany

    # ------------------------------------------------------------------------------------------- raporty rutyn
    def _lustro_hermesa(self, r: dict) -> bool:
        """Raport z `attach_to_session` jest już na osi wątku: temat ma trasę bramy, a jej sesja należy do tego wątku
        albo jeszcze do żadnego (`sesje_tematow` przejmie ją w ciągu TEMAT_S)."""
        if not (r.get("czat") and r.get("watek_tg")):
            return False
        try:
            s = self.tematy.sesja_tematu(self.dane, r["cel"], r["czat"], r["watek_tg"])
        except ValueError:
            return False
        if not s:
            return False
        gdzie = self.db.watek_sesji(r["cel"], s["session_id"])
        return gdzie is None or gdzie[0] == r["watek_id"]

    def raporty(self, raporty: Iterable[Mapping]) -> int:
        """Raporty rutyn (raporty.Archiwum: {id, profil, rodzaj, nazwa, ts, tekst, blad}) do wątków rozmówców floty, gdy
        lustro Hermesa nie miało dokąd trafić. Zwraca liczbę dodanych wpisów. Koordynator (temat General) dostawał
        raporty tylko lustrem z Telegrama; bez Telegrama (30.11: poranny brief przepadł) jego raporty też idą do wątku.
        Rutyny z TYLKO_DECYZJE (patrol) zostają w Aktualizacjach; do wątku idzie samo zdanie z linii „Do decyzji:”."""
        telegram = telegram_wlaczony(Path(self.dane))
        rozmowcy = {r["profil"]: r for r in self._lista
                    if r.get("zaplecze") == "hermes" and r.get("profil") and (not telegram or r.get("temat") != "general")}
        dodane = 0
        for rap in sorted(raporty, key=lambda x: float(x["ts"])):
            k = rozmowcy.get(rap.get("profil"))
            r = self.db.rozmowca(k["klucz"]) if k else None
            if not r or not r.get("watek_id") or r.get("usuniety_at") or self._lustro_hermesa(r):
                continue
            tekst = do_rozmowy(rap)
            if not tekst:
                continue
            wid = r["watek_id"]
            ostatni = self.db.wpisy(wid, limit=1)            # czas rośnie z `seq`: oś scala wpisy po czasie
            at = max([float(rap["ts"])] + [float(w["utworzony_at"]) for w in ostatni])
            profil, zadanie, stem = str(rap["id"]).split("/", 2)
            w = self.db.dodaj_raport(
                wid, tekst=tekst, klucz=f"raport:{rap['id']}", at=at, otwarty=wid in self.hub.subskrybowane_watki(),
                podglad=f"{r['nazwa']} · {rap['nazwa']}: {' '.join(tekst.split())[:120]}",
                dane={"typ": "rutyna", "agent": r["cel"], "nazwa": rap["nazwa"], "blad": bool(rap.get("blad")),
                      "plik": str(self.dane / "profiles" / profil / "cron" / "output" / zadanie / f"{stem}.md")})
            if not w:
                continue
            dodane += 1
            self.hub.nadaj("watek.os", {"watek_id": wid, "agent": r["cel"]}, watek_id=wid)
            self.hub.nadaj("watek.zmiana", {"watek": {k: w.get(k) for k in (
                "id", "aktywnosc_at", "nieprzeczytane", "status", "podglad")}})
        if dodane:
            self.log(f"jarvo-hq: raporty rutyn w wątkach rozmówców: {dodane}")
        return dodane

    # ------------------------------------------------------------------------------------------- stan
    def _stan_hermes(self, r: dict) -> dict:
        przebiegi = self.db.przebiegi_watku(r["watek_id"], aktywne=True) if r.get("watek_id") else []
        if any(p["stan"] == "czeka_na_zgode" for p in przebiegi):
            return {"stan": "czeka"}
        if any(p["stan"] in AKTYWNE for p in przebiegi):
            return {"stan": "pracuje"}
        if przebiegi:
            return {"stan": "kolejka", "czeka": len(przebiegi)}
        # tura z tematu Telegrama (nie z panelu): ta sama sesja jest trzymana przez bramę = pracuje (stan niezależny
        # od kanału, z którego przyszło zlecenie)
        if self.czytnik is not None and r.get("watek_id"):
            rodowod = [s["sesja_id"] for s in self.db.sesje_watku(r["watek_id"], agent=r["cel"])]
            try:
                if rodowod and self.czytnik.dzierzawa(r["cel"], rodowod, self.zegar()):
                    return {"stan": "pracuje"}
            except (ValueError, RuntimeError):
                pass
        w = self.db.watek(r["watek_id"]) if r.get("watek_id") else None
        return {"stan": "czeka" if (w or {}).get("status") == "czeka" else "wolny"}

    def _stan_omp(self, r: dict, wpisy: dict) -> dict:
        self._tury.pop(r["klucz"], None)
        w = wpisy.get(r["cel"])
        if w is None:
            return {"stan": "offline", "powod": "brak wpisu"}
        try:
            st = self.omp.stan(w)
        except Exception as exc:
            return {"stan": "offline", "powod": type(exc).__name__}
        tura = st.get("tura") if st.get("stan") == "pracuje" and isinstance(st.get("tura"), dict) else None
        if tura and tura.get("id") and r.get("watek_id"):
            self._tury[r["klucz"]] = {"watek_id": r["watek_id"], "agent": r["klucz"], "tura": dict(tura)}
        return {"stan": st.get("stan") if st.get("stan") in STANY else "offline", "czeka": int(st.get("czeka") or 0),
                "powod": st.get("powod") or "", "terminal_od": st.get("terminal_od"), "limit_do": st.get("limit_do")}

    def tury_omp(self) -> list[dict]:
        """Trwające tury sesji omp rozmówców z ostatniej rundy stanów: [{watek_id, agent, tura {id, start, klucze, sama}}]."""
        return list(self._tury.values())

    def wpisy_omp(self) -> dict:
        """`omp.wpisy` z pamięci; sesje.json czytany ponownie tylko po zmianie (i-węzeł, mtime, rozmiar)."""
        if self.omp is None:
            return {}
        plik = self.dane / "jarvo" / "konfig" / getattr(self.omp, "PLIK_KONFIGURACJI", "sesje.json")
        try:
            s = plik.stat()
            syg = (s.st_ino, s.st_mtime_ns, s.st_size)
        except OSError:
            syg = None
        if syg is None or syg != self._wpisy_syg:
            try:
                self._wpisy = self.omp.wpisy(self.dane)
            except Exception:
                self._wpisy, syg = {}, None
            self._wpisy_syg = syg
        return self._wpisy

    def _plik_sesji(self, w) -> Path | None:
        """Plik sesji omp wpisu; katalog sesji przeszukiwany ponownie tylko po jego zmianie (nowy plik)."""
        katalog = getattr(w, "sesje", None)
        if katalog is None:
            return self.omp.plik_sesji(w)
        try:
            s = katalog.stat()
        except OSError:
            s = None
        syg = (str(katalog), s.st_ino, s.st_mtime_ns) if s else None
        stary = self._sesje_pliki.get(w.klucz)
        if stary is not None and syg is not None and stary[0] == syg:
            return stary[1]
        plik = self.omp.plik_sesji(w)
        self._sesje_pliki[w.klucz] = (syg, plik)
        return plik

    def sygnatura_omp(self) -> tuple:
        """Sam `stat` (mtime, rozmiar) plików, których zmiana zmienia stan albo oś rozmówców omp: stan.json skrzynki,
        katalogi `nowe/`, `zrobione/`, `bledy/` i plik sesji. Czujnik silnika porównuje kolejne sygnatury."""
        wpisy = self.wpisy_omp()
        out = []
        for cel in self._cele_omp:
            w = wpisy.get(cel)
            if w is None or getattr(w, "blad", "") or w.skrzynka is None:
                continue
            for p in (w.plik_stanu, w.nowe, w.zrobione, w.bledy, self._plik_sesji(w)):
                if p is None:
                    continue
                try:
                    s = p.stat()
                    out.append((str(p), s.st_mtime_ns, s.st_size))
                except OSError:
                    out.append((str(p), None, None))
        return tuple(out)

    def stany(self, tylko_omp: bool = False) -> list[dict]:
        """Jedna runda stanów (wątek tła silnika: co 2 s i po budzeniu); zmiany idą zdarzeniem `rozmowca.stan`.
        `tylko_omp`: budzenie samym czujnikiem plików omp (krok tury, koniec tury) liczy tylko rozmówców omp; stan
        rozmówców Hermesa zmienia przebieg (on budzi pełną rundę) albo dzierżawa tury z Telegrama (runda co 2 s)."""
        teraz = self.zegar()
        if teraz - self._sync_at >= SYNCHRONIZUJ_S:
            self.synchronizuj()
        if teraz - self._temat_at >= TEMAT_S:
            self.sesje_tematow()
        wpisy = self.wpisy_omp()
        zmienione = []
        rozmowcy = self.db.rozmowcy()
        self.watki = frozenset(r["watek_id"] for r in rozmowcy if r.get("watek_id"))
        self._cele_omp = [r["cel"] for r in rozmowcy if r["zaplecze"] == "omp"]
        for r in rozmowcy:
            if tylko_omp and r["zaplecze"] != "omp":
                continue
            st = self._stan_omp(r, wpisy) if r["zaplecze"] == "omp" else self._stan_hermes(r)
            if r["zaplecze"] == "omp" and r.get("watek_id") and r["cel"] in wpisy:
                self._os_omp(r, wpisy[r["cel"]])
            stary = self._stany.get(r["klucz"])
            self._stany[r["klucz"]] = st
            if r["stan"] != st["stan"]:
                r = self.db.zmien_rozmowce(r["klucz"], stan=st["stan"])
                self._powiadomione.discard(r["klucz"])
            powiadom = False
            if st["stan"] in ("czeka", "kolejka") and r["klucz"] not in self._powiadomione \
                    and teraz - float(r.get("stan_od") or teraz) >= POWIADOM_PO_S:
                self._powiadomione.add(r["klucz"])
                powiadom = True
            if stary != st or powiadom:
                zdarzenie = {"klucz": r["klucz"], "stan": st["stan"], "stan_od": r.get("stan_od"),
                             "czeka": st.get("czeka", 0), "powod": st.get("powod") or "",
                             "terminal_od": st.get("terminal_od"), "powiadom": powiadom}
                self.hub.nadaj("rozmowca.stan", zdarzenie)
                zmienione.append(zdarzenie)
        return zmienione

    def _os_omp(self, r: dict, w) -> None:
        """Plik sesji omp urósł (tura z Telegrama, terminala albo panelu, także każdy krok narzędzia): oś wątku na żywo
        (`watek.os`). Aktywność i nieprzeczytane tylko o nowe odpowiedzi kończące turę spoza panelu
        (`czytnik_omp.odpowiedzi`; turę z panelu liczy koniec przebiegu), więc tura z dwudziestoma krokami to jedna
        wiadomość. Pierwszy odczyt po starcie i nowy plik sesji (inna ścieżka albo i-węzeł) tylko zapamiętują stan."""
        try:
            plik = self._plik_sesji(w)
            s = plik.stat() if plik else None
        except OSError:
            s = None
        syg = (str(plik), s.st_ino, s.st_mtime_ns, s.st_size) if s else None
        stara = self._pliki.get(r["klucz"])
        if stara is not None and stara[0] == syg:
            return
        n = self.czytnik_omp.odpowiedzi(plik) if syg and self.czytnik_omp is not None else None
        self._pliki[r["klucz"]] = (syg, n)
        if stara is None or syg is None:
            return
        wid = r["watek_id"]
        self.hub.nadaj("watek.os", {"watek_id": wid, "agent": r["klucz"]}, watek_id=wid)
        syg0, n0 = stara
        ten_sam = syg0 is not None and syg0[:2] == syg[:2]
        nowe = n - n0 if ten_sam and n is not None and n0 is not None else 0
        if nowe <= 0:
            return
        otwarty = wid in self.hub.subskrybowane_watki()
        w_ = self.db.aktywnosc(wid, at=s.st_mtime_ns / 1e9, nieprzeczytane_plus=0 if otwarty else nowe)
        if w_:
            self.hub.nadaj("watek.zmiana", {"watek": {k: w_.get(k) for k in ("id", "aktywnosc_at", "nieprzeczytane",
                                                                               "status", "podglad")}})
