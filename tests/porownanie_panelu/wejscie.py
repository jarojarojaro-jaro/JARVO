"""Próba wejścia do panelu wobec prywatnego serwera HTTP/WS na pętli zwrotnej."""
import socket
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Dashboard(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(self, fmt, *args):
        self.server.zadania.append(self.path.split('?')[0])

    def do_GET(self):
        if self.headers.get('Upgrade', '').lower() == 'websocket':
            self.send_response(101)
            self.send_header('Connection', 'Upgrade')
            self.send_header('Upgrade', 'websocket')
            self.send_header('Sec-WebSocket-Accept', 's3pPLMBiTxaQ9kYGzzhZRbK+xOo=')
            self.end_headers()
            self.close_connection = True
            if self.rfile.read(8) == b'\x81\x82\x01\x02\x03\x04ni':
                self.wfile.write(b'\x81\x02ok\x88\x02\x03\xe8')
            return
        self.send_response(200)
        self.send_header('Set-Cookie', 'jeden=1; Path=/')
        self.send_header('Set-Cookie', 'dwa=2; Path=/')
        if self.path == '/jarvo':
            tresc = b'<html><head><script>window.__HERMES_BASE_PATH__="";</script></head></html>'
            self.send_header('Content-Type', 'text/html')
        else:
            tresc = self.path.encode('ascii')
        self.send_header('Content-Length', str(len(tresc)))
        self.end_headers()
        self.wfile.write(tresc)

    def do_POST(self):
        dane = self.rfile.read(int(self.headers['content-length']))
        obce = ('Forwarded', 'X-Real-IP', 'X-Forwarded-Host', 'X-Forwarded-For', 'X-Forwarded-Proto')
        assert not any(h in self.headers for h in obce)
        assert self.headers['host'] == '127.0.0.1:%d' % self.server.server_port
        self.send_response(201)
        self.send_header('Content-Length', str(len(dane)))
        self.end_headers()
        self.wfile.write(dane)


def websocket(port, token, podglad=False):
    sciezka = '/api/plugins/jarvo-hq/podglad/ws' if podglad else '/api/chat/ws'
    with socket.create_connection(('127.0.0.1', port), timeout=5) as s, s.makefile('rb') as f:
        s.sendall((f'GET {sciezka}?token={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n'
                   'Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n'
                   'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n').encode())
        status = int(f.readline().split()[1])
        if status == 101:
            while (linia := f.readline()) != b'\r\n':
                assert linia
            if podglad:
                def ramka():
                    typ, n = f.read(2)
                    assert typ == 0x81 and n <= 126
                    if n == 126:
                        n = int.from_bytes(f.read(2), 'big')
                    return f.read(n)

                pierwsza = ramka()
                maska = b'\x01\x02\x03\x04'
                for dane in (b'{', b'[]', b'{"typ":"ping","t":17}'):
                    s.sendall(bytes([0x81, 0x80 | len(dane)]) + maska +
                              bytes(b ^ maska[i % 4] for i, b in enumerate(dane)))
                return pierwsza + b'\n' + ramka()
            s.sendall(b'\x81\x82\x01\x02\x03\x04ni')
            assert f.read(8) == b'\x81\x02ok\x88\x02\x03\xe8'
        return status


def sprawdz(serwer, panel, env, katalog, archiwum):
    with ThreadingHTTPServer(('127.0.0.1', 0), Dashboard) as hermes:
        hermes.zadania = []
        threading.Thread(target=hermes.serve_forever, daemon=True).start()
        srodowisko = dict(env, JARVO_HERMES_PORT=str(hermes.server_port), JARVO_E2E='0')
        port = int(env['JARVO_PANEL_PORT'])
        url = '/api/plugins/jarvo-hq/karty'
        with serwer([str(panel)], srodowisko, katalog) as (c, wyniki):
            assert c.get(url, headers={'Host': 'obca.example'}).status_code == 400
            assert c.get(url, headers={'Origin': 'http://127.0.0.1:9120'}).status_code == 403
            assert c.get(url, headers={'X-Jarvo-Silnik': '0'}).status_code == 403
            for sciezka in (url, '/api/chat', url + '/..%2F..%2F..%2F..%2Fjarvo'):
                r = c.build_request('GET', sciezka)
                del r.headers['X-Hermes-Session-Token']
                assert c.send(r).status_code == 401
            assert c.get(url).status_code == 200
            assert c.get('/api/plugins/jarvo-hq/nieznana').status_code == 404
            assert websocket(port, 'zly') == 403
            assert websocket(port, 'zly', True) == 403
            wzor = subprocess.check_output([sys.executable, '-c', '''
import asyncio, time, podglad_zywo as p
import sys
sys.stdout.reconfigure(newline=chr(10))
stan = asyncio.run(p.Podglad.z_otoczenia().urzadzenia())
print(p.tekst(typ="witaj", czas=time.time()*1000, **stan))
print(p.tekst(typ="pong", t=17, s=time.time()*1000), end="")
'''], env=env, cwd=archiwum / 'hq/plugin')
            wynik = websocket(port, env['JARVO_PANEL_KEY'], True)
            assert wynik == wzor, (wynik, wzor)
            assert not hermes.zadania
            r = c.get('/jarvo')
            assert env['JARVO_PANEL_KEY'] in r.text and 'window.__HERMES_SESSION_TOKEN__' in r.text
            assert r.headers.get_list('set-cookie') == ['jeden=1; Path=/', 'dwa=2; Path=/']
            cel = '/api/echo?a=%2F&a=2'
            assert c.get(cel).content == cel.encode()
            r = c.post('/api/echo', headers={'Forwarded': 'host=zly', 'X-Forwarded-For': 'obcy'}, content=b'\x00\xff')
            assert (r.status_code, r.content) == (201, b'\x00\xff')
            assert websocket(port, env['JARVO_PANEL_KEY']) == 101
        assert wyniki[-1][1][0] == 0 and not wyniki[-1][1][2]
        with serwer([str(panel)], dict(srodowisko, JARVO_PANEL_PROBA='1'), katalog) as (c, wyniki):
            cel = '/api/plugins/jarvo-hq/nieznana'
            assert c.get(cel).text == cel
            assert c.get(url).status_code == 200
        assert wyniki[-1][1][0] == 0 and wyniki[-1][1][2] == b'1\n'
        hermes.shutdown()
    print('Wejście: Host, Origin, sesja, HTTP i WS, licznik przekazań OK')
