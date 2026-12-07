#!/usr/bin/env python3
"""Check that the endpoint index in docs/API.md matches the axum router.

The router is built from `.route`, `.nest` and `.merge` calls in
`src/routes/*.rs`. Axum does not expose its route table, so this reads the
source the same way a reviewer would: it follows nests and merges to build the
effective method/path pairs, then compares them with the index table.

Run from anywhere: `python3 tests/api-docs.py`.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ROUTES_DIR = ROOT / "src" / "routes"
DOCS = ROOT / "docs" / "API.md"

METHODS = ("get", "post", "put", "patch", "delete", "head", "options")
ROUTE_CALL = re.compile(r"\.route\s*\(")
NEST_CALL = re.compile(r"\.nest\s*\(")
MERGE_CALL = re.compile(r"\.merge\s*\(")
QUALIFIED_CALL = re.compile(r"(?:\w+::)*(\w+)::(\w+)\(\)")
LOCAL_CALL = re.compile(r"(\w+)\(\)")


def read_sources() -> dict[str, str]:
    return {
        path.stem: path.read_text(encoding="utf-8")
        for path in ROUTES_DIR.glob("*.rs")
    }


def function_body(text: str, name: str) -> str | None:
    """Return the braced body of `fn name(...)`, or None."""
    match = re.search(r"\bfn\s+" + re.escape(name) + r"\s*\(", text)
    if not match:
        return None
    start = text.find("{", match.end())
    if start < 0:
        return None

    depth = 0
    i = start
    while i < len(text):
        char = text[i]
        if char == '"':
            i += 1
            while i < len(text):
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    break
                i += 1
        elif char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return text[start : i + 1]
        i += 1
    return None


def split_args(text: str) -> list[str]:
    """Split a call's argument list at top-level commas."""
    depth = 0
    args: list[str] = []
    current: list[str] = []
    i = 0
    while i < len(text):
        char = text[i]
        if char == '"':
            current.append(char)
            i += 1
            while i < len(text):
                current.append(text[i])
                if text[i] == "\\":
                    if i + 1 < len(text):
                        current.append(text[i + 1])
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if char in "([{":
            depth += 1
        elif char in ")]}":
            if depth == 0:
                args.append("".join(current).strip())
                return args
            depth -= 1
        if char == "," and depth == 0:
            args.append("".join(current).strip())
            current = []
            i += 1
            continue
        current.append(char)
        i += 1
    args.append("".join(current).strip())
    return args


def call_args(body: str, pattern: re.Pattern[str]) -> list[list[str]]:
    return [
        split_args(body[match.end() :])
        for match in pattern.finditer(body)
    ]


def methods_in(expression: str) -> list[str]:
    return sorted(
        {
            method.upper()
            for method in re.findall(
                r"\b(" + "|".join(METHODS) + r")\s*\(", expression
            )
        }
    )


class Router:
    def __init__(self, sources: dict[str, str]) -> None:
        self.sources = sources
        self.cache: dict[tuple[str, str, str], set[tuple[str, str]]] = {}

    def resolve(self, module: str, function: str, prefix: str = "") -> set[tuple[str, str]]:
        key = (module, function, prefix)
        if key in self.cache:
            return self.cache[key]

        body = function_body(self.sources.get(module, ""), function)
        if body is None:
            return set()

        routes: set[tuple[str, str]] = set()
        for args in call_args(body, ROUTE_CALL):
            if len(args) < 2:
                continue
            path = args[0].strip().strip('"')
            for method in methods_in(args[1]):
                routes.add((method, (prefix + path).replace("//", "/")))

        for args in call_args(body, NEST_CALL):
            if len(args) < 2:
                continue
            path, target = args[0].strip().strip('"'), args[1]
            qualified = QUALIFIED_CALL.match(target)
            local = LOCAL_CALL.match(target)
            if qualified:
                routes |= self.resolve(qualified.group(1), qualified.group(2), prefix + path)
            elif local:
                routes |= self.resolve(module, local.group(1), prefix + path)

        for args in call_args(body, MERGE_CALL):
            target = args[0]
            qualified = QUALIFIED_CALL.match(target)
            local = LOCAL_CALL.match(target)
            if qualified:
                routes |= self.resolve(qualified.group(1), qualified.group(2), prefix)
            elif local:
                routes |= self.resolve(module, local.group(1), prefix)

        self.cache[key] = routes
        return routes

    def all(self) -> set[tuple[str, str]]:
        routes: set[tuple[str, str]] = set()

        body = function_body(self.sources["mod"], "router")
        for args in call_args(body or "", ROUTE_CALL):
            if len(args) < 2:
                continue
            for method in methods_in(args[1]):
                routes.add((method, args[0].strip().strip('"')))

        for args in call_args(body or "", NEST_CALL):
            if len(args) < 2:
                continue
            path, target = args[0].strip().strip('"'), args[1]
            qualified = QUALIFIED_CALL.match(target)
            if qualified:
                routes |= self.resolve(qualified.group(1), qualified.group(2), path)

        body = function_body(self.sources["mod"], "protected_routes")
        for args in call_args(body or "", NEST_CALL):
            if len(args) < 2:
                continue
            path, target = args[0].strip().strip('"'), args[1]
            qualified = QUALIFIED_CALL.match(target)
            if qualified:
                routes |= self.resolve(qualified.group(1), qualified.group(2), "/api" + path)

        for args in call_args(body or "", MERGE_CALL):
            target = args[0]
            qualified = QUALIFIED_CALL.match(target)
            if qualified:
                routes |= self.resolve(qualified.group(1), qualified.group(2), "/api")

        return routes


def normalise(path: str) -> str:
    path = re.sub(r"\{[^}]+\}", ":param", path)
    path = re.sub(r":[A-Za-z_]+", ":param", path)
    return path.rstrip("/") or "/"


def documented_routes() -> set[tuple[str, str]]:
    text = DOCS.read_text(encoding="utf-8")
    start = text.find("## Endpoint index")
    end = text.find("Permissions:", start)
    if start < 0 or end < 0:
        raise SystemExit("docs/API.md: cannot find the endpoint index section")

    routes: set[tuple[str, str]] = set()
    for methods, paths, _auth in re.findall(
        r"^\|\s*([A-Z/]+)\s*\|\s*(.+?)\s*\|\s*([^|]+?)\s*\|", text[start:end], re.M
    ):
        if methods == "Method":
            continue
        for path in re.findall(r"`([^`]+)`", paths):
            for method in (part.strip() for part in methods.split("/")):
                if method:
                    routes.add((method, normalise(path)))
    return routes


def main() -> int:
    router = Router(read_sources())
    actual = {(method, normalise(path)) for method, path in router.all()}
    documented = documented_routes()

    if len(actual) < 100:
        print(
            f"error: the route parser found only {len(actual)} routes; "
            "update tests/api-docs.py before trusting this check",
            file=sys.stderr,
        )
        return 1

    missing = sorted(documented - actual)
    extra = sorted(actual - documented)

    if not missing and not extra:
        print(f"docs/API.md endpoint index matches the router ({len(actual)} routes)")
        return 0

    for method, path in missing:
        print(f"documented but not routed: {method} {path}", file=sys.stderr)
    for method, path in extra:
        print(f"routed but not documented: {method} {path}", file=sys.stderr)
    print(
        f"\n{len(actual)} routes in code, {len(documented)} entries in docs/API.md",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
