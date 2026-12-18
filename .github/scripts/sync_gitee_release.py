#!/usr/bin/env python3
"""Publish the packaged fadb release assets to an existing Gitee tag.

This is called by the GitHub Actions release workflow after the Windows build
has produced the signed-off artifact bundle. Authentication is read from the
GITEE_TOKEN environment variable and is never written to disk or printed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import secrets
import sys
import time
from pathlib import Path
from typing import Any
from urllib.error import HTTPError, URLError
from urllib.parse import quote
from urllib.request import Request, urlopen


class PublishError(RuntimeError):
    """A release could not be verified or published."""


class ApiError(PublishError):
    """The Gitee API returned a non-2xx response."""

    def __init__(self, method: str, path: str, status: int, detail: str) -> None:
        super().__init__(f"{method} {path} -> HTTP {status}: {detail[:1000]}")
        self.status = status


class GiteeClient:
    """Minimal Gitee v5 client using only the Python standard library."""

    def __init__(self, api_base: str, owner: str, repo: str, token: str) -> None:
        self.api_base = api_base.rstrip("/")
        self.repo_path = f"/repos/{quote(owner, safe='')}/{quote(repo, safe='')}"
        self.headers = {
            "Authorization": f"token {token}",
            "Accept": "application/json",
            "User-Agent": "fadb-release-sync",
        }

    def request_json(
        self,
        method: str,
        path: str,
        *,
        payload: dict[str, Any] | None = None,
        data: bytes | None = None,
        content_type: str | None = None,
        timeout: int = 60,
        retry: bool = True,
    ) -> Any:
        headers = dict(self.headers)
        if payload is not None:
            data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            headers["Content-Type"] = "application/json; charset=utf-8"
        elif content_type is not None:
            headers["Content-Type"] = content_type

        attempts = 3 if retry else 1
        for attempt in range(attempts):
            request = Request(
                self.api_base + self.repo_path + path,
                data=data,
                headers=headers,
                method=method,
            )
            try:
                with urlopen(request, timeout=timeout) as response:
                    raw = response.read()
                return json.loads(raw.decode("utf-8")) if raw else None
            except HTTPError as error:
                detail = error.read().decode("utf-8", errors="replace")
                if attempt + 1 < attempts and error.code in (429, 500, 502, 503, 504):
                    time.sleep(2 ** (attempt + 1))
                    continue
                raise ApiError(method, path, error.code, detail) from None
            except (URLError, TimeoutError, OSError) as error:
                if attempt + 1 < attempts:
                    time.sleep(2 ** (attempt + 1))
                    continue
                raise PublishError(f"{method} {path} failed: {error}") from None
            except (UnicodeDecodeError, json.JSONDecodeError) as error:
                raise PublishError(
                    f"{method} {path} returned an invalid JSON response: {error}"
                ) from None
        raise PublishError(f"{method} {path} failed after {attempts} attempts")

    def release_for_tag(self, tag: str) -> dict[str, Any] | None:
        try:
            return self.request_json(
                "GET", f"/releases/tags/{quote(tag, safe='')}"
            )
        except ApiError as error:
            if error.status == 404:
                return None
            raise

    def create_release(
        self, tag: str, body: str, *, target_commitish: str, prerelease: bool
    ) -> dict[str, Any]:
        # POST is not retried: if the response is lost, a rerun finds the
        # release by tag instead of creating a duplicate.
        return self.request_json(
            "POST",
            "/releases",
            payload={
                "tag_name": tag,
                "name": tag,
                "body": body,
                "target_commitish": target_commitish,
                "prerelease": prerelease,
            },
            retry=False,
        )

    def attachments(self, release_id: int) -> list[dict[str, Any]]:
        result: list[dict[str, Any]] = []
        page = 1
        while True:
            batch = self.request_json(
                "GET",
                f"/releases/{release_id}/attach_files?per_page=100&page={page}",
            )
            if not batch:
                break
            if not isinstance(batch, list):
                raise PublishError("Gitee attach_files did not return a list")
            result.extend(batch)
            if len(batch) < 100:
                break
            page += 1
        return result

    def delete_attachment(self, release_id: int, attachment_id: int) -> None:
        self.request_json(
            "DELETE",
            f"/releases/{release_id}/attach_files/{attachment_id}",
        )

    def upload_attachment(
        self, release_id: int, asset: Path
    ) -> dict[str, Any]:
        boundary = f"----fadb-release-{secrets.token_hex(16)}"
        prefix = (
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="file"; filename="{asset.name}"\r\n'
            "Content-Type: application/octet-stream\r\n\r\n"
        ).encode("utf-8")
        suffix = f"\r\n--{boundary}--\r\n".encode("ascii")
        # The release assets are small enough for an in-memory multipart body
        # (the executable is currently ~16 MiB). Avoid requests/curl as a
        # dependency; ubuntu-latest already provides Python.
        body = prefix + asset.read_bytes() + suffix
        return self.request_json(
            "POST",
            f"/releases/{release_id}/attach_files",
            data=body,
            content_type=f"multipart/form-data; boundary={boundary}",
            timeout=600,
            retry=False,
        )


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True, help="release tag, for example v0.8.22")
    parser.add_argument("--assets-dir", required=True, type=Path)
    parser.add_argument("--changelog", required=True, type=Path)
    parser.add_argument("--owner", default="yeqing_17")
    parser.add_argument("--github-owner", default="yeqing17")
    parser.add_argument("--repo", default="fadb")
    parser.add_argument(
        "--target-commitish",
        default="master",
        help="Gitee branch or commit the release should target when it is created",
    )
    parser.add_argument("--prerelease", action="store_true")
    parser.add_argument(
        "--api-base", default="https://gitee.com/api/v5", help=argparse.SUPPRESS
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="verify local assets and print the planned changes without mutating Gitee",
    )
    return parser.parse_args()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def expected_asset_names(tag: str) -> tuple[str, str, str]:
    return (
        f"fadb-{tag}-x86_64-pc-windows-msvc.exe",
        f"fadb-{tag}-x86_64-pc-windows-msvc.zip",
        f"fadb-{tag}-SHA256SUMS.txt",
    )


def verify_local_assets(assets_dir: Path, tag: str) -> list[Path]:
    exe_name, zip_name, checksum_name = expected_asset_names(tag)
    assets = [assets_dir / exe_name, assets_dir / zip_name, assets_dir / checksum_name]
    for asset in assets[:2]:
        if not asset.is_file() or asset.stat().st_size == 0:
            raise PublishError(f"release asset is missing or empty: {asset}")

    recorded: dict[str, str] = {}
    for line in assets[2].read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        parts = line.split(maxsplit=1)
        if len(parts) != 2 or not re.fullmatch(r"[0-9a-fA-F]{64}", parts[0]):
            raise PublishError(f"invalid checksum line: {line!r}")
        name = parts[1].lstrip("*").strip()
        recorded[name] = parts[0].lower()
    for asset in assets[:2]:
        actual = sha256_file(asset)
        if recorded.get(asset.name) != actual:
            raise PublishError(
                f"checksum mismatch for {asset.name}: manifest has "
                f"{recorded.get(asset.name)!r}, file has {actual}"
            )
    return assets


def release_notes(
    changelog: Path, tag: str, gitee_owner: str, github_owner: str, repo: str
) -> str:
    version = tag.removeprefix("v")
    text = changelog.read_text(encoding="utf-8")
    match = re.search(
        rf"^## \[{re.escape(version)}\][^\n]*\n(?P<body>.*?)(?=^## \[|\Z)",
        text,
        flags=re.MULTILINE | re.DOTALL,
    )
    if not match or not match.group("body").strip():
        raise PublishError(f"CHANGELOG.md has no entry for {version}")
    body = match.group("body").strip()
    return (
        f"{body}\n\n---\n"
        f"[GitHub Release](https://github.com/{github_owner}/{repo}/releases/tag/{tag}) · "
        f"[Gitee Release](https://gitee.com/{gitee_owner}/{repo}/releases/tag/{tag})"
    )


def main() -> int:
    args = parse_args()
    token = os.environ.get("GITEE_TOKEN", "").strip()
    if not token:
        raise PublishError("GITEE_TOKEN is not configured")

    assets = verify_local_assets(args.assets_dir, args.tag)
    notes = release_notes(
        args.changelog, args.tag, args.owner, args.github_owner, args.repo
    )
    client = GiteeClient(args.api_base, args.owner, args.repo, token)
    release = client.release_for_tag(args.tag)
    if release is None:
        if args.dry_run:
            print(
                f"[dry-run] would create Gitee release {args.tag} and upload: "
                + ", ".join(asset.name for asset in assets)
            )
            return 0
        release = client.create_release(
            args.tag,
            notes,
            target_commitish=args.target_commitish,
            prerelease=args.prerelease,
        )
        if not release or "id" not in release:
            raise PublishError("Gitee did not return the created release id")
        print(f"Created Gitee release {args.tag} (id {release['id']})")
    else:
        print(f"Found Gitee release {args.tag} (id {release['id']})")

    release_id = int(release["id"])
    desired = {asset.name: asset for asset in assets}
    existing = client.attachments(release_id)
    for attachment in existing:
        name = attachment.get("name")
        if name not in desired:
            continue
        if args.dry_run:
            print(f"[dry-run] would replace attachment {name}")
            continue
        attachment_id = attachment.get("id")
        if attachment_id is None:
            raise PublishError(f"Gitee attachment {name} has no id")
        client.delete_attachment(release_id, int(attachment_id))
        print(f"Removed previous attachment {name}")

    if args.dry_run:
        print(
            "[dry-run] would upload: "
            + ", ".join(
                f"{asset.name} ({asset.stat().st_size} bytes)" for asset in assets
            )
        )
        return 0

    # Upload the checksum manifest last so a complete release always has a
    # manifest next to the binaries once all uploads succeed.
    for asset in assets:
        uploaded = client.upload_attachment(release_id, asset)
        if not uploaded:
            raise PublishError(f"Gitee returned an empty upload response for {asset.name}")
        print(f"Uploaded {asset.name} ({asset.stat().st_size} bytes)")

    uploaded_by_name = {
        attachment.get("name"): attachment for attachment in client.attachments(release_id)
    }
    for name, asset in desired.items():
        attachment = uploaded_by_name.get(name)
        if not attachment:
            raise PublishError(f"upload verification failed: {name} is not attached")
        if attachment.get("size") != asset.stat().st_size:
            raise PublishError(
                f"upload verification failed for {name}: Gitee reports "
                f"{attachment.get('size')} bytes, local file has {asset.stat().st_size}"
            )
    print(
        f"Verified Gitee release {args.tag}: "
        f"https://gitee.com/{args.owner}/{args.repo}/releases/tag/{args.tag}"
    )
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except PublishError as error:
        print(f"error: {error}", file=sys.stderr)
        sys.exit(1)
