"""Typy parametrów i wyników generatora mapy Jarva."""
from __future__ import annotations

import os
import sys
from pathlib import Path

_repo = os.environ.get('JARVO_REPO') or str(Path(__file__).resolve().parents[1])
if _repo not in sys.path:
    sys.path.append(_repo)
from jarvo.wtyczki import wiedza


def _mapa(nazwa, **args):
    return wiedza({}, 'mapa.' + nazwa, **args)


SEKCJE = tuple(_mapa('SEKCJE'))
TYTUL = _mapa('TYTUL')
ZNAKOW_NA_TOKEN = _mapa('ZNAKOW_NA_TOKEN')


def tokeny(tekst):
    return _mapa('tokeny', tekst=tekst)


def sekcje(tekst):
    return _mapa('sekcje', tekst=tekst)


def zloz(mapa_repo, mapa_nakladka):
    return [tuple(para) for para in _mapa('zloz', mapa_repo=mapa_repo, mapa_nakladka=mapa_nakladka)]


def czas_po_polsku(kiedy):
    return _mapa('czas_po_polsku', kiedy=kiedy)


def render_harmonogram(cron, timery=None, zwarty=False):
    return _mapa('render_harmonogram', cron=cron, timery=timery, zwarty=zwarty)


def render_sciezki(sciezki, zwarty=False):
    return _mapa('render_sciezki', sciezki=sciezki, zwarty=zwarty)


def render_agenci(agenci):
    return _mapa('render_agenci', agenci=agenci)


def render_skille(agenci):
    return _mapa('render_skille', agenci=agenci)


def render_arsenal(arsenal):
    return _mapa('render_arsenal', arsenal=arsenal)


def notatka(mapa_repo, mapa_nakladka, gen, zrodla=None, tytul=TYTUL):
    return _mapa('notatka', mapa_repo=mapa_repo, mapa_nakladka=mapa_nakladka, gen=gen, zrodla=zrodla, tytul=tytul)


def rdzen(mapa_repo, mapa_nakladka, cron, sciezki):
    return _mapa('rdzen', mapa_repo=mapa_repo, mapa_nakladka=mapa_nakladka, cron=cron, sciezki=sciezki)


def zadania_cron_profili(profile):
    return _mapa('zadania_cron_profili', profile=str(profile))


def timery_systemd(katalog_user=None):
    return _mapa('timery_systemd', katalog_user=str(katalog_user) if katalog_user is not None else None)
