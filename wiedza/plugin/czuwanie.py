"""Rejestracja haków cyklu zapytania i harmonogramu w Hermesie."""
import logging
import sys

from jarvo.wtyczki import wiedza

logger = logging.getLogger(__name__)
ZNACZNIK_RUTYN = '_jarvo_rutyny_po_wybudzeniu'


def przed_zapytaniem(api_request_id='', **_):
    wiedza({}, 'hak', nazwa='przed_zapytaniem', args={'api_request_id': api_request_id})


def po_zapytaniu(api_request_id='', **_):
    wiedza({}, 'hak', nazwa='po_zapytaniu', args={'api_request_id': api_request_id})


def rutyny_po_wybudzeniu(modul=None):
    if sys.platform != 'darwin':
        return False
    if modul is None:
        from cron import scheduler as modul
    oryg = getattr(modul, 'get_due_jobs', None)
    if not callable(oryg) or getattr(oryg, ZNACZNIK_RUTYN, False):
        return False

    def zalegle(*args, **kw):
        if wiedza({}, 'hak', nazwa='rutyny_czekaja', args={}):
            return []
        return oryg(*args, **kw)

    setattr(zalegle, ZNACZNIK_RUTYN, True)
    modul.get_due_jobs = zalegle
    return True


def zarejestruj(ctx):
    for hak, funkcja in (('pre_api_request', przed_zapytaniem), ('post_api_request', po_zapytaniu),
                         ('api_request_error', po_zapytaniu)):
        ctx.register_hook(hak, funkcja)
    try:
        if rutyny_po_wybudzeniu():
            logger.info('jarvo: rutyny na Macu ruszają po pełnym wybudzeniu, nie w ciemnym wybudzeniu w tle')
    except Exception as e:
        logger.debug('jarvo: rutyny po wybudzeniu nieaktywne: %s', e)
