"""Wzorzec bramki z siec.py. Te same bajty ciastek, klient, zegar i fikcyjne dane po obu stronach."""
import asyncio
import json
import random
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(sys.argv[1]) / 'hq/plugin'))
import siec as s


async def lokalny(scope, receive, send):
    if scope['type'] == 'websocket':
        await send({'type': 'websocket.accept'})
    else:
        await send({'type': 'http.response.start', 'status': 200,
                    'headers': [(b'content-type', b'application/json'), (b'content-length', b'11')]})
        await send({'type': 'http.response.body', 'body': b'{"ok":true}'})


async def odpowiedz(bramka, zad):
    wynik = {'naglowki': [], 'cialo': ''}

    async def odbierz():
        return {'type': 'http.request', 'body': zad['cialo'].encode(), 'more_body': False}

    async def wyslij(m):
        if m['type'] == 'http.response.start':
            wynik['status'] = m['status']
            wynik['naglowki'] = sorted((k.decode().lower(), v.decode()) for k, v in m['headers'])
        elif m['type'] == 'http.response.body':
            wynik['cialo'] += m['body'].decode()
        elif m['type'] == 'websocket.accept':
            wynik['status'] = 101
        elif m['type'] == 'websocket.close':
            wynik['status'] = 403
        else:
            raise AssertionError(m['type'])

    await bramka({'type': 'websocket' if zad['ws'] else 'http', 'method': zad['metoda'], 'path': zad['sciezka'],
                  'query_string': zad['zapytanie'].encode(), 'client': (zad['klient'], 51000), 'scheme': 'http',
                  'headers': [(k.encode(), v.encode()) for k, v in zad['naglowki']]}, odbierz, wyslij)
    return wynik


async def generuj(plik, dom):
    def wpis(typ, dane, oczekiwane):
        print(json.dumps(dict(typ=typ, dane=dane, oczekiwane=oczekiwane), ensure_ascii=False), file=plik)

    sc = s.Sciezki(dom / 'jarvo')
    sc.sekret.parent.mkdir(parents=True)
    sc.klucze.mkdir(parents=True)
    sekret = bytes(range(32)).hex()
    sc.sekret.write_text(sekret + '\n')
    kod = 'JRV-ABCD-EFGH-JKMN'
    (sc.klucze / s.skrot(kod)).write_text(json.dumps({'wygasa': 4102444800}))
    hosty = ['192.0.2.9', 'host.example.test']
    adres = '127.0.0.1:9119'
    sesje = s.Sesje(sc)
    bramka = s.Bramka(lokalny, sesje, set(hosty), adres)
    sesja = sesje.nowa()
    rng = random.Random(261222)
    for _ in range(60):
        host = rng.choice(hosty + ['[::1]', 'localhost', 'obca.test', '', 'user@host.example.test'])
        host += rng.choice(['', ':9119', ':80', ':999999', ' '])
        origin = rng.choice(['https://', 'http://', 'file://', '']) + host
        wpis('nazwa_hosta', host, s.nazwa_hosta(host))
        wpis('origin_dobry', dict(origin=origin, hosty=hosty), bramka._origin_dobry(origin))
        p = rng.choice(['/api/', '/jarvo', '/auth/', '/login', '/', '//', '/app/']) + rng.choice(['', 'c', 'Łódź', 'e\u0301'])
        q = rng.choice(['', 'tekst=Łódź', 'a=1&b=2'])
        wpis('bezpieczny_next', dict(sciezka=p, zapytanie=q), s.bezpieczny_next(p, q))
        wpis('publiczna', p, s.publiczna(p))
    wpis('skasuj_ciastka', None, [(k.decode(), v.decode()) for k, v in s.skasuj_ciastka()])
    zadania = []

    def dodaj(p, metoda='GET', tekst='', host=hosty[0], origin=None, cookie=None, ws=False):
        naglowki = [('host', host)]
        if origin:
            naglowki.append(('origin', origin))
        if cookie:
            naglowki.append(('cookie', cookie))
        zadania.append(dict(sciezka=p, metoda=metoda, cialo=tekst, klient='192.0.2.10', ws=ws,
                            zapytanie='', naglowki=naglowki))

    dodaj('/jarvo')
    dodaj('/api/sessions')
    dodaj('/api/sessions', host='obcy.example.test')
    dodaj('/api/sessions', origin='https://obcy.example.test')
    dodaj('/api/chat/ws', ws=True)
    dodaj('/auth/password-login', 'POST', '{')
    for _ in range(12):
        dodaj('/auth/password-login', 'POST', json.dumps({'password': kod, 'next': '/jarvo'}))
    dodaj('/api/sessions', cookie=f"{s.CIASTKO_AT}={sesja['at']}")
    dodaj('/api/sessions', cookie=f"{s.CIASTKO_RT}={sesja['rt']}")
    dodaj('/api/chat/ws', ws=True, cookie=f"{s.CIASTKO_AT}={sesja['at']}")
    dodaj('/auth/logout', 'POST')
    dane = dict(sekret=sekret, klucze=[dict(kod=kod, wygasa=4102444800)], hosty=hosty, lokalny=adres,
                https='', zadania=zadania)
    wpis('bramka', dane, [await odpowiedz(bramka, z) for z in zadania])


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp, Path(sys.argv[2]).open('x') as plik:
        asyncio.run(generuj(plik, Path(tmp)))
