"""Drop-in Webscour (wsc) sampler for youdotcom-oss/web-search-api-evals.

Drop this file into:
    src/evals/samplers/applied_samplers/webscour_sampler.py

and register an instance in `src/evals/configs/samplers.py`:
    WebscourSampler(sampler_name="webscour_v060", max_results=10)
    WebscourSampler(sampler_name="webscour_v060_deep", max_results=10, deep=True)

Requires `wsc` on PATH (`cargo install webscour`). No API key is required.
"""

from __future__ import annotations

import json
import shutil
import subprocess
from typing import Any

try:
    from evals.samplers.base_samplers.base_sdk_sampler import BaseSDKSampler
except ImportError:  # Allows standalone import and offline self-test outside the evals repo.

    class BaseSDKSampler:  # type: ignore[no-redef]
        def __init__(
            self,
            sampler_name: str,
            api_key: str | None = None,
            timeout: float = 60.0,
            max_retries: int = 3,
            needs_synthesis: bool = True,
        ) -> None:
            self.sampler_name = sampler_name
            self.api_key = api_key
            self.timeout = timeout
            self.max_retries = max_retries
            self.needs_synthesis = needs_synthesis
            self.client = None
            if self.api_key:
                self._initialize_client()


class WebscourSampler(BaseSDKSampler):
    """Keyless local web search sampler backed by the `wsc` CLI (webscour)."""

    def __init__(
        self,
        sampler_name: str = "webscour",
        api_key: str | None = "keyless",
        timeout: float = 60.0,
        max_retries: int = 2,
        needs_synthesis: bool = True,
        max_results: int = 10,
        deep: bool = False,
        broad: bool = False,
        no_cache: bool = True,
        wsc_bin: str = "wsc",
    ) -> None:
        self.max_results = max_results
        self.deep = deep
        self.broad = broad
        self.no_cache = no_cache
        self.wsc_bin = wsc_bin
        super().__init__(
            sampler_name=sampler_name,
            api_key=api_key or "keyless",
            timeout=timeout,
            max_retries=max_retries,
            needs_synthesis=needs_synthesis,
        )

    def _initialize_client(self) -> None:
        # Resolve lazily: importing/registering SAMPLERS in CI without `wsc` on PATH must not crash.
        self.client = shutil.which(self.wsc_bin)

    def _require_client(self) -> str:
        resolved = self.client or shutil.which(self.wsc_bin)
        if not resolved:
            raise FileNotFoundError(
                f"webscour binary '{self.wsc_bin}' not found on PATH (install with `cargo install webscour`)"
            )
        self.client = resolved
        return resolved

    def _build_cmd(self, query: str) -> list[str]:
        binary = self.client or self.wsc_bin
        cmd = [binary, "search", query, "--limit", str(self.max_results), "--json"]
        if self.no_cache:
            cmd.append("--no-cache")
        if self.deep:
            cmd.append("--deep")
        elif self.broad:
            cmd.append("--broad")
        return cmd

    def _get_search_results_impl(self, query: str) -> list[dict[str, Any]]:
        self._require_client()
        proc = subprocess.run(
            self._build_cmd(query),
            capture_output=True,
            text=True,
            timeout=self.timeout,
            check=False,
        )
        # wsc exits 2 with "no results" on empty answers; return an empty list instead of crashing.
        if proc.returncode == 2 and "no results" in (proc.stderr or "").lower():
            return []
        if proc.returncode != 0:
            raise RuntimeError(f"wsc exited {proc.returncode}: {(proc.stderr or '').strip()}")
        raw = proc.stdout.strip()
        if not raw:
            return []
        parsed = json.loads(raw)
        return parsed if isinstance(parsed, list) else []

    def format_results(self, results: Any) -> list[str]:
        formatted: list[str] = []
        if not isinstance(results, list):
            return formatted
        for row in results:
            if not isinstance(row, dict):
                continue
            title = str(row.get("title") or "").strip()
            url = str(row.get("url") or "").strip()
            snippet = str(row.get("snippet") or "").strip()
            if title or snippet:
                formatted.append(f"[{title}]({url})\ncontent: {snippet}\n")
        return formatted


def _self_test() -> None:
    # Instantiation must succeed even if the binary is absent from PATH (CI-safe import).
    missing = WebscourSampler(sampler_name="webscour_missing", wsc_bin="definitely-not-a-real-wsc-binary")
    assert missing.client is None
    s = WebscourSampler(sampler_name="webscour_test", max_results=5, deep=True)
    cmd = s._build_cmd("rust async runtime")
    assert "--limit" in cmd and "5" in cmd and "--deep" in cmd and "--json" in cmd, cmd
    out = s.format_results([
        {"title": "Tokio", "url": "https://tokio.rs/", "snippet": "Async runtime for Rust", "engines": ["yahoo"]},
        {"title": "", "url": "https://empty.example", "snippet": ""},
    ])
    assert len(out) == 1 and "[Tokio](https://tokio.rs/)" in out[0] and "Async runtime for Rust" in out[0], out
    print("WebscourSampler self-test passed")


if __name__ == "__main__":
    _self_test()
