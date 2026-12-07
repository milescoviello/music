"""SonicClient against respx: every method's URL, method, query and body, the parsing, and the errors.
Fake data is made up (no real library titles)."""

import json

import httpx
import pytest
import respx

from music_cli.api import SonicClient, SonicError
from music_cli.models import Device, Event, Lyrics, NowPlaying, SearchResults, Song

SERVER = "http://music.test"
KEY = "smk_fake_key"

SONG = {"id": "s1", "title": "Silver Ferry", "artist": "The Paper Lamps", "album": "Harbour Lights",
        "albumId": "al1", "artistId": "ar1", "duration": 214, "track": 3, "year": 2019,
        "coverArt": "cover-1", "suffix": "flac", "bitRate": 1103}


@pytest.fixture()
def client():
    return SonicClient(SERVER, KEY)


def test_auth_header_on_every_call(client):
    with respx.mock:
        route = respx.get(f"{SERVER}/v2/me").mock(return_value=httpx.Response(200, json={"name": "cli"}))
        assert client.me() == {"name": "cli"}
        assert route.calls.last.request.headers["Authorization"] == f"Bearer {KEY}"
    assert client.auth_headers() == {"Authorization": f"Bearer {KEY}"}


def test_trailing_slash_on_server_is_tolerated():
    with respx.mock:
        route = respx.get(f"{SERVER}/v2/me").mock(return_value=httpx.Response(200, json={}))
        SonicClient(SERVER + "/", KEY).me()
        assert route.called


def test_status_and_stats_pass_their_json_through(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/status").mock(return_value=httpx.Response(200, json={"server": "music-server/2"}))
        respx.get(f"{SERVER}/v2/stats").mock(return_value=httpx.Response(200, json={"plays": 3}))
        assert client.status() == {"server": "music-server/2"}
        assert client.stats() == {"plays": 3}


def test_error_uses_the_servers_message(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/me").mock(
            return_value=httpx.Response(403, json={"error": "this key cannot do that"}))
        with pytest.raises(SonicError) as error:
            client.me()
    assert error.value.status == 403
    assert error.value.message == "this key cannot do that"


def test_error_falls_back_to_detail_then_text(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/me").mock(return_value=httpx.Response(400, json={"detail": "q is needed"}))
        with pytest.raises(SonicError, match="q is needed"):
            client.me()
        respx.get(f"{SERVER}/v2/me").mock(return_value=httpx.Response(502, text="upstream blew up"))
        with pytest.raises(SonicError) as error:
            client.me()
    assert error.value.status == 502 and "upstream" in error.value.message


def test_connection_failure_is_status_zero(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/me").mock(side_effect=httpx.ConnectError("no route to host"))
        with pytest.raises(SonicError) as error:
            client.me()
    assert error.value.status == 0
    assert error.value.message.startswith(f"cannot reach {SERVER}:")


def test_now_parses_the_session(client):
    body = {"playing": True,
            "device": {"id": "d1", "name": "Desk", "kind": "linux", "online": True, "playing": True,
                       "song": {"id": "s1", "title": "Silver Ferry"}, "elapsed": 12.0, "volume": 70},
            "session": {"isPlaying": True, "elapsed": 12.0,
                        "queue": {"position": 0, "repeatMode": "off", "songs": [SONG]}}}
    with respx.mock:
        respx.get(f"{SERVER}/v2/now").mock(return_value=httpx.Response(200, json=body))
        now = client.now()
    assert isinstance(now, NowPlaying) and now.playing
    assert now.device is not None and now.device.id == "d1"
    assert [s.id for s in now.queue] == ["s1"] and now.position == 0


def test_devices_lists_items(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/devices").mock(return_value=httpx.Response(
            200, json={"items": [{"id": "d1", "name": "Desk", "online": True}], "active": "d1"}))
        devices = client.devices()
    assert isinstance(devices[0], Device) and devices[0].id == "d1"


def test_search_sends_q_and_the_song_count(client):
    with respx.mock:
        route = respx.get(f"{SERVER}/v2/search").mock(return_value=httpx.Response(
            200, json={"songs": [SONG], "albums": [], "artists": []}))
        results = client.search("paper lamps", limit=5)
    assert route.calls.last.request.url.params["q"] == "paper lamps"
    assert route.calls.last.request.url.params["songs"] == "5"
    assert isinstance(results, SearchResults) and [s.id for s in results.songs] == ["s1"]


def test_song_and_album_and_artist_details(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/songs/s1").mock(return_value=httpx.Response(200, json=SONG))
        respx.get(f"{SERVER}/v2/albums/al1").mock(return_value=httpx.Response(
            200, json={"id": "al1", "name": "Harbour Lights", "songCount": 1, "song": [SONG]}))
        respx.get(f"{SERVER}/v2/artists/ar1").mock(return_value=httpx.Response(
            200, json={"id": "ar1", "name": "The Paper Lamps", "album": [{"id": "al1", "name": "Harbour Lights"}]}))
        assert client.song("s1").title == "Silver Ferry"
        album = client.album("al1")
        assert album.song_count == 1 and [s.id for s in album.songs] == ["s1"]
        artist = client.artist("ar1")
        assert [a.id for a in artist.albums] == ["al1"]


def test_albums_maps_sort_to_type_and_sends_size_offset(client):
    with respx.mock:
        route = respx.get(f"{SERVER}/v2/albums").mock(return_value=httpx.Response(
            200, json={"items": [{"id": "al1", "name": "Harbour Lights"}]}))
        albums = client.albums(sort="random", limit=10, offset=20)
    url = route.calls.last.request.url
    assert url.params["type"] == "random" and url.params["size"] == "10" and url.params["offset"] == "20"
    assert [a.id for a in albums] == ["al1"]


def test_artists_and_playlists_lists(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/artists").mock(return_value=httpx.Response(
            200, json={"items": [{"id": "ar1", "name": "The Paper Lamps"}]}))
        respx.get(f"{SERVER}/v2/playlists").mock(return_value=httpx.Response(
            200, json={"items": [{"id": "pl1", "name": "For Rain", "songCount": 2}]}))
        respx.get(f"{SERVER}/v2/playlists/pl1").mock(return_value=httpx.Response(
            200, json={"id": "pl1", "name": "For Rain", "entry": [SONG]}))
        assert client.artists()[0].name == "The Paper Lamps"
        playlists = client.playlists()
        assert playlists[0].song_count == 2
        assert [s.id for s in client.playlist("pl1").songs] == ["s1"]


def test_queue_reads_the_session_the_server_answers_with(client):
    session = {"isPlaying": True, "elapsed": 3.0,
               "queue": {"position": 2, "repeatMode": "all",
                         "songs": [{"id": "s0", "title": "Harbour Line"}, SONG]}}
    with respx.mock:
        respx.get(f"{SERVER}/v2/queue").mock(return_value=httpx.Response(200, json=session))
        now = client.queue()
    assert now.playing and now.position == 2 and now.repeat_mode == "all"
    assert [s.id for s in now.queue] == ["s0", "s1"]


def test_starred_returns_songs_and_the_limit_cuts(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/starred").mock(return_value=httpx.Response(
            200, json={"songs": [SONG, {**SONG, "id": "s2", "title": "Night Waves"}]}))
        assert [s.id for s in client.starred(limit=1)] == ["s1"]
        assert len(client.starred()) == 2


def test_history_sends_limit_and_returns_items(client):
    items = [{"at": 1.0, "song": {"id": "s1"}, "source": "phone"}]
    with respx.mock:
        route = respx.get(f"{SERVER}/v2/history").mock(return_value=httpx.Response(200, json={"items": items, "total": 1}))
        assert client.history(limit=7) == items
    assert route.calls.last.request.url.params["limit"] == "7"


def test_lyrics_parses_or_is_none_on_404(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/songs/s1/lyrics").mock(return_value=httpx.Response(
            200, json={"items": [{"lang": "xxx", "synced": True,
                                  "line": [{"start": 1000, "value": "One"}, {"value": "Two"}]}]}))
        lyrics = client.lyrics("s1")
        assert isinstance(lyrics, Lyrics) and lyrics.synced
        assert lyrics.lines[0].start == 1.0 and lyrics.lines[1].start is None
        respx.get(f"{SERVER}/v2/songs/s2/lyrics").mock(
            return_value=httpx.Response(404, json={"error": "data not found", "detail": "data not found"}))
        assert client.lyrics("s2") is None


def test_stream_and_cover_urls(client):
    assert client.stream_url("s1") == f"{SERVER}/v2/songs/s1/stream"
    assert client.cover_url("cover-1") == f"{SERVER}/v2/cover/cover-1?size=300"
    assert client.cover_url("cover-1", size=64) == f"{SERVER}/v2/cover/cover-1?size=64"


SSE = (
    "id: 1\nevent: playback.started\ndata: {\"id\":1,\"type\":\"playback.started\",\"at\":1.5,\"data\":{}}\n\n"
    ": ping\n\n"
    "id: 2\nevent: like.added\ndata: {\"id\":2,\"type\":\"like.added\",\"at\":2.5,\"data\":{\"id\":\"s1\"}}\n\n"
)


def test_events_streams_and_filters_by_type(client):
    with respx.mock:
        route = respx.get(f"{SERVER}/v2/events/stream").mock(
            return_value=httpx.Response(200, text=SSE, headers={"Content-Type": "text/event-stream"}))
        events = list(client.events(types=["playback.started"]))
    assert route.calls.last.request.url.params["types"] == "playback.started"
    assert [e.type for e in events] == ["playback.started", "like.added"]
    assert all(isinstance(e, Event) for e in events)
    assert events[1].data == {"id": "s1"}


def test_events_without_types_sends_no_param(client):
    with respx.mock:
        route = respx.get(f"{SERVER}/v2/events/stream").mock(
            return_value=httpx.Response(200, text=SSE, headers={"Content-Type": "text/event-stream"}))
        assert len(list(client.events())) == 2
        assert "types" not in route.calls.last.request.url.params


def test_events_stream_error_is_a_sonic_error(client):
    with respx.mock:
        respx.get(f"{SERVER}/v2/events/stream").mock(
            return_value=httpx.Response(403, json={"error": "needs the read scope"}))
        with pytest.raises(SonicError) as error:
            list(client.events())
    assert error.value.status == 403


def test_play_sends_kind_id_query_device_shuffled(client):
    with respx.mock:
        route = respx.post(f"{SERVER}/v2/play").mock(
            return_value=httpx.Response(200, json={"done": True, "songs": 1}))
        client.play("song", id="s1", device="Desk", shuffle=True)
    sent = json.loads(route.calls.last.request.content)
    assert sent == {"kind": "song", "id": "s1", "device": "Desk", "shuffled": True}


def test_play_by_search_sends_query_only(client):
    with respx.mock:
        route = respx.post(f"{SERVER}/v2/play").mock(return_value=httpx.Response(200, json={}))
        client.play("search", query="paper lamps")
    assert json.loads(route.calls.last.request.content) == {"kind": "search", "query": "paper lamps",
                                                            "shuffled": False}


def test_control_sends_action_value_and_device(client):
    with respx.mock:
        route = respx.post(f"{SERVER}/v2/control").mock(return_value=httpx.Response(200, json={"done": True}))
        client.control("seek", device="Desk", value=42.5)
    assert json.loads(route.calls.last.request.content) == {"action": "seek", "value": 42.5, "device": "Desk"}


def test_enqueue_plays_next_or_adds(client):
    with respx.mock:
        route = respx.post(f"{SERVER}/v2/queue").mock(return_value=httpx.Response(200, json={"done": True}))
        client.enqueue(["s1", "s2"], next=True)
        client.enqueue(["s3"])
    first, second = (json.loads(call.request.content) for call in route.calls)
    assert first == {"action": "playNext", "songs": ["s1", "s2"]}
    assert second == {"action": "addToUpNext", "songs": ["s3"]}


def test_library_actions(client):
    with respx.mock:
        like = respx.post(f"{SERVER}/v2/likes").mock(return_value=httpx.Response(200, json={"liked": True}))
        unlike = respx.delete(f"{SERVER}/v2/likes").mock(return_value=httpx.Response(200, json={"liked": False}))
        rate = respx.put(f"{SERVER}/v2/ratings").mock(return_value=httpx.Response(200, json={"rating": 4}))
        assert client.like("s1") is None
        assert client.unlike("s1") is None
        assert client.rate("s1", 4) is None
    assert json.loads(like.calls.last.request.content) == {"kind": "song", "id": "s1"}
    assert unlike.calls.last.request.url.params["id"] == "s1"
    assert json.loads(rate.calls.last.request.content) == {"id": "s1", "rating": 4}