"""The caching, polite fetcher with a fake opener and clock."""

from __future__ import annotations

import urllib.error
import urllib.request
from pathlib import Path

import pytest

from typist.fetch_http import BudgetError, FetchError, Fetcher, SameHostHttpsRedirect


class Fake:
    def __init__(self, *answers: bytes | Exception) -> None:
        self.answers = list(answers)
        self.calls = 0
        self.now = 0.0
        self.sleeps: list[float] = []

    def opener(self, request: object) -> bytes:
        self.calls += 1
        answer = self.answers.pop(0)
        if isinstance(answer, Exception):
            raise answer
        return answer

    def sleep(self, seconds: float) -> None:
        self.sleeps.append(seconds)
        self.now += seconds

    def clock(self) -> float:
        return self.now

    def fetcher(self, tmp: Path, max_requests: int = 10) -> Fetcher:
        return Fetcher(tmp, max_requests, 1.0, self.opener, self.sleep, self.clock)


def http_error(code: int, retry_after: str = "") -> urllib.error.HTTPError:
    headers = {"Retry-After": retry_after} if retry_after else {}
    return urllib.error.HTTPError("https://x/", code, "e", headers, None)  # type: ignore[arg-type]


def test_a_second_get_of_the_same_url_is_answered_from_the_cache(tmp_path: Path) -> None:
    fake = Fake(b"one")
    f = fake.fetcher(tmp_path)
    assert f.get("https://x/a") == b"one"
    assert f.get("https://x/a") == b"one"
    assert (fake.calls, f.requests, f.cache_hits) == (1, 1, 1)


def test_live_requests_are_spaced_by_the_delay(tmp_path: Path) -> None:
    fake = Fake(b"1", b"2")
    f = fake.fetcher(tmp_path)
    f.get("https://x/a")
    f.get("https://x/b")
    assert fake.sleeps == [1.0]


def test_only_https_is_fetched(tmp_path: Path) -> None:
    with pytest.raises(FetchError):
        Fake().fetcher(tmp_path).get("http://x/a")


def test_the_budget_stops_further_requests_with_a_budget_error(tmp_path: Path) -> None:
    fake = Fake(b"1", b"2")
    f = fake.fetcher(tmp_path, max_requests=1)
    f.get("https://x/a")
    with pytest.raises(BudgetError):
        f.get("https://x/b")


def test_a_rate_limit_waits_for_retry_after_and_slows_down(tmp_path: Path) -> None:
    fake = Fake(http_error(429, "12"), b"ok")
    f = fake.fetcher(tmp_path)
    assert f.get("https://x/a") == b"ok"
    assert 12.0 in fake.sleeps
    assert f.delay_for('x') == 2.0
    assert f.delay_for('other') == 1.0
    assert f.requests == 2


def test_a_permanent_error_is_not_retried(tmp_path: Path) -> None:
    fake = Fake(http_error(404))
    with pytest.raises(FetchError, match="404"):
        fake.fetcher(tmp_path).get("https://x/a")
    assert fake.calls == 1


def test_failures_and_budget_stops_are_counted_for_the_manifest(tmp_path: Path) -> None:
    fake = Fake(http_error(404), b"ok")
    f = fake.fetcher(tmp_path, max_requests=2)
    with pytest.raises(FetchError):
        f.get("https://x/a")
    f.get("https://x/b")
    with pytest.raises(BudgetError):
        f.get("https://x/c")
    assert (len(f.failures), f.budget_stops) == (1, 1)


def test_a_host_can_have_its_own_delay(tmp_path: Path) -> None:
    fake = Fake(b"1", b"2")
    f = Fetcher(tmp_path, 10, 1.0, fake.opener, fake.sleep, fake.clock, {"slow": 5.0})
    f.get("https://slow/a")
    f.get("https://slow/b")
    assert fake.sleeps == [5.0]


def redirect(handler: SameHostHttpsRedirect, source: str, target: str) -> object:
    request = urllib.request.Request(source)
    return handler.redirect_request(request, None, 302, "Found", {}, target)  # type: ignore[arg-type]


def test_a_redirect_to_another_host_is_refused_naming_both_hosts() -> None:
    with pytest.raises(FetchError, match="a.example.*b.example"):
        redirect(SameHostHttpsRedirect(), "https://a.example/x", "https://b.example/y")


def test_a_redirect_to_plain_http_is_refused() -> None:
    with pytest.raises(FetchError, match="a.example"):
        redirect(SameHostHttpsRedirect(), "https://a.example/x", "http://a.example/y")


def test_a_redirect_within_the_same_host_over_https_is_followed() -> None:
    follow = redirect(SameHostHttpsRedirect(), "https://a.example/x", "https://a.example/y")
    assert isinstance(follow, urllib.request.Request)
    assert follow.full_url == "https://a.example/y"
