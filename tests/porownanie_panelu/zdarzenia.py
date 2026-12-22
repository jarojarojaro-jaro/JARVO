"""Próba strumienia: klient przerywa po pełnej ramce, potem wraca ze swoim kursorem."""
import asyncio
import json
from urllib.parse import urlsplit


async def asgi(app, http):
    url = urlsplit(http.path)
    zakres = {'type': 'http', 'asgi': {'version': '3.0', 'spec_version': '2.3'}, 'http_version': '1.1',
              'method': 'GET', 'path': url.path, 'raw_path': url.path.encode(), 'query_string': url.query.encode(),
              'headers': [(k.lower().encode(), v.encode('latin1')) for k, v in http.headers.items()],
              'scheme': 'http', 'server': http.server.server_address, 'client': http.client_address}

    async def odbierz():
        await asyncio.to_thread(http.rfile.read, 1)
        return {'type': 'http.disconnect'}

    async def wyslij(m):
        if m['type'] == 'http.response.start':
            http.send_response_only(m['status'])
            http.send_header('Date', http.date_time_string())
            for k, v in m['headers']:
                http.send_header(k.decode('ascii'), v.decode('latin1'))
            http.send_header('Transfer-Encoding', 'chunked')
            http.end_headers()
        elif b := m.get('body'):
            http.wfile.write(f'{len(b):x}\r\n'.encode() + b + b'\r\n')
        elif not m.get('more_body'):
            http.wfile.write(b'0\r\n\r\n')

    http.close_connection = True
    await app(zakres, odbierz, wyslij)


def seria(c, p, wyniki):
    def pobierz(ile, query='', naglowki=None):
        url = p + '/strumien?klient=k_kontrola' + query
        with c.stream('GET', url, headers={'Accept': 'text/event-stream', **(naglowki or {})}) as r:
            assert r.status_code == 200 and r.headers['content-type'].startswith('text/event-stream')
            surowe = bytearray()
            for kawalek in r.iter_raw():
                surowe.extend(kawalek)
                if surowe.count(b'\n\n') >= ile:
                    break
            ramki = surowe.split(b'\n\n')
            assert len(ramki) == ile + 1 and not ramki[-1]
            wyniki.append((r.request, (r.status_code, sorted((k.lower(), v) for k, v in r.headers.raw), bytes(surowe))))
            return [json.loads(ramka.split(b'data: ', 1)[1]) for ramka in ramki[1:-1]]

    hello, = pobierz(2)
    assert hello['kursor'] == hello['epoka'] + '.0'
    c.post(p + '/raporty/przeczytane', json={'do': 500}).raise_for_status()
    _, licznik, kursor = pobierz(4, '&od=stary.7', {'Last-Event-ID': hello['kursor']})
    assert licznik['przeczytane_do'] == 500.0 and kursor == {'kursor': hello['epoka'] + '.1'}
    assert pobierz(3, '&od=inna.0')[1] == {'powod': 'epoka'}
    assert pobierz(3, '&od=zepsuty')[1] == {'powod': 'za_stare'}
    assert pobierz(3, '&od=' + hello['epoka'] + '.2')[1] == {'powod': 'za_stare'}
    c.get(p + '/rozmowy/w_' + '0' * 20 + '1').raise_for_status()
    return hello['epoka']
