"""config.load / config.save: the round trip, mode 0600, and the environment over the file."""

import os
import stat
import tomllib

import pytest

from music_cli.config import Config, load, save


@pytest.fixture(autouse=True)
def _no_env(monkeypatch):
    """The real MUSIC_SERVER / MUSIC_KEY must not leak into these tests."""
    monkeypatch.delenv("MUSIC_SERVER", raising=False)
    monkeypatch.delenv("MUSIC_KEY", raising=False)


def test_save_then_load_round_trips(tmp_path):
    path = tmp_path / "config.toml"
    cfg = Config(server="http://home:8650", key="smk_test", device_name="desk terminal")
    save(cfg, path)
    assert load(path) == cfg


def test_saved_file_is_mode_0600(tmp_path):
    path = tmp_path / "config.toml"
    save(Config(server="http://home:8650", key="smk_test"), path)
    mode = stat.S_IMODE(os.stat(path).st_mode)
    assert mode == 0o600


def test_load_missing_file_is_empty(tmp_path):
    assert load(tmp_path / "nowhere.toml") == Config()


def test_load_ignores_a_broken_file(tmp_path):
    path = tmp_path / "config.toml"
    path.write_text("this is not = = toml")
    assert load(path) == Config()


def test_environment_overrides_the_file(tmp_path, monkeypatch):
    path = tmp_path / "config.toml"
    save(Config(server="http://file:8650", key="smk_file", device_name="file box"), path)
    monkeypatch.setenv("MUSIC_SERVER", "http://env:8650")
    monkeypatch.setenv("MUSIC_KEY", "smk_env")
    cfg = load(path)
    assert cfg.server == "http://env:8650" and cfg.key == "smk_env"
    assert cfg.device_name == "file box"          # not overridden by the environment


def test_saved_values_survive_quotes_and_backslashes(tmp_path):
    path = tmp_path / "config.toml"
    cfg = Config(server='http://ho"me:8650', key="smk_\\weird", device_name="a 'b' c")
    save(cfg, path)
    assert tomllib.loads(path.read_text())["key"] == "smk_\\weird"
    assert load(path) == cfg