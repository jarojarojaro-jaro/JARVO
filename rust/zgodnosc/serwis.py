"""Przypadki z test_natywne_cli i test_natywne_nadzorca na własnym panelu HTTP i procesie Hermesa."""
import json
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread


class Panel(BaseHTTPRequestHandler):
    def do_GET(self):
        dane = self.server.dane
        self.send_response(200 if self.path == '/api/status' else 404)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(dane)))
        self.end_headers()
        self.wfile.write(dane)

    def log_message(self, format, *args):
        pass


def przypadki():
    stop = {'root/stan/zatrzymany.json': b'{"wersja":1,"kiedy":"2026-10-25T10:00:00","powod":"jarvo down"}'}
    for argv in (['down'], ['serwis', '--stop'], ['serwis', '--status'], ['serwis', '--restart', 'brama'],
                 ['serwis', '--status', '-v'], ['serwis', '--status', '--stop'], ['serwis', '--restart'],
                 ['autostart', 'on'], ['autostart', 'off'], ['autostart', 'status'], ['chat'], ['panel']):
        yield argv, {}
    for argv in (['down'], ['serwis'], ['serwis', '--status'], ['serwis', '--stop'], ['serwis', '--restart', 'panel']):
        yield argv, stop
    zainstalowana = {'root/program/current.json': b'{"app":"app","hermes":"checkout"}',
                    'root/dane/profiles/jarvo/config.yaml': b'{}', **stop}
    hermes = b'''#!/bin/sh
printf '%s\\n' "$@" "$JARVO_TRYB_ZGOD" "$HERMES_HOME" "$JARVO_FOLDER_PROJEKTU" "$HERMES_WRITE_SAFE_ROOT" "$HERMES_DISABLE_LAZY_INSTALLS" "$HERMES_YOLO_MODE"
exit 7
'''
    for argv in ([], ['--tryb', 'pelny', '--resume', 'abc'], ['chat', '--profil', 'web'],
                 ['chat', '--tryb', 'pytaj', '--profil', 'default', '--', '-q', 'hej'],
                 ['chat', '--tryb', 'pelny', '--profil', 'jarvo']):
        yield argv, {**zainstalowana, 'checkout/.venv/bin/python': hermes}
    with HTTPServer(('127.0.0.1', 0), Panel) as panel:
        watek = Thread(target=panel.serve_forever, kwargs={'poll_interval': 0.05})
        watek.start()
        try:
            ustawienia = {'JARVO_PANEL_PORT': str(panel.server_port)}
            pliki = {**zainstalowana, 'root/stan/ustawienia.json': json.dumps(ustawienia).encode()}
            for dom in ('@KATALOG@/root/dane', '/inny'):
                for argv in (['up'], ['panel', '--bez-przegladarki'], ['status', '--json']):
                    def panel_dla(kat, dom=dom):
                        panel.dane = json.dumps({'version': '0.21.5', 'hermes_home': dom.replace('@KATALOG@', str(kat)),
                                                 'auth_required': False}).encode()
                        return pliki
                    yield argv, panel_dla
        finally:
            panel.shutdown()
            watek.join()
