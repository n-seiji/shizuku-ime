"""The dogfood fixtures; the fake binary and the `fake` fixture are in tools/conftest.py."""

from pathlib import Path

import pytest
from testkit import INPUT


@pytest.fixture
def input_file(tmp_path: Path) -> str:
    """The two-paragraph input the run.py tests type."""
    path = tmp_path / "input.tsv"
    path.write_text(INPUT, encoding="utf-8")
    return str(path)
