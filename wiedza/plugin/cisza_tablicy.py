"""Połączenie z bazą zadań i filtrem odpowiedzi należą do Hermesa."""
from jarvo.wtyczki import wiedza


def zdarzenie(tablica, task_id):
    from hermes_cli import kanban_db_connect
    with kanban_db_connect.connect_closing(board=tablica) as conn:
        wiersz = conn.execute("SELECT payload FROM task_events WHERE task_id = ? AND kind = 'blocked' "
                              "ORDER BY id DESC LIMIT 1", (task_id,)).fetchone()
        return wiersz[0] if wiersz else None


def cisza(tekst):
    try:
        from gateway.response_filters import is_autonomous_silence_response
    except ImportError:
        return None
    return is_autonomous_silence_response(tekst)


def blokada_z_budzenia(tekst):
    wynik = wiedza({}, 'hak', nazwa='blokada_z_budzenia', args={'tekst': tekst})
    return tuple(wynik) if wynik is not None else None


def przed_tura(session_id='', turn_id='', user_message=None, **_):
    return wiedza({'zdarzenie_blokady': zdarzenie}, 'hak', nazwa='przed_tura',
                  args=dict(session_id=session_id, turn_id=turn_id, user_message=user_message))


def po_odpowiedzi(response_text=None, session_id='', turn_id='', **_):
    return wiedza({'is_autonomous_silence_response': cisza}, 'hak', nazwa='po_odpowiedzi',
                  args=dict(session_id=session_id, turn_id=turn_id, response_text=response_text))
