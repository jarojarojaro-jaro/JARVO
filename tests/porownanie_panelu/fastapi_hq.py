"""Adapter HTTP/1.1 do oryginalnego routera z archiwum, bez startu bramy i zadań w tle."""
import asyncio
import os
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from types import SimpleNamespace

from fastapi import APIRouter, FastAPI
import httpx
import zdarzenia
import montaz
import zasoby

sys.path.insert(0, str(Path(sys.argv[1]) / 'hq/plugin'))
import agenci
import brama
import budzenia
import kontekst
import komendy
import klucze_omp
import omp_sesje
import obserwator
import scalanie
import wzmianki
import czytnik
import hq_core
import karty
import ochrona
import os_floty
import raporty
import rozmowcy
import rozmowy
import strumien
import przebiegi
import silnik
import trasy_rozmow

home = Path(os.environ['HERMES_HOME'])
stan = home / 'jarvo/state'
flota = agenci.Agenci(home / 'plugins/jarvo-hq/dashboard/fleet.json', stan / 'agenci.json')
moduly = SimpleNamespace(hq_core=hq_core, ochrona=ochrona, przebiegi=przebiegi, silnik=silnik, karty=karty)
moduly.brama, moduly.omp_sesje, moduly.komendy = brama, omp_sesje, komendy
moduly.czytnik = czytnik
hub = strumien.Hub()
if len(sys.argv) > 2:
    hub.epoka = sys.argv[2]  # Dokładnie ten sam losowy identyfikator startu co w drugiej instalacji.
elif os.environ.get('POROWNANIE_EPOKA'):
    hub.epoka = os.environ['POROWNANIE_EPOKA']
if os.environ.get('ZEGAR_PROBY'):
    import uuid as _uuid
    _uuid4_oryginal = _uuid.uuid4
    _jid_n = [0]
    _login_n = [0]
    def _uuid4_proby():
        f = sys._getframe(1)
        plik = f.f_code.co_filename.replace('\\', '/')
        if plik.endswith('/hq/plugin/plugin_api.py') and f.f_lineno in (1262, 1314, 1511, 1663):
            n = _jid_n[0]
            _jid_n[0] += 1
            return SimpleNamespace(hex=f'{n:012x}' + '0' * 20)
        if plik.endswith('/hq/plugin/klucze_omp.py') and f.f_lineno == 366:
            n = _login_n[0]
            _login_n[0] += 1
            return SimpleNamespace(hex=f'{n:016x}' + '0' * 16)
        return _uuid4_oryginal()
    _uuid.uuid4 = _uuid4_proby
if los := os.environ.get('POROWNANIE_LOS'):
    # Zgodna losowość dla rozmowy utworzonej po HTTP. Algorytm i zegar pozostają z wyroczni.
    losy = iter(los.split(','))
    def token_hex(n):
        wynik = next(losy)
        assert len(wynik) == 2 * n
        return wynik
    rozmowy.secrets = SimpleNamespace(token_hex=token_hex)
db = rozmowy.Rozmowy(stan / 'rozmowy.db')
serwis = rozmowcy.Serwis(db=db, agenci=flota, hub=hub, dane=home)
moduly.rozmowy, moduly.scalanie, moduly.budzenia = rozmowy, scalanie, budzenia
moduly.obserwator, moduly.wzmianki, moduly.kontekst = obserwator, wzmianki, kontekst
sil = silnik.Silnik(moduly=moduly, home=home, jarvo_dir=home / 'jarvo', api_base=os.environ['JARVO_HQ_API_BASE'],
                    agenci=flota, hub=hub, obserwator=False)
sil.brama = brama.KlientBramy(sil.api_base, brama.Klucze(home))
sil.stan = 'ok'
sil.db, sil.rozmowcy = db, serwis
sil.rejestr = przebiegi.Rejestr(db, sil.brama, hub, czytnik=sil.czytnik, agenci=flota, kontekst=kontekst,
                                scalanie=scalanie, budzenia=budzenia, cialo=brama.cialo, cialo_sha=brama.cialo_sha,
                                blad_bramy=brama.BladBramy, utajnij=ochrona.utajnij, etykieta=hq_core.tool_label)
sil.rejestr.limit = sil.limit
sil.wykonaj = lambda coro: coro
router = APIRouter(route_class=ochrona.Trasa)
trasy_rozmow.dolacz(router, m=moduly, silnik=lambda: sil, hub=hub, agenci=flota, inbox=home / 'jarvo/inbox')
raporty.dolacz(router, archiwum=raporty.Archiwum(home, stan / 'raporty.db', utajnij=ochrona.utajnij), hub=hub)
os_floty.dolacz(router, plik=stan / 'os-floty.db')
komendy.dolacz(router, m=moduly, trasy=trasy_rozmow, silnik=lambda: sil, agenci=flota, hub=hub)
klucze_omp.dolacz(router, trasy=trasy_rozmow, omp=omp_sesje, dane=home, utajnij=ochrona.utajnij)
sil.wykonaj_fn = asyncio.to_thread
zasoby.dolacz(Path(sys.argv[1]), router, home, sil, hub, moduly)
montaz.dolacz(Path(sys.argv[1]), router, home)
app = FastAPI()
app.include_router(router, prefix='/api/plugins/jarvo-hq')
import importlib.util
_spec = importlib.util.spec_from_file_location(
    'jarvo_wiedza_dashboard_api', str(Path(sys.argv[1]) / 'wiedza/plugin/dashboard/plugin_api.py'))
_wiedza_api = importlib.util.module_from_spec(_spec)
sys.modules['jarvo_wiedza_dashboard_api'] = _wiedza_api
_spec.loader.exec_module(_wiedza_api)
app.include_router(_wiedza_api.router, prefix='/api/plugins/jarvo-wiedza')


class HTTP(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    disable_nagle_algorithm = True

    def obsluz(self):
        sil.dziala = lambda: self.headers.get('x-jarvo-silnik') != '0'
        if self.headers.get('Accept') == 'text/event-stream':
            return petla.run(zdarzenia.asgi(app, self))
        req = klient.build_request(self.command, self.path, headers=list(self.headers.items()),
                                   content=self.rfile.read(int(self.headers.get('content-length', 0))))
        r = petla.run(klient.send(req, stream=True))
        async def surowe():
            return b''.join([d async for d in r.aiter_raw()])
        dane = petla.run(surowe())
        self.send_response_only(r.status_code)
        self.send_header('Date', self.date_time_string())
        for k, v in r.headers.multi_items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != 'HEAD':
            self.wfile.write(dane)

    do_GET = do_POST = do_DELETE = do_PATCH = do_HEAD = do_PUT = obsluz


with asyncio.Runner() as petla, HTTPServer(('127.0.0.1', int(os.environ['JARVO_PANEL_PORT'])), HTTP) as serwer:
    klient = httpx.AsyncClient(transport=httpx.ASGITransport(app=app), base_url='http://127.0.0.1')
    sys.stdout.buffer.write(('%s:%s\n' % serwer.server_address).encode())
    sys.stdout.buffer.flush()
    threading.Thread(target=lambda: (sys.stdin.buffer.read(), serwer.shutdown()), daemon=True).start()
    serwer.serve_forever(poll_interval=0.02)
    petla.run(klient.aclose())
    db.zamknij()
