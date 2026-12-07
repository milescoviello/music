"""`music tui` — the full-screen Music client.  OWNER: the TUI agent (qwen/cli-tui).

Every server call happens in a thread worker; the Textual loop only ever sees the messages the
workers post. A dropped server shows in the status line and the app keeps polling and reconnecting.
"""

from __future__ import annotations

from textual import work
from textual.app import App, ComposeResult, ScreenStackError
from textual.binding import Binding
from textual.css.query import NoMatches
from textual.widgets import Input, TabPane, TabbedContent

from ..api import SonicClient, SonicError
from ..models import Device, NowPlaying, Song
from .messages import (
    DevicesLoaded,
    EventData,
    LyricsGot,
    NowData,
    SearchDone,
    StatusMessage,
    StreamLost,
)
from .panes import DevicesPane, HelpScreen, LibraryTree, LyricsPane, PlayerBar, QueuePane, SearchPane


class MusicApp(App[None]):
    """The music client: tabs for the library, search, queue, lyrics and devices, a now-playing
    bar at the bottom, and a status line for whatever the server says."""

    BINDINGS = [
        Binding("space", "toggle_play", "play/pause"),
        Binding("n", "next_track", "next"),
        Binding("p", "previous_track", "previous"),
        Binding("right", "seek_forward", "+10 s"),
        Binding("left", "seek_back", "-10 s"),
        Binding("plus,equal", "volume_up", "volume +"),
        Binding("minus", "volume_down", "volume -"),
        Binding("slash", "search", "search"),
        Binding("l", "lyrics", "lyrics"),
        Binding("d", "devices", "devices"),
        Binding("a", "add_to_queue", "add to queue"),
        Binding("q", "quit", "quit"),
        Binding("question_mark", "help", "help"),
    ]

    CSS = """
    TabbedContent { height: 1fr; }
    #player-bar { dock: bottom; height: auto; background: $panel; }
    #np-row { height: 1; }
    #np-state { width: 2; content-align: center middle; }
    #np-title { width: 1fr; text-style: bold; overflow: hidden; }
    #np-time { width: 12; text-align: right; }
    #np-progress { width: 10; height: 1; }
    #np-device { width: 1fr; text-align: right; color: $text-muted; }
    #status-line { height: 1; color: $error; }
    #search-input { dock: top; }
    #library-tree, #search-tree { height: 1fr; }
    #queue-pane { height: 1fr; }
    .lyric-line { height: auto; margin: 0 1; }
    .lyric-line.-current { text-style: bold; }
    .muted { color: $text-muted; }
    """

    POLL_EVERY = 5.0        # seconds between client.now() calls
    DEVICES_EVERY = 15.0    # seconds between client.devices() calls
    EVENT_RETRY = 5.0       # seconds before the events stream reconnects
    STATUS_LINGER = 15.0    # seconds a status line stays up

    def __init__(self, client: SonicClient) -> None:
        super().__init__()
        self.client = client
        self.now: NowPlaying | None = None
        self.device: str | None = None       # set from the Devices pane; passed to control/play
        self.volume = 100
        self._devices: list[Device] = []
        self._lyrics_song = ""
        self._retry_timer = None
        self._status_timer = None

    def compose(self) -> ComposeResult:
        with TabbedContent(initial="library"):
            yield TabPane("Library", LibraryTree(), id="library")
            yield TabPane("Search", SearchPane(), id="search")
            yield TabPane("Queue", QueuePane(), id="queue")
            yield TabPane("Lyrics", LyricsPane(), id="lyrics")
            yield TabPane("Devices", DevicesPane(), id="devices")
        yield PlayerBar()

    def on_mount(self) -> None:
        # The tab bar would eat the arrow keys (it switches tabs with them); seeking wins.
        for child in self.query_one(TabbedContent).children:
            child.can_focus = False
        self.set_interval(self.POLL_EVERY, self._poll)
        self.set_interval(1.0, self._tick)
        self.set_interval(self.DEVICES_EVERY, self._load_devices)
        # Start after the first refresh: the tab panes mount asynchronously, and a server
        # answer before they do would find no pane to talk to.
        self.call_after_refresh(self._start)

    def _start(self) -> None:
        self._poll()
        self._load_devices()
        self._watch()

    # --- server workers (thread=True: the loop never blocks) ---
    @work(thread=True, group="now", exclusive=True)
    def _poll(self) -> None:
        try:
            now = self.client.now()
        except SonicError as exc:
            self.post_message(StatusMessage(str(exc) or "server unreachable"))
            return
        self.post_message(NowData(now))

    @work(thread=True, group="events", exclusive=True)
    def _watch(self) -> None:
        """Read the server-sent events until they stop, then say so (and reconnect)."""
        try:
            for event in self.client.events():
                self.post_message(EventData(event))
        except Exception as exc:  # a dropped connection is a message, not a crash
            self.post_message(StreamLost(str(exc) or type(exc).__name__))
        else:
            self.post_message(StreamLost("the events stream ended"))

    @work(thread=True, group="devices")
    def _load_devices(self) -> None:
        try:
            devices = self.client.devices()
        except SonicError as exc:
            self.post_message(StatusMessage(f"devices: {exc}"))
            return
        self.post_message(DevicesLoaded(devices))

    @work(thread=True, group="search", exclusive=True)
    def _search(self, query: str) -> None:
        try:
            results = self.client.search(query)
        except SonicError as exc:
            self.post_message(StatusMessage(f"search: {exc}"))
            return
        self.post_message(SearchDone(query, results))

    @work(thread=True, group="lyrics", exclusive=True)
    def _fetch_lyrics(self, song_id: str) -> None:
        try:
            lyrics = self.client.lyrics(song_id)
        except SonicError as exc:
            self.post_message(StatusMessage(f"lyrics: {exc}"))
            return
        self.post_message(LyricsGot(song_id, lyrics))

    @work(thread=True, group="cmd")
    def _control(self, action: str, value: float | None = None) -> None:
        try:
            self.client.control(action, device=self.device, value=value)
        except SonicError as exc:
            self.post_message(StatusMessage(str(exc)))

    @work(thread=True, group="play")
    def _play(self, kind: str, id: str | None = None) -> None:
        try:
            self.client.play(kind, id=id, device=self.device)
        except SonicError as exc:
            self.post_message(StatusMessage(f"play: {exc}"))

    @work(thread=True, group="queue")
    def _enqueue(self, song_ids: list[str]) -> None:
        try:
            self.client.enqueue(song_ids, device=self.device)
        except SonicError as exc:
            self.post_message(StatusMessage(f"queue: {exc}"))

    def _pane(self, cls: type):
        """A pane, or None when the app is mid-teardown and the query cannot run."""
        try:
            return self.query_one(cls)
        except (NoMatches, ScreenStackError):
            return None

    # --- message handlers ---
    def on_now_data(self, event: NowData) -> None:
        self.now = event.now
        if event.now.device is not None:
            self.volume = event.now.device.volume
        self._update_bar()
        queue = self._pane(QueuePane)
        if queue is not None:
            queue.set_now(event.now)
        song = self._current_song()
        song_id = song.id if song is not None else ""
        if song_id != self._lyrics_song:
            self._lyrics_song = song_id
            pane = self._pane(LyricsPane)
            if pane is not None:
                pane.set_lyrics(song_id, None)
            if song_id:
                self._fetch_lyrics(song_id)
        else:
            pane = self._pane(LyricsPane)
            if pane is not None:
                pane.set_elapsed(event.now.elapsed)

    def on_event_data(self, event: EventData) -> None:
        if event.event.type.startswith("playback."):
            self._poll()  # the song or its position changed: get the truth now

    def on_stream_lost(self, event: StreamLost) -> None:
        self._set_status(f"events lost ({event.reason}); reconnecting…")
        if self._retry_timer is None:
            self._retry_timer = self.set_timer(self.EVENT_RETRY, self._retry_events)

    def _retry_events(self) -> None:
        self._retry_timer = None
        self._watch()

    def on_devices_loaded(self, event: DevicesLoaded) -> None:
        self._devices = event.devices
        pane = self._pane(DevicesPane)
        if pane is not None:
            pane.set_devices(event.devices, self.device)

    def on_search_done(self, event: SearchDone) -> None:
        pane = self._pane(SearchPane)
        if pane is not None:
            pane.show_results(event.results)

    def on_lyrics_got(self, event: LyricsGot) -> None:
        if event.song_id != self._lyrics_song:
            return  # a stale fetch for a song no longer playing
        pane = self._pane(LyricsPane)
        if pane is None:
            return
        pane.set_lyrics(event.song_id, event.lyrics)
        if self.now is not None and self.now.playing:
            pane.set_elapsed(self.now.elapsed)

    def on_status_message(self, event: StatusMessage) -> None:
        self._set_status(event.text)

    # --- the bar and the local clock ---
    def _current_song(self) -> Song | None:
        now = self.now
        if now is not None and 0 <= now.position < len(now.queue):
            return now.queue[now.position]
        return None

    def _elapsed(self) -> float:
        return self.now.elapsed if self.now is not None else 0.0

    def _update_bar(self) -> None:
        if self.now is not None:
            bar = self._pane(PlayerBar)
            if bar is not None:
                bar.set_now(self.now, self._current_song(), self.now.elapsed)

    def _tick(self) -> None:
        """One second of local time: the bar moves between server polls."""
        now = self.now
        if now is None or not now.playing:
            return
        song = self._current_song()
        if song is None:
            return
        now.elapsed += 1.0
        if song.duration:
            now.elapsed = min(now.elapsed, float(song.duration))
        self._update_bar()
        pane = self._pane(LyricsPane)
        if pane is not None:
            pane.set_elapsed(now.elapsed)

    def _set_status(self, text: str) -> None:
        bar = self._pane(PlayerBar)
        if bar is not None:
            bar.set_status(text)
        if self._status_timer is not None:
            self._status_timer.stop()
            self._status_timer = None
        if text and bar is not None:
            self._status_timer = self.set_timer(self.STATUS_LINGER, self._clear_status)

    def _clear_status(self) -> None:
        self._status_timer = None
        bar = self._pane(PlayerBar)
        if bar is not None:
            bar.set_status("")

    # --- keys ---
    def action_toggle_play(self) -> None:
        self._control("toggle")

    def action_next_track(self) -> None:
        self._control("next")

    def action_previous_track(self) -> None:
        self._control("previous")

    def action_seek_forward(self) -> None:
        self._control("seek", value=self._elapsed() + 10)

    def action_seek_back(self) -> None:
        self._control("seek", value=max(0.0, self._elapsed() - 10))

    def action_volume_up(self) -> None:
        self._change_volume(5)

    def action_volume_down(self) -> None:
        self._change_volume(-5)

    def _change_volume(self, delta: int) -> None:
        self.volume = max(0, min(100, self.volume + delta))
        self._control("volume", value=float(self.volume))

    def action_search(self) -> None:
        self._tab("search")
        self.query_one(SearchPane).query_one(Input).focus()

    def action_lyrics(self) -> None:
        self._tab("lyrics")

    def action_devices(self) -> None:
        self._tab("devices")

    def _tab(self, name: str) -> None:
        self.query_one(TabbedContent).active = name

    def action_add_to_queue(self) -> None:
        song = self._selected_song()
        if song is not None:
            self._enqueue([song.id])
            self._set_status(f"queued {song.title}")

    def _selected_song(self) -> Song | None:
        try:
            tabs = self.query_one(TabbedContent)
            pane = self.query_one(f"#{tabs.active}", TabPane)
        except NoMatches:
            return None
        for node in pane.walk_children():
            if hasattr(node, "selected_song"):
                return node.selected_song()
        return None

    def action_quit(self) -> None:
        self.exit()

    def action_help(self) -> None:
        self.push_screen(HelpScreen())

    # --- playing and devices ---
    def play_song(self, song: Song) -> None:
        self._play("song", song.id)

    def play_kind(self, kind: str, id: str) -> None:
        self._play(kind, id)

    def do_search(self, query: str) -> None:
        self._search(query)

    def pick_device(self, device: Device) -> None:
        self.device = None if self.device == device.id else device.id
        pane = self.query_one(DevicesPane)
        pane.set_devices(self._devices, self.device)
        self._set_status(f"music plays on {device.name}" if self.device else "music plays on the default device")


def run(client: SonicClient) -> None:
    """Start the Textual app on `client` and return when the person quits."""
    MusicApp(client).run()