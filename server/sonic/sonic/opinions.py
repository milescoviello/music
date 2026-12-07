"""His own word on the music, shared between devices: a score from 0 to 10 in tenths for
a song, an album or an artist, a pick of the better of two songs, a note.

The log is the taste log's (`TasteStore`) with kinds of its own: each app posts what was
said on it and reads what was said on the others, by a sequence number that only grows,
and folds the lot up itself. Navidrome keeps whole stars only, so the stars a score rounds
to are the app's to set there, as before.

`rated` is the other half: what already has stars in Navidrome, for the app to start from
-- old stars are a starting guess at a score until picks place a song."""

from __future__ import annotations

import sqlite3

#: score, note, pick, and unpick (a pick taken back).
KINDS = ("score", "note", "pick", "unpick")
#: A note can run to a few paragraphs; a pick carries two songs.
EVENT_BYTES = 32 * 1024

_KIND = {"media_file": "song", "album": "album", "artist": "artist"}


def rated(connection: sqlite3.Connection, user: str = "") -> list[dict]:
    """Every song, album and artist with stars, with what the app shows of it."""
    found = []
    rows = connection.execute(
        """select a.item_type, a.item_id, max(a.rating) as rating
           from annotation a join user u on u.id = a.user_id
           where a.rating > 0 and (? = '' or u.user_name = ?)
           group by a.item_type, a.item_id""",
        (user, user),
    ).fetchall()
    for item_type, item_id, rating in rows:
        about = _KIND.get(item_type)
        if about is None:
            continue
        item = {"about": about, "id": item_id, "stars": int(rating)}
        if about == "song":
            row = connection.execute(
                "select title, artist, album, album_id, artist_id, duration from media_file where id = ?",
                (item_id,),
            ).fetchone()
            if row is None:
                continue
            item.update(title=row[0], artist=row[1], album=row[2], albumID=row[3], artistID=row[4],
                        coverArt=row[3] and f"al-{row[3]}", duration=int(row[5] or 0))
        elif about == "album":
            row = connection.execute("select name, album_artist, album_artist_id from album where id = ?",
                                     (item_id,)).fetchone()
            if row is None:
                continue
            item.update(title=row[0], artist=row[1], artistID=row[2], coverArt=f"al-{item_id}")
        else:
            row = connection.execute("select name from artist where id = ?", (item_id,)).fetchone()
            if row is None:
                continue
            item.update(title=row[0], coverArt=f"ar-{item_id}")
        found.append(item)
    return found
