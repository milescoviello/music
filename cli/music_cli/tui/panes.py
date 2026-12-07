"""The panes of `music tui`: the library and search trees, the queue table, lyrics, devices, the player bar.

OWNER: the TUI agent (qwen/cli-tui). Everything here talks to the server through the app's workers
(`MusicApp` in app.py) and reacts to the messages they post; nothing here blocks Textual's loop.
"""

from __future__ import annotations

from rich.text import Text
from textual import work
from textual.actions import SkipAction
from textual.binding import Binding
from textual.containers import Horizontal, Vertical, VerticalScroll
from textual.screen import Screen
from textual.widgets import DataTable, Input, ListItem, ListView, ProgressBar, Static, Tree
from textual.widgets._tree import TreeNode

from ..api import SonicError
from ..models import Device, Lyrics, Song
from .messages import LibraryItems, StatusMessage


def fmt(seconds: float) -> str:
    """1:23, or 1:02:03 for an hour and more."""
    s = max(0, int(seconds))
    h, rem = divmod(s, 3600)
    m, sec = divmod(rem, 60)
    return f"{h}:{m:02d}:{sec:02d}" if h else f"{m}:{sec:02d}"


def _song_of(node: TreeNode | None) -> Song | None:
    """The Song a tree node carries, when it is a song."""
    if node is not None and isinstance(node.data, tuple) and node.data[0] == "song":
        return node.data[1]
    return None


class NavTree(Tree):
    """A Tree whose space bar only works on folders: on a leaf it falls through to the app,
    so space stays play/pause wherever the cursor is. Enter plays what the cursor is on."""

    def on_tree_node_selected(self, event: Tree.NodeSelected) -> None:
        data = event.node.data
        if not isinstance(data, tuple):
            return
        if data[0] == "song":
            self.app.play_song(data[1])
        elif data[0] == "album":
            self.app.play_kind("album", data[1])
        elif data[0] == "playlist":
            self.app.play_kind("playlist", data[1])
        elif data[0] == "artist":
            self.app.play_kind("artist", data[1])

    def action_toggle_node(self) -> None:
        if not 0 <= self.cursor_line < len(self._tree_lines):
            raise SkipAction  # no cursor: space is play/pause
        node = self._tree_lines[self.cursor_line].path[-1]
        if not node.allow_expand:
            raise SkipAction
        self._toggle_node(node)


class LibraryTree(NavTree):
    """Artists → albums → songs, playlists → songs, liked songs; each level loads when expanded."""

    def __init__(self) -> None:
        super().__init__("Library", id="library-tree")
        self.show_root = False
        self._loaded: set[str] = set()
        self._folders: dict[str, TreeNode] = {}

    def on_mount(self) -> None:
        for key, label in (("artists", "Artists"), ("playlists", "Playlists"), ("liked", "Liked")):
            folder = self.root.add(label, ("dir", key))
            folder.add("…", ("loading",), allow_expand=False)
            self._folders[key] = folder

    # --- loading (workers fetch; on_library_items fills the tree) ---
    def on_tree_node_expanded(self, event: Tree.NodeExpanded) -> None:
        data = event.node.data
        if not isinstance(data, tuple) or len(data) < 2:
            return  # the "loading…" placeholder, or anything else shapeless
        tag, key = data[0], data[1]
        if tag == "dir" and key not in self._loaded:
            self._load(key)
        elif tag == "artist" and f"albums:{key}" not in self._loaded:
            self._load_albums(key)
        elif tag == "playlist" and f"songs:playlist:{key}" not in self._loaded:
            self._load_songs("playlist", key)
        elif tag == "album" and f"songs:album:{key}" not in self._loaded:
            self._load_songs("album", key)

    @work(thread=True, group="load", exclusive=True)
    def _load(self, which: str) -> None:
        """Fill a top-level folder: the artist list, the playlist list, or the liked songs."""
        try:
            if which == "artists":
                nodes = [(a.name, ("artist", a.id)) for a in self.app.client.artists()]
            elif which == "playlists":
                nodes = [(p.name, ("playlist", p.id)) for p in self.app.client.playlists()]
            else:
                nodes = [(s.title, ("song", s)) for s in self.app.client.starred()]
        except SonicError as exc:
            self.app.post_message(StatusMessage(f"library: {exc}"))
            return
        self.post_message(LibraryItems(which, nodes))

    @work(thread=True, group="load", exclusive=True)
    def _load_albums(self, artist_id: str) -> None:
        try:
            artist = self.app.client.artist(artist_id)
        except SonicError as exc:
            self.app.post_message(StatusMessage(f"library: {exc}"))
            return
        self.post_message(LibraryItems(f"albums:{artist_id}", [(a.name, ("album", a.id)) for a in artist.albums]))

    @work(thread=True, group="load", exclusive=True)
    def _load_songs(self, kind: str, key: str) -> None:
        try:
            if kind == "playlist":
                songs = self.app.client.playlist(key).songs
            else:
                songs = self.app.client.album(key).songs
        except SonicError as exc:
            self.app.post_message(StatusMessage(f"library: {exc}"))
            return
        self.post_message(LibraryItems(f"songs:{kind}:{key}", [(s.title, ("song", s)) for s in songs]))

    def on_library_items(self, event: LibraryItems) -> None:
        key, nodes = event.key, event.nodes
        self._loaded.add(key)
        if key in ("artists", "playlists", "liked"):
            node = self._folders.get(key)
            if node is not None:
                self._fill(node, nodes, register=True)
        elif key.startswith("albums:"):
            node = self._folders.get(f"artist:{key.split(':', 1)[1]}")
            if node is not None:
                self._fill(node, nodes, register=True)
        elif key.startswith("songs:"):
            node = self._folders.get(key.split(":", 1)[1])
            if node is not None:
                self._fill(node, nodes, register=False)
        self.refresh()

    def _fill(self, node: TreeNode, nodes: list[tuple[str, tuple]], register: bool) -> None:
        node.remove_children()
        for label, data in nodes:
            if data[0] == "song":
                node.add(label, data, allow_expand=False)
            else:
                child = node.add(label, data)
                child.add("…", ("loading",), allow_expand=False)
                if register:
                    self._folders[f"{data[0]}:{data[1]}"] = child

    def selected_song(self) -> Song | None:
        """The song under the cursor, for Enter / `a`."""
        return _song_of(self.cursor_node)


class SearchPane(Vertical):
    """Type to search, Enter searches, then the cursor picks what plays."""

    def __init__(self) -> None:
        super().__init__(id="search-pane")

    def compose(self):
        yield Input(placeholder="search…", id="search-input")
        tree = NavTree("Results", id="search-tree")
        tree.show_root = False
        yield tree

    def on_input_submitted(self, event: Input.Submitted) -> None:
        query = event.value.strip()
        if query:
            self.app.do_search(query)

    def show_results(self, results) -> None:
        tree = self.query_one("#search-tree", NavTree)
        tree.clear()
        if results.songs:
            folder = tree.root.add(f"Songs ({len(results.songs)})", ("folder",), allow_expand=True)
            for song in results.songs:
                folder.add(song.title, ("song", song), allow_expand=False)
        if results.albums:
            folder = tree.root.add(f"Albums ({len(results.albums)})", ("folder",), allow_expand=True)
            for album in results.albums:
                folder.add(f"{album.name} — {album.artist}", ("album", album.id), allow_expand=False)
        if results.artists:
            folder = tree.root.add(f"Artists ({len(results.artists)})", ("folder",), allow_expand=True)
            for artist in results.artists:
                folder.add(artist.name, ("artist", artist.id), allow_expand=False)
        tree.focus()

    def selected_song(self) -> Song | None:
        return _song_of(self.query_one("#search-tree", NavTree).cursor_node)


class QueuePane(DataTable):
    """The shared queue; the playing song is marked with ▶."""

    def __init__(self) -> None:
        super().__init__(id="queue-pane")

    def on_mount(self) -> None:
        self.add_columns("", "Title", "Artist", "Album", "Time")

    def set_now(self, now) -> None:
        self.clear()
        for i, song in enumerate(now.queue):
            mark = "▶" if i == now.position else ""
            self.add_row(mark, song.title, song.artist, song.album, fmt(song.duration))


class LyricsPane(VerticalScroll):
    """Synced lyrics follow the music (current line highlighted, kept centred, translation under
    each line); unsynced lyrics are a plain scroll."""

    def __init__(self) -> None:
        super().__init__(id="lyrics-pane")
        self._synced = False
        self._rows: list[tuple[Vertical, float | None]] = []
        self._current: Vertical | None = None
        self._current_index = -2

    def set_lyrics(self, song_id: str, lyrics: Lyrics | None) -> None:
        self.remove_children()
        self._rows.clear()
        self._current = None
        self._current_index = -2
        self._synced = False
        if lyrics is None or not lyrics.lines:
            self.mount(Static("No lyrics for this song.", classes="muted"))
            return
        self._synced = lyrics.synced
        translations = {line.start: line.text for line in lyrics.translation if line.start is not None}
        for line in lyrics.lines:
            translated = translations.get(line.start)
            content = [Static(line.text)]
            if translated:
                content.append(Static(translated, classes="muted"))
            row = Vertical(*content, classes="lyric-line")
            self.mount(row)
            self._rows.append((row, line.start))
        if self._synced:
            self._follow(0.0)

    def set_elapsed(self, elapsed: float | None) -> None:
        """Move the highlight to the line being sung (None: keep the current line)."""
        if self._synced and elapsed is not None:
            self._follow(elapsed)

    def _follow(self, elapsed: float) -> None:
        index = -1
        for i, (_row, start) in enumerate(self._rows):
            if start is not None and start <= elapsed:
                index = i
            else:
                break
        if index == self._current_index:
            return
        if self._current is not None:
            self._current.remove_class("-current")
        self._current_index = index
        if index < 0:
            self._current = None
            return
        self._current = self._rows[index][0]
        self._current.add_class("-current")
        self.call_after_refresh(self._centre, self._current)

    def _centre(self, row: Vertical) -> None:
        self.scroll_to_widget(row, center=True, animate=False)


class DevicesPane(ListView):
    """Every device the music can play on; Enter picks where it plays next."""

    def __init__(self) -> None:
        super().__init__(id="devices-pane")
        self._devices: list[Device] = []

    def set_devices(self, devices: list[Device], picked: str | None) -> None:
        self._devices = devices
        self.clear()
        for device in devices:
            state = "♪ playing" if device.playing else ("online" if device.online else "offline")
            mark = "▶ " if device.id == picked else ""
            row = Text.assemble((mark, "bold"), (f"{device.name} ({device.kind})", ""), (f"  {state}", "dim"))
            self.mount(ListItem(Static(row)))

    def on_list_view_selected(self, event: ListView.Selected) -> None:
        if 0 <= event.index < len(self._devices):
            self.app.pick_device(self._devices[event.index])


class PlayerBar(Vertical):
    """The bar at the bottom: what plays, where, how far in — and the status line below it."""

    def __init__(self) -> None:
        super().__init__(id="player-bar")
        self.title_text = ""
        self.time_text = ""
        self.device_text = ""
        self.status_text = ""

    def compose(self):
        with Horizontal(id="np-row"):
            yield Static("⏹", id="np-state")
            yield Static("", id="np-title")
            yield Static("", id="np-time")
            yield ProgressBar(total=None, show_percentage=False, show_eta=False, id="np-progress")
            yield Static("", id="np-device")
        yield Static("", id="status-line", classes="muted")

    def set_now(self, now, song: Song | None, elapsed: float) -> None:
        self.query_one("#np-state", Static).update("▶" if now.playing else "⏸")
        if song is None:
            self.title_text = "—"
            self.time_text = ""
        else:
            parts = [song.title]
            if song.artist:
                parts.append(song.artist)
            if song.album:
                parts.append(song.album)
            self.title_text = " — ".join(parts)
            self.time_text = f"{fmt(elapsed)} / {fmt(song.duration)}" if song.duration else fmt(elapsed)
        device = now.device
        self.device_text = f"@ {device.name}" if device is not None else ""
        self.query_one("#np-title", Static).update(Text(self.title_text))
        self.query_one("#np-time", Static).update(Text(self.time_text))
        self.query_one("#np-device", Static).update(Text(self.device_text))
        bar = self.query_one("#np-progress", ProgressBar)
        if song is not None and song.duration:
            bar.display = True
            bar.update(total=float(song.duration), progress=min(elapsed, float(song.duration)))
        else:
            bar.display = False

    def set_status(self, text: str) -> None:
        self.status_text = text
        self.query_one("#status-line", Static).update(Text(text))


class HelpScreen(Screen):
    """The `?` overlay: every key, and how to leave."""

    BINDINGS = [Binding("escape,q,enter,question_mark", "dismiss", "close", show=False)]

    CSS = """
    Screen { align: center middle; }
    #help-text { max-width: 64; border: round $accent; padding: 1 2; background: $panel; }
    """

    def compose(self):
        yield Static(
            Text.assemble(
                ("music tui\n\n", "bold"),
                ("space", "bold"), " play / pause       ", ("n", "bold"), " / ", ("p", "bold"), "  next / previous\n",
                ("left", "bold"), "/", ("right", "bold"), " seek -/+ 10 s   ", ("+ ", "bold"), "/ ", ("-", "bold"), " volume\n",
                ("/", "bold"), " search                 ", ("l", "bold"), " lyrics pane\n",
                ("d", "bold"), " devices pane           ", ("a", "bold"), " add song to the queue\n",
                ("enter", "bold"), " play what's selected  ", ("q", "bold"), " quit\n",
                ("?", "bold"), " this help              ", ("esc", "bold"), " close help\n",
            ),
            id="help-text",
        )

    def action_dismiss(self) -> None:
        self.app.pop_screen()