"""Messages the TUI's workers post back to the app and panes (never cross threads otherwise).

OWNER: the TUI agent (qwen/cli-tui).
"""

from __future__ import annotations

from typing import Any

from textual.message import Message

from ..models import Device, Event, Lyrics, NowPlaying, SearchResults


class StatusMessage(Message):
    """A line for the status bar: a server error, or a note about reconnecting."""

    def __init__(self, text: str) -> None:
        self.text = text
        super().__init__()


class NowData(Message):
    """A fresh `client.now()` arrived."""

    def __init__(self, now: NowPlaying) -> None:
        self.now = now
        super().__init__()


class EventData(Message):
    """One event from `client.events()`."""

    def __init__(self, event: Event) -> None:
        self.event = event
        super().__init__()


class StreamLost(Message):
    """The events stream ended or failed; the app will reconnect."""

    def __init__(self, reason: str) -> None:
        self.reason = reason
        super().__init__()


class SearchDone(Message):
    """`client.search()` returned."""

    def __init__(self, query: str, results: SearchResults) -> None:
        self.query = query
        self.results = results
        super().__init__()


class LyricsGot(Message):
    """`client.lyrics()` returned (lyrics None when the song has none)."""

    def __init__(self, song_id: str, lyrics: Lyrics | None) -> None:
        self.song_id = song_id
        self.lyrics = lyrics
        super().__init__()


class DevicesLoaded(Message):
    """`client.devices()` returned."""

    def __init__(self, devices: list[Device]) -> None:
        self.devices = devices
        super().__init__()


class LibraryItems(Message):
    """What a library loader fetched: a key ("artists", an artist id, ...) and the nodes to show."""

    def __init__(self, key: str, nodes: list[tuple[str, str, Any]]) -> None:
        self.key = key
        self.nodes = nodes
        super().__init__()