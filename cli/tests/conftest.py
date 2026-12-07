"""Shared test helpers.  Tests never reach the real server: the core agent tests HTTP with respx (fake responses
shaped like docs/SHAPES.md, with made-up songs); the other agents mock SonicClient."""
