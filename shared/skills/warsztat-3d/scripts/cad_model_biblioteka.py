"""Cienki styk build123d dla natywnego cad_model.rs (warsztat 3D).

Uruchamia go cad_model.rs w venvie CAD:
    <JARVO_CAD_PYTHON> -I [-X utf8] cad_model_biblioteka.py <model.py> <komenda.json>

Robi tylko to, czego nie da się zrobić bez build123d: blokuje gniazda, uruchamia skrypt modelu,
sprawdza i zbiera surowe wymiary kształtu oraz eksportuje pliki wskazane przez Rusta.
Protokół: linie JSON na stdout (stage: shape/error/done), komenda eksportu w pliku <komenda.json>.
"""
from __future__ import annotations

import io
import json
import runpy
import socket
import sys
import time
import traceback
from pathlib import Path


class BezSieci(PermissionError):
    pass


def _odmow(*_a, **_k):
    raise BezSieci("warsztat 3D działa bez sieci (model nie łączy się z internetem)")


def zablokuj_siec() -> None:
    socket.socket.connect = _odmow          # type: ignore[method-assign]
    socket.socket.connect_ex = _odmow       # type: ignore[method-assign]
    socket.create_connection = _odmow       # type: ignore[assignment]
    socket.getaddrinfo = _odmow             # type: ignore[assignment]


def _metryki(bd, ksztalt) -> dict:
    bb = ksztalt.bounding_box()
    bryly = ksztalt.solids()
    objetosc = ksztalt.volume
    r = {
        "wymiary_mm": [float(bb.size.X), float(bb.size.Y), float(bb.size.Z)],
        "min_mm": [float(bb.min.X), float(bb.min.Y), float(bb.min.Z)],
        "max_mm": [float(bb.max.X), float(bb.max.Y), float(bb.max.Z)],
        "objetosc_mm3": float(objetosc),
        "pole_mm2": float(ksztalt.area),
        "bryly": len(bryly),
        "sciany": len(ksztalt.faces()),
        "krawedzie": len(ksztalt.edges()),
        "poprawny": bool(ksztalt.is_valid),
    }
    if bryly:
        c = ksztalt.center(bd.CenterOf.MASS) if len(bryly) == 1 else ksztalt.center()
        r["srodek_masy_mm"] = [float(c.X), float(c.Y), float(c.Z)]
    return r


def ksztalt_wyniku(bd, wynik):
    if wynik is None:
        raise ValueError("skrypt modelu nie ustawił zmiennej `wynik` (na końcu: wynik = czesc.part)")
    if isinstance(wynik, (bd.BuildPart, bd.BuildSketch, bd.BuildLine)):
        wynik = wynik.part if isinstance(wynik, bd.BuildPart) else (
            wynik.sketch if isinstance(wynik, bd.BuildSketch) else wynik.line)
    if isinstance(wynik, (list, tuple)):
        if not wynik:
            raise ValueError("`wynik` to pusta lista")
        wynik = bd.Compound(children=[ksztalt_wyniku(bd, w) for w in wynik])
    if not isinstance(wynik, bd.Shape):
        raise ValueError(f"`wynik` ma typ {type(wynik).__name__}, a ma być kształtem build123d (Part, Solid, Compound)")
    return wynik


def _eksportuj(bd, ksztalt, dzieci, polecenie) -> None:
    for zad in polecenie.get("export") or []:
        czesc = zad.get("part")
        k = ksztalt if czesc is None else dzieci[czesc]
        f, p = zad["format"], Path(zad["path"])
        dokl, katowa = zad["tolerance"], zad["angular"]
        if f == "step":
            bd.export_step(k, p)
        elif f == "stl":
            bd.export_stl(k, p, tolerance=dokl, angular_tolerance=katowa)
        elif f == "glb":
            bd.export_gltf(k, str(p), binary=True, linear_deflection=dokl, angular_deflection=katowa)
        elif f == "3mf":
            m = bd.Mesher()
            m.add_shape(k, linear_deflection=dokl, angular_deflection=katowa)
            m.write(str(p))
        else:
            raise ValueError(f"nieznany format {f}")


def main() -> int:
    model = Path(sys.argv[1])
    komenda = Path(sys.argv[2])
    real = sys.stdout
    bufor = io.StringIO()
    wyslano = 0

    def wyslij(wiadomosc: dict) -> None:
        nonlocal wyslano
        tekst = bufor.getvalue()
        wiadomosc["stdout"] = tekst[wyslano:]
        wyslano = len(tekst)
        real.write(json.dumps(wiadomosc, ensure_ascii=False) + "\n")
        real.flush()

    sys.stdout = bufor
    try:
        zablokuj_siec()
        t0 = time.monotonic()
        import build123d as bd
        bd.export_to_pcbway = _odmow
        t1 = time.monotonic()
        sys.path.insert(0, str(model.parent))
        sys.argv = [str(model)]
        try:
            g = runpy.run_path(str(model), run_name="__main__")
            ksztalt = ksztalt_wyniku(bd, g.get("wynik"))
            t2 = time.monotonic()
            metryki = _metryki(bd, ksztalt)
            dzieci = list(getattr(ksztalt, "children", ()) or ())
            if len(dzieci) > 1:
                dane_dzieci = [{"label": str(getattr(c, "label", "") or ""), "metryki": _metryki(bd, c)}
                               for c in dzieci]
            else:
                dane_dzieci = []
            wyslij({"stage": "shape", "metrics": metryki, "parts": dane_dzieci,
                    "times": {"import": t1 - t0, "model": t2 - t1}})
            while not komenda.exists():
                time.sleep(0.005)
            polecenie = json.loads(komenda.read_text(encoding="utf-8"))
            if polecenie.get("export") is not None:
                _eksportuj(bd, ksztalt, dzieci, polecenie)
            wyslij({"stage": "done", "export_time": time.monotonic() - t2})
        except BezSieci as e:
            wyslij({"stage": "error", "network": True, "type": "BezSieci", "text": str(e),
                    "line": None, "code": None})
        except Exception as e:  # noqa: BLE001 - błąd skryptu modelu wraca do Rusta jako raport
            ramki = [f for f in traceback.extract_tb(e.__traceback__) if f.filename == str(model)]
            linia = ramki[-1].lineno if ramki else None
            kod = ramki[-1].line if ramki else None
            wyslij({"stage": "error", "network": False, "type": type(e).__name__, "text": str(e),
                    "line": linia, "code": kod})
        except BaseException:
            sys.stdout = real
            real.write(bufor.getvalue()[wyslano:])
            real.flush()
            raise
        finally:
            sys.stdout = real
    except BaseException:
        sys.stdout = real
        real.write(bufor.getvalue()[wyslano:])
        real.flush()
        raise
    return 0


if __name__ == "__main__":
    sys.exit(main())
