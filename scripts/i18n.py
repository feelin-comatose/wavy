#!/usr/bin/env python3
"""Interface translations beyond Russian and English.

The code holds Russian and English side by side (`l!("ру", "en")`, `lf!`, `tr()` in Rust,
`L("ру", "en")` in Kotlin); every other language is a catalog `core/assets/i18n/<code>.json`
mapping the English text to its translation. This script lists the English texts and checks
the catalogs:

    python3 scripts/i18n.py keys          # every English text, one JSON string per line
    python3 scripts/i18n.py missing [es]  # texts a catalog lacks (JSON, ready to translate)
    python3 scripts/i18n.py check         # missing and unused entries in every catalog

`core/src/i18n.rs` has a test doing the same check, so CI fails on an untranslated text.
"""
import json, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CAT = os.path.join(ROOT, "core", "assets", "i18n")


def rust_lit(s, i):
    """Parse a Rust string literal starting at s[i] ('"' or 'r#"'); return (text, end)."""
    if s[i] == "r":
        j = i + 1
        while s[j] == "#": j += 1
        hashes = j - i - 1
        end = s.index('"' + "#" * hashes, j + 1)
        return s[j + 1:end], end + 1 + hashes
    assert s[i] == '"'
    out, j = [], i + 1
    while True:
        c = s[j]
        if c == '"': return "".join(out), j + 1
        if c == "\\":
            n = s[j + 1]
            if n == "n": out.append("\n"); j += 2
            elif n == "t": out.append("\t"); j += 2
            elif n == "r": out.append("\r"); j += 2
            elif n == "0": out.append("\0"); j += 2
            elif n in "\\\"'": out.append(n); j += 2
            elif n == "x": out.append(chr(int(s[j + 2:j + 4], 16))); j += 4
            elif n == "u":
                k = s.index("}", j); out.append(chr(int(s[j + 3:k], 16))); j = k + 1
            elif n == "\n":
                j += 2
                while s[j] in " \t\n\r": j += 1
            else: raise ValueError(f"escape \\{n}")
        else:
            out.append(c); j += 1


def kotlin_lit(s, i):
    """Parse a Kotlin "…" literal; templates `$x`/`${expr}` become `{x}`/`{expr}`."""
    assert s[i] == '"'
    out, j = [], i + 1
    while True:
        c = s[j]
        if c == '"': return "".join(out), j + 1
        if c == "\\":
            n = s[j + 1]
            if n == "u": out.append(chr(int(s[j + 2:j + 6], 16))); j += 6; continue
            out.append({"n": "\n", "t": "\t", "r": "\r", "b": "\b"}.get(n, n)); j += 2
        elif c == "$" and s[j + 1] == "{":
            depth, k = 1, j + 2
            while depth:
                if s[k] == "{": depth += 1
                elif s[k] == "}": depth -= 1
                k += 1
            out.append("{" + s[j + 2:k - 1] + "}"); j = k
        elif c == "$" and (s[j + 1].isalpha() or s[j + 1] == "_"):
            m = re.match(r"[A-Za-z_][A-Za-z0-9_]*", s[j + 1:])
            out.append("{" + m.group(0) + "}"); j += 1 + m.end()
        else:
            out.append(c); j += 1


def skip_ws(s, i):
    while s[i] in " \t\r\n": i += 1
    return i


def files(sub, ext):
    for d, _, fs in os.walk(os.path.join(ROOT, sub)):
        for f in sorted(fs):
            if f.endswith(ext): yield os.path.join(d, f)


def keys():
    """English texts with where they come from: 'plain' (exact text) or 'format' (a template)."""
    found = {}
    for sub in ("core/src", "native/src"):
        for path in files(sub, ".rs"):
            if path.endswith("i18n.rs"): continue
            s = open(path, encoding="utf-8").read()
            for m in re.finditer(r"\b(l|lf)!\(", s):
                i = skip_ws(s, m.end())
                if s[i] not in '"r': continue
                _, i = rust_lit(s, i)
                i = skip_ws(s, i); assert s[i] == ",", (path, s[m.start():m.start() + 80]); i = skip_ws(s, i + 1)
                en, _ = rust_lit(s, i)
                found.setdefault(en, "format" if m.group(1) == "lf" else "plain")
    # tr(): the English side of its table
    s = open(os.path.join(ROOT, "core/src/i18n.rs"), encoding="utf-8").read()
    body = s[s.index("fn tr_en("):s.index("#[cfg(test)]")]
    for m in re.finditer(r'"(?:[^"\\]|\\.)*"\s*=>\s*', body):
        en, _ = rust_lit(body, m.end())
        found.setdefault(en, "plain")
    for path in files("android/app/src/main/java", ".kt"):
        s = open(path, encoding="utf-8").read()
        for m in re.finditer(r"\bL\(\s*\"", s):
            _, i = kotlin_lit(s, m.end() - 1)
            i = skip_ws(s, i); assert s[i] == ",", path; i = skip_ws(s, i + 1)
            if s[i] != '"': continue
            en, _ = kotlin_lit(s, i)
            found.setdefault(en, "format" if re.search(r"\{[^}]*\}", en) else "plain")
        # pairs shown through L(a, b) with variables: ("ру" to "en") in lists
        for m in re.finditer(r"\"(?:[^\"\\]|\\.)*\"\s+to\s+\"", s):
            ru, _ = kotlin_lit(s, m.start())
            if not re.search("[а-яё]", ru, re.I): continue
            en, _ = kotlin_lit(s, m.end() - 1)
            found.setdefault(en, "plain")
    return found


def placeholders(t):
    """`{…}` tokens of a template, `{{`/`}}` skipped."""
    out, i = [], 0
    while i < len(t):
        if t.startswith("{{", i) or t.startswith("}}", i): i += 2; continue
        if t[i] == "{":
            k = t.index("}", i); out.append(t[i:k + 1]); i = k + 1
        else: i += 1
    return sorted(out)


def langs():
    return sorted(f[:-5] for f in os.listdir(CAT) if f.endswith(".json"))


def load(code):
    return json.load(open(os.path.join(CAT, code + ".json"), encoding="utf-8"))


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "check"
    k = keys()
    if cmd == "keys":
        for en, kind in sorted(k.items()): print(json.dumps(en, ensure_ascii=False), kind)
    elif cmd == "missing":
        code = sys.argv[2]
        cat = load(code) if os.path.exists(os.path.join(CAT, code + ".json")) else {}
        print(json.dumps([e for e in sorted(k) if e not in cat], ensure_ascii=False, indent=0))
    else:
        bad = False
        for code in langs():
            cat = load(code)
            miss = [e for e in k if e not in cat]
            extra = [e for e in cat if e not in k]
            ph = [e for e in cat if e in k and k[e] == "format" and placeholders(e) != placeholders(cat[e])]
            print(f"{code}: {len(cat)} entries, {len(miss)} missing, {len(extra)} unused, {len(ph)} with wrong placeholders")
            for e in miss[:20]: print("  missing:", json.dumps(e, ensure_ascii=False))
            for e in extra[:20]: print("  unused:", json.dumps(e, ensure_ascii=False))
            for e in ph[:20]: print("  placeholders:", json.dumps(e, ensure_ascii=False))
            bad |= bool(miss or extra or ph)
        sys.exit(1 if bad else 0)
