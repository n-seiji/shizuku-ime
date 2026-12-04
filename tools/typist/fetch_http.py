"""A polite, caching HTTP GET for the corpus fetchers.

Every response is stored on disk under the sha256 of its URL, so a rebuild with the same seed
reads the cache and sends nothing. A live request waits until at least `delay` seconds have
passed since the previous one, goes out with a generic User-Agent (no personal details), and
counts against `max_requests`. Only https URLs are fetched. What comes back is untrusted: it is
returned as bytes and callers only parse it as text.
"""

from __future__ import annotations

import hashlib
import logging
import time
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable
from pathlib import Path

USER_AGENT = "typist-eval/0.1"
MAX_BYTES = 64 * 1024 * 1024
TIMEOUT_SECONDS = 120
RETRY_STATUS = (429, 500, 502, 503, 504)
RETRIES = 2
RETRY_WAIT_SECONDS = 5.0
MAX_RETRY_AFTER = 120.0
MAX_DELAY = 10.0
log = logging.getLogger("typist.fetch")

Opener = Callable[[urllib.request.Request], bytes]


class FetchError(RuntimeError):
    """A URL could not be fetched (the message names it)."""


class BudgetError(FetchError):
    """The request budget is used up: a fetcher keeps what it has and stops."""


class SameHostHttpsRedirect(urllib.request.HTTPRedirectHandler):
    """Follows a redirect only within the original host and only over https: the body is cached
    under the first URL, so it must not come from somewhere else."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):  # type: ignore[no-untyped-def]
        before = urllib.parse.urlsplit(req.full_url)
        after = urllib.parse.urlsplit(newurl)
        if after.scheme != "https" or after.netloc != before.netloc:
            raise FetchError(
                f"redirect from {before.netloc} to {after.scheme}://{after.netloc} refused: {req.full_url}"
            )
        return super().redirect_request(req, fp, code, msg, headers, newurl)


_OPENER = urllib.request.build_opener(SameHostHttpsRedirect)


def _open(request: urllib.request.Request) -> bytes:
    with _OPENER.open(request, timeout=TIMEOUT_SECONDS) as response:  # noqa: S310  (https only, checked in get)
        data = response.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES:
        raise FetchError(f"response over {MAX_BYTES} bytes: {request.full_url}")
    return data


def retry_after(err: urllib.error.HTTPError) -> float:
    """The seconds a Retry-After header asks for (0 when absent or not a number), capped."""
    try:
        return min(float(err.headers.get("Retry-After", "0")), MAX_RETRY_AFTER)
    except (TypeError, ValueError):
        return 0.0


class Fetcher:
    def __init__(
        self,
        cache_dir: Path,
        max_requests: int,
        delay: float = 1.0,
        opener: Opener = _open,
        sleep: Callable[[float], None] = time.sleep,
        clock: Callable[[], float] = time.monotonic,
        host_delays: dict[str, float] | None = None,
    ) -> None:
        self.cache_dir = cache_dir
        self.max_requests = max_requests
        self.requests = 0
        self.cache_hits = 0
        self.failures: list[str] = []  # one line per request that gave up, for the manifest
        self.budget_stops = 0
        self._delay = delay
        self._host_delays = dict(host_delays or {})
        self._opener = opener
        self._sleep = sleep
        self._clock = clock
        self._last: dict[str, float] = {}

    def delay_for(self, host: str) -> float:
        """The wait between two requests to `host`: its own, else the default."""
        return self._host_delays.get(host, self._delay)

    @property
    def delay(self) -> float:
        return self._delay

    def _path(self, url: str) -> Path:
        return self.cache_dir / hashlib.sha256(url.encode()).hexdigest()

    def get(self, url: str) -> bytes:
        if not url.startswith("https://"):
            raise FetchError(f"only https is fetched: {url}")
        cached = self._path(url)
        if cached.is_file():
            self.cache_hits += 1
            return cached.read_bytes()
        try:
            data = self._live(url)
        except BudgetError:
            self.budget_stops += 1
            raise
        except FetchError as err:
            self.failures.append(str(err))
            raise
        self.cache_dir.mkdir(parents=True, exist_ok=True)
        tmp = cached.with_name(cached.name + ".tmp")
        tmp.write_bytes(data)
        tmp.replace(cached)
        return data

    def _wait(self, host: str) -> None:
        if host in self._last:
            gap = self.delay_for(host) - (self._clock() - self._last[host])
            if gap > 0:
                self._sleep(gap)

    def _live(self, url: str) -> bytes:
        request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
        host = urllib.parse.urlsplit(url).netloc
        for attempt in range(RETRIES + 1):
            if self.requests >= self.max_requests:
                raise BudgetError(f"request budget of {self.max_requests} used up")
            self._wait(host)
            self.requests += 1
            try:
                data = self._opener(request)
                self._last[host] = self._clock()
                return data
            except urllib.error.HTTPError as err:
                self._last[host] = self._clock()
                if err.code not in RETRY_STATUS or attempt == RETRIES:
                    raise FetchError(f"HTTP {err.code}: {url}") from err
                wait = max(RETRY_WAIT_SECONDS * (attempt + 1), retry_after(err))
                # the server asked us to slow down
                self._host_delays[host] = min(self.delay_for(host) * 2, MAX_DELAY)
                log.warning(
                    "HTTP %d from %s, waiting %.0fs (delay now %.1fs)",
                    err.code, host, wait, self.delay_for(host),
                )
                self._sleep(wait)
            except (urllib.error.URLError, TimeoutError, OSError) as err:
                self._last[host] = self._clock()
                if attempt == RETRIES:
                    raise FetchError(f"{err}: {url}") from err
                self._sleep(RETRY_WAIT_SECONDS * (attempt + 1))
        raise FetchError(f"unreachable: {url}")
