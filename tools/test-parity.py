#!/usr/bin/env python3
"""Lists C# tests that have no Rust test of the same name (plan §6: same names, so parity can be checked).

    tools/test-parity.py <C# test folder> <Rust crate folder> [TestClass …]

With test classes (file stems such as CompositorTests), only those are checked: the ones ported so far.
`--later Class.Method` (repeatable) lists a test whose port waits for a later milestone: reported, not a failure.

C# `Foo_BarBaz` matches a Rust `fn foo_bar_baz` anywhere in the crate, also with a prefix or suffix.
Rust says None and panics where C# says Null and Throws, so those words are treated as equal.
Exit code 1 when any test is missing.
"""
import pathlib
import re
import sys

EQUIVALENT = {"null": "none", "throws": "panics"}


def snake(name: str) -> str:
    name = name.replace("_", " ")
    name = re.sub(r"(?<=[a-z])(?=[A-Z0-9])|(?<=[0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])", " ", name)
    return "_".join(w.lower() for w in name.split())


def variants(name: str) -> set[str]:
    # "Is21" may be is_21 or is21, "Win32" win_32 or win32.
    out = {name, re.sub(r"(?<=[a-z])_(?=[0-9])", "", name)}
    for a, b in EQUIVALENT.items():
        out |= {v.replace(a, b) for v in out} | {v.replace(b, a) for v in out}
    return out


def main() -> int:
    cs, rs = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    args, only, later = sys.argv[3:], set(), set()
    while args:
        a = args.pop(0)
        if a == "--later":
            later.add(args.pop(0))
        else:
            only.add(a)
    rust = set()
    for f in rs.rglob("*.rs"):
        rust |= set(re.findall(r"fn (\w+)\s*\(", f.read_text(encoding="utf-8")))
    pattern = re.compile(r"\[(?:Fact|Theory)\][^\n]*\n(?:\s*\[[^\n]*\n)*\s*public (?:async )?\w+ (\w+)\(")
    missing, deferred, total = [], [], 0
    for f in sorted(cs.rglob("*.cs")):
        if "/obj/" in f.as_posix() or "/bin/" in f.as_posix() or (only and f.stem not in only):
            continue
        for m in pattern.finditer(f.read_text(encoding="utf-8")):
            total += 1
            names = variants(snake(m.group(1)))
            if not any(r == n or n in r for r in rust for n in names):
                if f"{f.stem}.{m.group(1)}" in later:
                    deferred.append(f"  {f.stem}.{m.group(1)}  (later milestone)")
                    continue
                missing.append(f"  {f.stem}.{m.group(1)}  (looked for {snake(m.group(1))})")
    print(f"{total} C# tests, {total - len(missing) - len(deferred)} with a Rust test of the same name, {len(deferred)} deferred")
    for line in deferred + missing:
        print(line)
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
