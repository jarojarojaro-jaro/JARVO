"""Rozmowa próbna (docs/HQ.md „Rozmowa próbna”): test na żywym Jarvo, po którym nic nie zostaje.

Znacznikiem jest samo id wątku (`wp_…` zamiast `w_…`), a przez nie id sesji Hermesa `jarvo_wp_…`: nie da się go zmienić
w trakcie rozmowy i działa także wtedy, gdy rozmowy już nie ma, a brama dopiero kończy jej sesję.

`usun` zabiera wszystko, co powstało z jednej próby, i niczego więcej. Kolejność wynika z ponawiania: najpierw karty idą
do archiwum (Hermes zatrzymuje pracownika), potem znikają sesje, na końcu wiersze kart i pliki, a wątek kasuje trasa.
Karta zna sesję, z której powstała, więc nie może zniknąć przed sesjami swoich pracowników. Lista śladów leży w `meta`
rozmowy.db (`proba:<wątek>`), zanim cokolwiek zniknie: przerwane usunięcie kończy następne kliknięcie „Usuń”.
Pochodzenie sesji (kompresja, podagent, pracownik karty) podaje API bramy; state.db nie jest tu otwierane.
"""

from __future__ import annotations

import asyncio
import json
import re
import shutil
import time
from pathlib import Path
from typing import Any, Iterable, Mapping

PREFIKS = "wp"
META = "proba:"                    # klucz `meta`: niedokończone usuwanie wątku
CZEKAJ_NA_TURY = 10.0              # tyle po „Stop” czekamy, aż tury same się skończą
CZAS = 30.0                        # potem najwyżej tyle ponawiamy sesje, które brama jeszcze trzyma
ODSTEP = 0.5
STRONA, STRON = 200, 100           # lista sesji profilu z bramy
STARY_PLIK = 86400.0               # załącznik wgrany dawniej niż dobę przed próbą nie powstał z próby
ZAKLADKA = 60.0                    # różnica zegara i zapisu przy porównaniu z chwilą założenia próby
KARTA_RE = re.compile(r"t_[0-9a-f]{4,32}")
PRACOWNIK_RE = re.compile(r"\s*(?:#\s*kanban task|work kanban task)\s+(t_[0-9a-f]{4,32})(?![0-9a-z_])", re.I)

Karta = tuple[str, str]            # (tablica, id)


class Nieudane(Exception):
    """Coś z próby zostało. `kod` do dziennika; rozmowa zostaje na liście i usunięcie można powtórzyć."""

    def __init__(self, kod: str):
        super().__init__(kod)
        self.kod = kod


def watek(wid: Any) -> bool:
    return str(wid or "").startswith(PREFIKS + "_")


def sesja(sid: Any) -> bool:
    return str(sid or "").startswith(f"jarvo_{PREFIKS}_")


def zalozona(wid: str) -> float:
    """Chwila założenia próby: 13 cyfr szesnastkowych milisekund w id (rozmowy.nowe_id)."""
    return int(wid[len(PREFIKS) + 1:][:13], 16) / 1000


# ----------------------------------------------------------------------------------------------- karty kanbana

def tablice(home: Path) -> list[tuple[str, Path]]:
    """Domyślna i `kanban/boards/<tablica>/kanban.db`, tylko istniejące (Hermes zakłada bazę przy otwarciu)."""
    out = [("default", home / "kanban.db")]
    out += [(p.parent.name, p) for p in sorted((home / "kanban" / "boards").glob("*/kanban.db"))]
    return [(t, p) for t, p in out if p.is_file()]


def karty_sesji(polacz, home: Path, sesje: Iterable[str], znane: Iterable[Karta] = ()) -> dict[Karta, dict]:
    """Karty założone w tych sesjach (`tasks.session_id`; karta karty dziedziczy sesję) i karty `znane` z dziennika
    usuwania: {(tablica, id): {profile, sesje, stan}}. Karta, której już nie ma, ma stan `brak`."""
    wlasne = set(sesje)
    sesje, znane = sorted(wlasne), set(znane)
    out: dict[Karta, dict] = {k: {"profile": set(), "sesje": set(), "stan": "brak"} for k in znane}
    for tablica, baza in tablice(home):
        conn = polacz(baza)
        if conn is None:
            raise Nieudane("tablica")
        try:
            if "session_id" not in {r[1] for r in conn.execute("PRAGMA table_info(tasks)")}:
                continue
            wiersze = []
            for kolumna, wartosci in (("session_id", sesje), ("id", [k for t, k in znane if t == tablica])):
                for i in range(0, len(wartosci), 500):
                    czesc = wartosci[i:i + 500]
                    wiersze += conn.execute(f"SELECT id, assignee, status, session_id FROM tasks WHERE {kolumna} IN "
                                            f"({','.join('?' * len(czesc))})", czesc).fetchall()
            for w in wiersze:
                if not KARTA_RE.fullmatch(str(w["id"])):
                    raise Nieudane("karta")
                # Po wznowieniu sam identyfikator z dziennika nie jest dowodem własności.
                if w["session_id"] not in wlasne:
                    out.pop((tablica, w["id"]), None)
                    continue
                k = out[tablica, w["id"]] = {"profile": {w["assignee"]}, "sesje": set(), "stan": w["status"]}
                for b in conn.execute("SELECT profile, metadata FROM task_runs WHERE task_id = ?", (w["id"],)):
                    k["profile"].add(b["profile"])
                    try:
                        k["sesje"].add(json.loads(b["metadata"] or "{}").get("worker_session_id"))
                    except (ValueError, AttributeError):
                        pass                       # metadane pisze agent; sesję znajdzie też jej pierwsza wiadomość
                k["profile"].discard(None)
        finally:
            conn.close()
    return out


def _hermes():
    from hermes_cli import kanban_db  # noqa: PLC0415
    from hermes_cli.kanban_db_connect import connect_closing, write_txn  # noqa: PLC0415
    return kanban_db, connect_closing, write_txn


def _wedlug_tablic(kb, home: Path, karty: Iterable[Karta]) -> dict[str, list[str]]:
    """Karty według istniejących tablic. Hermes musi wskazywać te same pliki, z których czytaliśmy karty: inaczej
    zapis trafiłby na tablicę innej instalacji."""
    sa, out = dict(tablice(home)), {}
    for tablica, karta in sorted(karty):
        if tablica in sa:
            out.setdefault(tablica, []).append(karta)
    for tablica in out:
        if Path(kb.kanban_db_path(board=tablica)).resolve() != sa[tablica].resolve():
            raise Nieudane("tablica")
    return out


def zatrzymaj_karty(home: Path, karty: Iterable[Karta]) -> None:
    """Archiwum Hermesa: zatrzymuje pracownika i zwalnia kartę; wiersz zostaje do końca usuwania."""
    kb, polaczenie, _tx = _hermes()
    for tablica, ids in _wedlug_tablic(kb, home, karty).items():
        with polaczenie(board=tablica) as conn:
            for karta in ids:
                kb.archive_task(conn, karta)


def _wspolne_katalogi(home: Path, polacz, usuwane: set[Karta]) -> set[Path]:
    """Karta na innej tablicy może pracować w podkatalogu próby, także przez dowiązanie."""
    zajete = set()
    for tablica, baza in tablice(home):
        conn = polacz(baza)
        if conn is None:
            raise Nieudane("tablica")
        try:
            for kid, nazwa in conn.execute("SELECT id, workspace_path FROM tasks WHERE workspace_path IS NOT NULL "
                                           "AND workspace_path != ''"):
                if (tablica, kid) in usuwane:
                    continue
                p = Path(nazwa)
                for cel in (p.absolute(), p.resolve()):
                    zajete.add(cel)
                    zajete.update(cel.parents)
        finally:
            conn.close()
    return zajete


def usun_karty(home: Path, karty: set[Karta], polacz) -> None:
    """Trwale usuwa zarchiwizowane karty z ich załącznikami, katalogiem roboczym i dziennikiem. Katalog, w którym
    pracuje też inna karta, zostaje. Drugi raz to samo = bez błędu."""
    kb, polaczenie, tx = _hermes()
    zajete = _wspolne_katalogi(home, polacz, karty)
    for tablica, ids in _wedlug_tablic(kb, home, karty).items():
        with polaczenie(board=tablica) as conn:
            for karta in ids:
                kb.delete_archived_task(conn, karta)
                if conn.execute("SELECT 1 FROM tasks WHERE id = ?", (karta,)).fetchone():
                    raise Nieudane("karta")        # ktoś przywrócił kartę z archiwum
                with tx(conn):
                    conn.execute("DELETE FROM task_attachments WHERE task_id = ?", (karta,))
                for katalog in (Path(kb.task_attachments_dir(karta, tablica)), Path(kb.workspaces_root(tablica)) / karta):
                    if katalog.is_dir() and not katalog.is_symlink() and katalog.resolve() not in zajete:
                        shutil.rmtree(katalog)
                log = Path(kb.worker_log_path(karta, board=tablica))
                for plik in log.parent.glob(f"{karta}.log*"):
                    plik.unlink(missing_ok=True)


# ----------------------------------------------------------------------------------------------- pliki

def usun_pliki(inbox: Path, pliki: Mapping[str, bool], od: float) -> None:
    """Obrazy i załączniki próby z inboxa. `pliki`: ścieżka → czy to obraz wklejony do tej rozmowy (panel zapisał go
    na nowo); inny plik tylko wtedy, gdy nie leżał w inboxie długo przed próbą."""
    korzen = inbox.resolve()
    for sciezka, obraz in pliki.items():
        p = Path(sciezka)
        if p.is_symlink() or not p.is_file() or korzen not in p.resolve().parents:
            continue
        if obraz or p.stat().st_mtime >= od - STARY_PLIK:
            p.unlink(missing_ok=True)


# ----------------------------------------------------------------------------------------------- usuwanie

class _Usuwanie:
    def __init__(self, sil, wid: str, inbox: Path):
        self.sil, self.db, self.brama, self.wid, self.inbox = sil, sil.db, sil.brama, wid, inbox
        self.home = Path(sil.home)
        self.od = zalozona(wid) - ZAKLADKA
        sesje = self.db.sesje_proby(wid)
        self.karty: dict[Karta, dict] = {}
        dziennik = json.loads(self.db.meta(META + wid) or "{}")
        self.sesje = {(a, s) for a, s in [*sesje, *map(tuple, dziennik.get("sesje", ()))] if self._nasza(a, s)}
        self.znane: set[Karta] = {tuple(k) for k in dziennik.get("karty", ())}

    def _nasza(self, profil: str, sid: str) -> bool:
        """Sesja innej rozmowy panelu nigdy nie jest śladem tej próby, choćby od niej pochodziła."""
        if not sid or not sid.strip():  # puste session_id mają także karty spoza rozmów
            return False
        w = self.db.watek_sesji(profil, sid)
        if w is not None and w[0] != self.wid:
            return False
        return not sid.startswith("jarvo_") or sid.startswith(f"jarvo_{self.wid}_")

    def _ma_profil(self, profil: str) -> bool:
        return profil == "default" or (bool(self.sil.m.brama.PROFIL_RE.fullmatch(profil)) and
                                       (self.home / "profiles" / profil).is_dir())

    def _zapisz(self) -> None:
        self.db.ustaw_meta(META + self.wid, json.dumps(
            {"sesje": sorted(self.sesje), "karty": sorted(self.znane)}, ensure_ascii=False))

    async def _sesje_profilu(self, profil: str) -> dict[str, dict]:
        """Sesje profilu czynne od założenia próby, z potomnymi. Brama daje je od ostatnio czynnej, a przypięte
        dokłada do każdej strony, więc `has_more` nic nie mówi, a o końcu decydują tylko nieprzypięte."""
        out: dict[str, dict] = {}
        for nr in range(STRON):
            strona = (await self.brama.sesje(profil, limit=STRONA, offset=nr * STRONA)).get("data") or []
            out.update((w["id"], w) for w in strona)
            # Pełna strona samych przypiętych może nie dodać ani jednego nowego id. Przypięte
            # wliczają się do offsetu, ale do wyniku są też dołączane spoza bieżącego okna.
            if (nr + 1) * STRONA > len(out):
                return out
            zwykle = [w for w in strona if not w.get("pinned")]
            if zwykle and all(float(w.get("last_active") or w.get("started_at") or 0) < self.od for w in zwykle):
                return out
        raise Nieudane("lista_sesji")

    async def _zbierz(self) -> None:
        """Rodowód aż do końca: sesje → ich potomne → karty z tych sesji → sesje pracowników tych kart → …"""
        while True:
            przed = len(self.sesje), self.znane
            self.karty = await asyncio.to_thread(karty_sesji, self.sil.m.karty._polacz, self.home,
                                                 {s for _, s in self.sesje}, self.znane)
            self.znane = set(self.karty)
            profile = {p for p, _ in self.sesje}.union(*(k["profile"] for k in self.karty.values()))
            for profil in sorted(profile):
                if not self._ma_profil(profil):
                    continue                       # wykonawca bez profilu nigdy nie ruszył
                karty = {k for (_, k), d in self.karty.items() if profil in d["profile"]}
                pracownicy = set().union(*(d["sesje"] for d in self.karty.values() if profil in d["profile"]))
                znane = {s for p, s in self.sesje if p == profil}
                wiersze = await self._sesje_profilu(profil)
                for sid, w in wiersze.items():
                    if w.get("source") != "kanban" or not self._nasza(profil, sid):
                        continue
                    m = PRACOWNIK_RE.match(str(w.get("preview") or ""))
                    if sid in pracownicy or (m and m[1].lower() in karty):
                        znane.add(sid)
                while nowe := {s for s, w in wiersze.items() if s not in znane and w.get("parent_session_id") in znane
                               and self._nasza(profil, s)}:
                    znane |= nowe
                self.sesje |= {(profil, s) for s in znane}
            if (len(self.sesje), self.znane) == przed:
                self._zapisz()
                return

    async def _cisza(self) -> None:
        """Po „Stop” tura kończy się sama; sesja przestaje się wtedy zmieniać i brama pozwala ją skasować."""
        do = time.monotonic() + CZEKAJ_NA_TURY
        while self.db.przebiegi_watku(self.wid, aktywne=True):
            # „Stop” przed potwierdzeniem wysyłki tylko zapisuje zamiar. Brama może jeszcze utworzyć sesję.
            if time.monotonic() >= do:
                raise Nieudane("przebiegi")
            await asyncio.sleep(ODSTEP / 2)

    async def wykonaj(self) -> None:
        await self._cisza()
        do = time.monotonic() + CZAS
        usuniete: set[tuple[str, str]] = set()
        poprzednie: set[Karta] = set()
        while True:
            # Pracownik mógł założyć kartę jeszcze podczas ostatniego DELETE albo po 409.
            await self._zbierz()
            zywe = {k for k, d in self.karty.items() if d["stan"] not in ("archived", "brak")}
            if zywe:
                if time.monotonic() > do:
                    raise Nieudane("karty")
                if zywe & poprzednie:
                    await asyncio.sleep(ODSTEP)
                await asyncio.to_thread(zatrzymaj_karty, self.home, zywe)
                poprzednie = zywe
                continue
            reszta = self.sesje - usuniete
            if not reszta:
                break
            for profil, sid in sorted(reszta):
                try:
                    if self._ma_profil(profil):
                        await self.brama.usun_sesje(profil, sid)
                    usuniete.add((profil, sid))
                except self.sil.m.brama.BladBramy as e:
                    # 409: tura jeszcze trwa; 500: brama nie rozliczyła jeszcze zatrzymanej pracy
                    if e.status not in (409, 500) or time.monotonic() > do:
                        raise
                    await asyncio.sleep(ODSTEP)
                    break
        if self.znane:
            await asyncio.to_thread(usun_karty, self.home, self.znane, self.sil.m.karty._polacz)
        await asyncio.to_thread(self.db.usun_pliki_proby, self.wid, self.inbox, self.od)


async def usun(sil, wid: str, inbox: Path | str) -> None:
    """Na pętli silnika, po zatrzymaniu pracy wątku. `Nieudane` = coś zostało, można powtórzyć."""
    if not watek(wid):
        raise ValueError("to nie jest rozmowa próbna")
    try:
        await _Usuwanie(sil, wid, Path(inbox)).wykonaj()
    except Nieudane:
        raise
    except Exception as e:                         # Hermes, dysk, baza: ślady zostały, więc rozmowa też
        raise Nieudane(getattr(e, "kod", "") or type(e).__name__) from e
