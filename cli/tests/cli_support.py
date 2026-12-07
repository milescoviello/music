"""Shared helpers for the CLI tests: a mocked SonicClient and a CliRunner.  Not a test module (no test_ prefix)."""

from __future__ import annotations

from unittest.mock import create_autospec

from typer.testing import CliRunner

from music_cli import commands
from music_cli.api import SonicClient
from music_cli.models import Album, Artist, Device, Playlist, SearchResults, Song


def song(id: str = "s1", title: str = "Fake Song", artist: str = "Nobody", album: str = "Nowhere",
         duration: int = 200) -> Song:
    return Song(id=id, title=title, artist=artist, album=album, duration=duration)


def device(id: str = "d1", name: str = "test phone", playing: bool = True, volume: int = 40,
           song_obj: Song | None = None, elapsed: float = 0.0) -> Device:
    return Device(id=id, name=name, kind="iphone", online=True, playing=playing, song=song_obj,
                  elapsed=elapsed, volume=volume)


def now_playing(playing: bool = True, position: int = 0, elapsed: float = 0.0, queue: list[Song] | None = None,
                dev: Device | None = None):
    from music_cli.models import NowPlaying
    return NowPlaying(playing=playing, device=dev, queue=queue if queue is not None else [song()],
                      position=position, elapsed=elapsed)


def results(songs: list[Song] | None = None, albums: list[Album] | None = None,
            artists: list[Artist] | None = None) -> SearchResults:
    return SearchResults(songs=songs or [], albums=albums or [], artists=artists or [])


def mock_client() -> SonicClient:
    """A SonicClient shaped like the real one; every method returns a MagicMock until a test sets it."""
    return create_autospec(SonicClient, instance=True)


def patched(monkeypatch, client: SonicClient) -> SonicClient:
    """Make every command use `client` instead of building one from the config file."""
    monkeypatch.setattr(commands, "client_from_config", lambda: client)
    return client


def runner() -> CliRunner:
    return CliRunner()


def playlist_obj(id: str = "pl1", name: str = "Road trip", songs: list[Song] | None = None) -> Playlist:
    return Playlist(id=id, name=name, song_count=len(songs or []), songs=songs or [])