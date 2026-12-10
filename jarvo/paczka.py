"""Paczka przejęcia dla obcego silnika, blok powrotny dla omp i zapis obcej tury do `<skrzynka>/obce.jsonl`."""
from __future__ import annotations

import datetime
import json
from pathlib import Path

BUDZET_HISTORII = 40_000     # znaki końca historii w paczce (próba 10.12)
BUDZET_POWROTU = 30_000      # znaki bloku powrotnego dla omp
WPIS_MAKS = 2000             # dłuższy wpis historii (poza zawsze całymi) cięty w środku
KROKI_WYNIKI, WYNIK_ZNAKOW = 5, 500
ZNACZNIK_TAK = "[[czeka-na-tak]]"
NAGLOWEK = ("# Przejęcie rozmowy\n\nPrzejmujesz rozmowę, którą dotąd prowadził inny model. Nie masz jego myśli ani "
            "wyników narzędzi: prawdą są pliki na dysku, więc sprawdź w nich stan, zanim coś zmienisz. Do właściciela "
            "piszesz poleceniem `jarvo oddaj <<'EOF'` (tekst, potem linia `EOF`).")
WSTEP_POWROTU = ("Niżej tury tej rozmowy, które wykonał inny silnik, gdy Ciebie nie było. Nie masz wyników jego "
                 "narzędzi: prawdą są pliki na dysku.")


def _so():
    from . import sesje_omp
    return sesje_omp


def utnij(tekst: str, maks: int) -> str:
    """Tekst dłuższy niż `maks` cięty w środku (początek i koniec zostają)."""
    if len(tekst) <= maks:
        return tekst
    pol = max(1, (maks - 30) // 2)
    return tekst[:pol] + f"\n[… wycięto {len(tekst) - 2 * pol} znaków …]\n" + tekst[-pol:]


def tekst_wpisu(w: dict | None, maks: int | None = None) -> str:
    """Wpis osi jako tekst: wiadomość właściciela, tekst asystenta, kroki po jednej linii (`→ bash: opis`)."""
    typ = (w or {}).get("typ")
    if typ == "uzytkownik":
        t = f"Właściciel ({w.get('zrodlo') or '?'}, {str(w.get('czas') or '')[:16]}):\n{w.get('tekst') or ''}"
    elif typ == "asystent":
        kto = "Asystent" + (f" ({w['silnik']})" if w.get("silnik") else "") + (", oddane w trakcie" if w.get("oddane")
                                                                              and w.get("silnik") else "")
        t = f"{kto}:\n{w.get('tekst') or ''}" + (f" {ZNACZNIK_TAK}" if w.get("czeka_na_tak") else "")
    elif typ == "kroki":
        t = "\n".join(f"→ {k.get('nazwa') or '?'}: {k.get('intencja') or ''}".rstrip()
                      for k in w.get("kroki") or [] if isinstance(k, dict))
    else:
        return ""
    return utnij(t, maks) if maks else t


def historia(wpisy: list[dict], budzet: int = BUDZET_HISTORII, wpis_maks: int = WPIS_MAKS) -> str:
    """Koniec historii od najnowszych wstecz do budżetu. Zawsze w całości: ostatnia wiadomość właściciela, trzy
    ostatnie teksty asystenta i otwarte [[czeka-na-tak]]."""
    wpisy = [w for w in wpisy if isinstance(w, dict) and w.get("typ") in ("uzytkownik", "asystent", "kroki")]
    wl = [i for i, w in enumerate(wpisy) if w["typ"] == "uzytkownik"]
    asy = [i for i, w in enumerate(wpisy) if w["typ"] == "asystent"]
    cale = set(wl[-1:]) | set(asy[-3:])
    cale |= {i for i in asy if wpisy[i].get("czeka_na_tak") and i > (wl[-1] if wl else -1)}
    wybrane = {i: tekst_wpisu(wpisy[i]) for i in cale}
    zostalo = budzet - sum(len(t) + 2 for t in wybrane.values())
    for i in range(len(wpisy) - 1, -1, -1):
        if i in wybrane:
            continue
        t = tekst_wpisu(wpisy[i], wpis_maks)
        if len(t) + 2 > zostalo:
            break
        wybrane[i] = t
        zostalo -= len(t) + 2
    pominiete = len(wpisy) - len(wybrane)
    czesci = [f"(starsza historia pominięta: {pominiete} wpisów)"] if pominiete else []
    return "\n\n".join(c for c in czesci + [wybrane[i] for i in sorted(wybrane)] if c)


def zloz(zasady: str = "", stan: str = "", streszczenie: str = "", wpisy=(), wyniki=(),
         budzet: int = BUDZET_HISTORII) -> str:
    """Paczka w Markdown: nagłówek, zasady sesji, stan pracy, streszczenie kompresji, koniec historii, wyniki kroków."""
    czesci = [NAGLOWEK]
    if zasady.strip():
        czesci.append("## Zasady sesji\n\n" + zasady.strip())
    if stan.strip():
        czesci.append("## Stan pracy\n\n" + stan.strip())
    if streszczenie.strip():
        czesci.append("## Streszczenie wcześniejszej rozmowy\n\n" + streszczenie.strip())
    h = historia(list(wpisy), budzet)
    if h:
        czesci.append("## Koniec historii rozmowy\n\n" + h)
    if wyniki:
        czesci.append("## Wyniki ostatnich kroków\n\n" + "\n\n".join(f"→ {opis}\n{tekst}" for opis, tekst in wyniki))
    czesci.append("## Nowe wiadomości\n\nNiżej wiadomości właściciela na tę turę.")
    return "\n\n".join(czesci)


def zasady_sesji(argumenty: list[str]) -> str:
    """Treść plików z argumentów omp po `--append-system-prompt` (to samo, co dostaje omp)."""
    teksty = []
    for i, a in enumerate(argumenty):
        sciezka = ""
        if a == "--append-system-prompt" and i + 1 < len(argumenty):
            sciezka = argumenty[i + 1]
        elif a.startswith("--append-system-prompt="):
            sciezka = a.split("=", 1)[1]
        try:
            if sciezka and Path(sciezka).is_file():
                teksty.append(Path(sciezka).read_text(encoding="utf-8", errors="replace").strip())
        except OSError:
            continue
    return "\n\n".join(t for t in teksty if t)


def zasady_kontekstu(cwd, dom: Path | None = None) -> str:
    """Pliki zasad, które omp wczytuje sam (bez argumentów): `~/.omp/agent/AGENTS.md` i `AGENTS.md` katalogu pracy."""
    dom = dom or Path.home()
    teksty, widziane = [], set()
    for sciezka in (dom / ".omp" / "agent" / "AGENTS.md", Path(cwd) / "AGENTS.md"):
        try:
            prawdziwa = sciezka.resolve()
            if prawdziwa in widziane or not prawdziwa.is_file():
                continue
            widziane.add(prawdziwa)
            teksty.append(prawdziwa.read_text(encoding="utf-8", errors="replace").strip())
        except OSError:
            continue
    return "\n\n".join(t for t in teksty if t)


STRESZCZENIE_MAKS = 30_000


def pelne_streszczenie(plik) -> str:
    """Pełne streszczenie ostatniej kompresji omp (pole `summary` wpisu `compaction`); oś niesie tylko krótkie."""
    import mmap
    try:
        with open(plik, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
            i = m.rfind(b'{"type":"compaction"')
            if i < 0 or (i and m[i - 1:i] != b"\n"):
                return ""
            j = m.find(b"\n", i)
            wpis = json.loads(m[i:j if j >= 0 else len(m)])
    except (OSError, ValueError, TypeError):
        return ""
    return utnij(str(wpis.get("summary") or ""), STRESZCZENIE_MAKS) if isinstance(wpis, dict) else ""


def przejecie(w, budzet: int = BUDZET_HISTORII) -> str:
    """Paczka przejęcia dla pierwszej tury serii obcej (wołać po haku przed_tura), po redakcji sekretów."""
    so = _so()
    plik = so.rdzen.plik_sesji(w)
    wpisy = so.czytnik.os_sesji(plik, 400, obce=so.rdzen.obce_tury(w))["wpisy"]
    streszczenie = pelne_streszczenie(plik) or next(
        (str(x.get("tekst") or "") for x in reversed(wpisy) if x.get("typ") == "streszczenie"), "")
    kroki = [k for x in wpisy if x.get("typ") == "kroki" for k in x.get("kroki") or []
             if isinstance(k, dict) and not str(k.get("wpis") or "").startswith("x:")][-KROKI_WYNIKI:]
    wyniki = []
    for k in kroki:                                  # stan pracy często leży w ostatnim wyjściu
        s = so.czytnik.szczegoly(plik, str(k.get("wpis") or ""), str(k.get("id") or "")) if plik else None
        if s and s.get("wynik"):
            wyniki.append((f"{k.get('nazwa')}: {k.get('intencja') or ''}", str(s["wynik"])[-WYNIK_ZNAKOW:]))
    stan = so.na_start_tekst(w) if w.na_start else ""
    zasady = "\n\n".join(t for t in (zasady_kontekstu(w.cwd), zasady_sesji(so.rdzen.argumenty_tury(w))) if t)
    return so.ochrona.utajnij_krok(zloz(zasady, stan, streszczenie, wpisy, wyniki, budzet))


KONCE_TURY = {"zatrzymana": ", ZATRZYMANA przez właściciela przed końcem", "blad": ", PRZERWANA błędem przed końcem"}


def czas_lokalny(iso) -> str:
    """Czas wpisu (ISO, UTC) jako lokalny `DD.MM HH:MM`; nieczytelny zostaje, jak jest."""
    try:
        return datetime.datetime.fromisoformat(str(iso)).astimezone().strftime("%d.%m %H:%M")
    except ValueError:
        return str(iso or "")[:16]


def blok_powrotny(obce: list[dict], od: int = 0, budzet: int = BUDZET_POWROTU) -> str:
    """Blok `<tury-innego-silnika>` z wpisów obce.jsonl od indeksu `od`; ponad budżet z najstarszych tur zostaje sama
    odpowiedź. Bez nowych wpisów pusty tekst."""
    tury: dict[str, list[dict]] = {}
    for o in list(obce)[od:]:
        if isinstance(o, dict):
            tury.setdefault(str(o.get("tura") or ""), []).append(o)
    if not tury:
        return ""
    czesci, zostalo = [], budzet
    for wpisy in reversed(list(tury.values())):
        p = wpisy[0]
        glowa = (f"Tura silnika {p.get('silnik') or '?'}" + (f" (model {p['model']})" if p.get("model") else "")
                 + f", {czas_lokalny(p.get('czas'))}{KONCE_TURY.get(str(p.get('wynik') or ''), '')}:")
        pelna = glowa + "\n" + "\n\n".join(t for t in (tekst_wpisu(x) for x in wpisy) if t)
        if len(pelna) > zostalo:
            odp = next((x for x in reversed(wpisy) if x.get("typ") == "asystent"), None)
            pelna = glowa + "\n" + (utnij(tekst_wpisu(odp), 1000) if odp else "(bez odpowiedzi)")
        czesci.append(pelna)
        zostalo -= len(pelna)
    return ("<tury-innego-silnika>\n" + WSTEP_POWROTU + "\n\n" + "\n\n".join(reversed(czesci))
            + "\n</tury-innego-silnika>")


def powrot(w) -> str:
    """Blok powrotny dla tury omp: obce tury nowsze niż `omp_wie_do`; bez obce.jsonl pusty tekst, błąd tylko w logu."""
    so = _so()
    try:
        obce = so.rdzen.obce_tury(w)
        if not obce:
            return ""
        b = blok_powrotny(obce, so.rdzen.silnik_skrzynki(w)["omp_wie_do"])
        return so.ochrona.utajnij_krok(b) if b else ""
    except Exception as e:                           # noqa: BLE001 (blok powrotny nie może zatrzymać tury omp)
        so.log(w, f"blok powrotny: {type(e).__name__}: {str(e)[:300]}")
        return ""


def zapisz_ture(plik: Path, tura: str, silnik: str, model: str, wiadomosci: list[dict], plik_tury: Path,
                oddane=(), odpowiedz: str = "", kotwica: int = 0, wynik: str = "") -> int:
    """Tura obcego silnika jako wpisy osi w obce.jsonl: wiadomości właściciela, kroki z pliku tury, teksty oddane
    i odpowiedź. Zwraca liczbę wpisów."""
    wspolne = {"tura": tura, "silnik": silnik, "model": model, "kotwica": int(kotwica),
               "czas": datetime.datetime.now(datetime.timezone.utc).isoformat()}
    if wynik:                                        # "zatrzymana" albo "blad": blok powrotny mówi to wprost
        wspolne["wynik"] = wynik
    wpisy: list[dict] = []
    teksty = [str(m.get("tekst") or "") for m in wiadomosci if isinstance(m, dict)]
    if any(teksty):
        u = {"typ": "uzytkownik", "zrodlo": str(wiadomosci[0].get("zrodlo") or "telegram"),
             "tekst": "\n\n".join(t for t in teksty if t)}
        klucze = [str(m["klucz"]) for m in wiadomosci if m.get("zrodlo") == "panel" and m.get("klucz")]
        if klucze:
            u["klucze"] = klucze
        wpisy.append(u)
    kroki = []
    try:
        linie = Path(plik_tury).read_text(encoding="utf-8").splitlines()
    except OSError:
        linie = []
    for linia in linie:
        try:
            z = json.loads(linia)
        except ValueError:
            continue
        if isinstance(z, dict) and z.get("typ") == "narzedzie":
            kroki.append({"nazwa": str(z.get("nazwa") or ""), "intencja": str(z.get("intencja") or ""),
                          "id": str(z.get("id") or ""), "wpis": f"x:{tura}"})
    if kroki:
        wpisy.append({"typ": "kroki", "kroki": kroki})
    for t in oddane:
        wpisy.append({"typ": "asystent", "tekst": str(t), "czeka_na_tak": False, "oddane": True})
    if odpowiedz:
        wpisy.append({"typ": "asystent", "tekst": odpowiedz.replace(ZNACZNIK_TAK, "").strip(),
                      "czeka_na_tak": ZNACZNIK_TAK in odpowiedz})
    with Path(plik).open("a", encoding="utf-8") as f:
        for k, x in enumerate(wpisy):
            f.write(json.dumps({"id": f"x:{tura}:{k}", **wspolne, **x}, ensure_ascii=False) + "\n")
    return len(wpisy)
