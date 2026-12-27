#!/usr/bin/env python3
"""Every text of the interface against its Bengali file.

  words.py            the texts that are not translated yet
  words.py --all      every text and where it is
  words.py --unused   translations of texts the program doesn't have (any more)
  words.py --check    fails on missing texts, placeholders that don't match, a broken .po file, and on places that
                      translate something this script can't see

Texts are found in `@tr("…")`, `t!("…")`, `many!(…)`, `tr("…")`, chips, in the lists named in LISTS below, and between a
line `// words` and the next line that is only `];`, `}`, `})` or `// end`. Of a line there, every string counts."""
import pathlib, re, sys

root = pathlib.Path(__file__).resolve().parent.parent
PO = root / "crates/qt-ui/lang/bn/LC_MESSAGES/qt-ui.po"
STR = r'"((?:[^"\\]|\\.)*)"'
FIRST = r"\(\s*" + STR  # the first string of each ("Name", …)

# Lists of names that are translated where they are shown: file, where the list starts, where it ends, what to take.
LISTS = [
    ("qt-app/src/downloads.rs", r"const FILTERS[^=]*=", r"\];", STR),
    ("qt-app/src/lists.rs", r"const FILTERS[^=]*=", r"\];", FIRST),
    ("qt-app/src/lists.rs", r"const MOODS[^=]*=", r"\n\];", FIRST),
    ("qt-app/src/lists.rs", r"n < 7 => tr\(", r"\]", STR),
    ("qt-app/src/lists.rs", r"let mut chips = vec!", r"\]", STR),
    ("qt-app/src/lists.rs", r"chips\.push\(", r"\)", STR),
    ("qt-app/src/plain.rs", r"const HELP[^=]*=", r"\];", STR),
    ("qt-app/src/plain.rs", r"const FILTERS[^=]*=", r"\];", STR),
    ("qt-app/src/playback.rs", r"const PRESETS[^=]*=", r"\];", FIRST),
    ("qt-app/src/settings.rs", r"const SECTIONS[^=]*=", r"\];", STR),
    ("qt-app/src/settings.rs", r"const COLORS[^=]*=", r"\];", FIRST),
    ("qt-app/src/settings.rs", r"const COUNTRIES[^=]*= \"", r"\"", r"\b[A-Z]{2} ([^|\"]+)"),
    ("qt-feed/src/lib.rs", r"const CATEGORIES[^=]*=", r"\];", r"\n\s*\(" + STR),
    ("qt-model/src/settings.rs", r"named_enum!\(ThemeMode", r"\}\);", r'= "[A-Z_]+", ' + STR),
    ("qt-model/src/settings.rs", r"named_enum!\(ThemeAccent", r"\}\);", r'= "[A-Z_]+", ' + STR),
    ("qt-model/src/settings.rs", r"VideoEndMode \{", r"\n    \}", r'= "[A-Z_]+", ' + STR),
    ("qt-model/src/settings.rs", r"named_enum!\(CaptionBackground", r"\}\);", r'= "[A-Z_]+", ' + STR),
    ("qt-model/src/settings.rs", r'(?="BEST" => )', r"_ => height_of", r"=> " + STR),
    ("qt-model/src/media.rs", r"Self::Videos => ", r"\n        \}", STR),
    ("qt-browser/bridge/src/lib.rs", r"pub fn text\(self\)", r"// end", STR),
    ("qt-common/src/errors.rs", r"pub fn friendly", r"msg\.to_string", r'\n        ' + STR + r"\n"),
    ("qt-extract/src/link.rs", r"pub fn photo_options", r"\n\}", r'(?:title|info): ' + STR),
    ("qt-extract/src/resolver.rs", r'(?=title: "M4A)', r"\n", STR),
    ("qt-download/src/choices.rs", r"const MP3: Made", r"\n\];", r'(?:title|info): ' + STR),
    ("qt-download/src/choices.rs", r'\[(?="Music \(M4A\)")', r"\]", STR),
    ("qt-download/src/choices.rs", r'\[(?="Audio only, smallest")', r"\]", STR),
    ("qt-download/src/bulk.rs", r"pub fn problem", r"\(status, message\.into", r'BulkStatus::\w+, ' + STR),
    ("qt-download/src/bulk.rs", r"BulkStatus::Skipped, Some\(", r"\)", STR),
    ("qt-download/src/ffmpeg.rs", r"const MISSING[^=]*=", r";", STR),
    ("qt-youtube/src/lib.rs", r"\nfn reason", r"\n\}", r"\n        " + STR + r"\.into\(\)"),
    ("qt-youtube/src/streams.rs", r"(?=\.\.=240 => )", r"\};", r'=> "(\w+ quality[^"]*)"'),
    ("qt-youtube/src/streams.rs", r"options\.push\(audio_option", r"\n\}", r'\), ' + STR),
]
# Short reasons why something failed. They reach the screen through `errors::friendly` when they are up to 40 letters.
REASONS = r'(?:Error::(?:Bad|Broken|Ffmpeg)\(|\bErr\(|ok_or\(|error: Some\(|unwrap_or\(|unwrap_or_else\(\|\| |#\[error\(|const NOTHING: &str = |stream_error = Some\(if i\.is_live \{ |\} else \{ )' + STR
# What `tr(…)` gets where it isn't a plain text; each of these is covered above.
KNOWN = {
    "s", "o", "x", "h", "f", "c", "n", "name", "x.0", "p.0", "row.0", "&x.title", "&o.title", "&text", "&e",
    "x.label()", "m.label()", "b.label()", "b.hint()", "q.label()", "s.theme_mode.label()", "s.video_end_mode.label()",
    "c.background.label()", "&default_quality::label(q)", "&default_quality::label(&s.default_quality)",
    "BatchQuality::from_name(&j.quality).label()", "&qt_extract::sponsor::label(&found.category)",
    "p.text()",
}


def plain(s):
    s = re.sub(r"\\\n\s*", "", s)
    s = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m[1], 16)), s)
    return s.replace("\\n", "\n").replace('\\"', '"').replace("\\\\", "\\")


def code(f):
    """Without its tests."""
    return re.split(r"#\[cfg\(test\)\]\n(?:mod|pub mod)", f.read_text())[0]


def argument(s, at):
    """What stands between the bracket that opens before `at` and the one that closes it."""
    depth, i = 1, at
    while i < len(s) and depth:
        depth += (s[i] in "([{") - (s[i] in ")]}")
        i += 1
    return s[at : i - 1]


def texts():
    """Text → file, and the places this script doesn't understand."""
    out, odd = {}, []

    def add(t, where):
        if re.search(r"[A-Za-z]", re.sub(r"\{\w*\}", "", t)):
            out.setdefault(t, where)

    for f in sorted(root.glob("crates/qt-ui/ui/*.slint")):
        s = re.sub(r"(?m)^\s*//.*", "", f.read_text())
        for m in re.finditer(r"@tr\(\s*(?:" + STR + r"\s*=>\s*)?" + STR + r"(?:\s*\|\s*" + STR + r")?", s):
            # A plural is found under its general form.
            add(plain(m[3] if m[3] is not None else m[2]), f.name)
    for f in sorted(root.glob("crates/qt-app/src/*.rs")):
        s = code(f)
        if f.name == "text.rs":
            continue
        marked = "// words\n" in s
        for m in re.finditer(r"\b(?:t!|fill|many!)\(", s):
            a = argument(s, m.end())
            for x in re.findall(STR, a)[: 2 if m[0] == "many!(" else 1]:
                add(plain(x), f.name)
        for m in re.finditer(r"(?<![\w.])tr\(", s):
            if s[: m.start()].endswith("fn "):
                continue
            a = argument(s, m.end()).strip()
            if a.startswith('"'):
                add(plain(re.match(STR, a)[1]), f.name)
            elif not (a in KNOWN or marked or "errors::friendly(" in a or a.startswith('["')):
                odd.append(f"{f.name}: tr({a})")
        for m in re.finditer(r"\bchips: vec!\[", s):
            for x in re.findall(STR, argument(s, m.end())):
                add(plain(x), f.name)
    for f in sorted(root.glob("crates/*/src/*.rs")):
        s = code(f)
        # With tests: a list that only a test reads is a list too.
        for m in re.finditer(r"// words\n(.*?)\n\s*(?:\];|\}|\}\)|// end)\n", s, re.S):
            for x in re.findall(STR, m[1]):
                add(plain(x), f.name)
        if f.parent.parent.name in ("qt-cli", "qt-player", "qt-ui", "qt-store"):
            continue
        for x in re.findall(REASONS, s):
            x = plain(x)
            if x[:1].isupper() and " " in x and len(x) <= 40 and not re.search(r"[:/{]", x):
                add(x, f.name)
    for name, start, end, what in LISTS:
        s = code(root / "crates" / name)
        a = re.search(start, s)
        b = a and re.compile(end).search(s, a.end())
        part = s[a.end() : b.start()] if b else ""
        found = re.findall(what, part)
        if not found:
            odd.append(f"{name}: the list /{start}/ isn't there any more")
        for x in found:
            add(plain(x), pathlib.Path(name).name)
    for c in ("sponsor", "self-promotion", "subscribe reminder", "intro", "outro", "non-music part"):
        add(f"Skipped {c}", "sponsor.rs")
    return out, odd


def known():
    """Text → its translations (one, or one for each number form), and what is wrong with the file."""
    out, bad = {}, []
    entry, into = {}, None

    def close():
        nonlocal entry, into
        if entry:
            key = entry.get("msgid_plural") or entry.get("msgid", "")
            values = [v for k, v in entry.items() if k.startswith("msgstr")]
            if "msgid" not in entry or not values:
                bad.append(f"line {entry['line']}: an entry without its text or translation")
            elif key in out:
                bad.append(f"line {entry['line']}: twice: {key!r}")
            elif "msgid_plural" in entry and len(values) != 2:
                bad.append(f"line {entry['line']}: needs both number forms: {key!r}")
            else:
                out[key] = values
        entry, into = {}, None

    for n, l in enumerate(PO.read_text(encoding="utf-8").split("\n"), 1):
        l = l.rstrip()
        m = re.fullmatch(r"(?:(msgctxt|msgid|msgid_plural|msgstr(?:\[\d\])?) )?" + STR, l)
        if not l:
            close()
        elif l.startswith("#"):
            if l.startswith("#,") and "fuzzy" in l:
                bad.append(f"line {n}: marked as a guess (fuzzy)")
        elif not m:
            bad.append(f"line {n}: can't be read: {l[:60]}")
        else:
            if m[1] == "msgid" and "msgid" in entry:
                close()
            entry.setdefault("line", n)
            if m[1]:
                if m[1] in entry:
                    bad.append(f"line {n}: {m[1]} twice in one entry")
                into = m[1]
                entry[into] = ""
            if into is None:
                bad.append(f"line {n}: a text that belongs to nothing")
            else:
                entry[into] += plain(m[2])
    close()
    head = out.pop("", None)
    if not head or "charset=UTF-8" not in head[0] or "Plural-Forms" not in head[0]:
        bad.append("the head of the file is missing or incomplete")
    for key, values in out.items():
        holes = lambda t: re.findall(r"\{\w*\}", t)
        for v in values:
            if v.strip() and holes(v) != holes(key):
                bad.append(f"placeholders differ: {key!r} → {v!r}")
            if v.strip() and v.count("\n") != key.count("\n"):
                bad.append(f"line breaks differ: {key!r}")
    return out, bad


if __name__ == "__main__":
    (all_, odd), (have, bad) = texts(), known()
    if "--all" in sys.argv:
        show = list(all_.items())
    elif "--unused" in sys.argv:
        show = [(k, "") for k in have if k not in all_]
    else:
        show = [(k, w) for k, w in all_.items() if not (have.get(k) and all(v.strip() for v in have[k]))]
    for t, where in show:
        print(where, repr(t), sep="\t")
    if "--check" in sys.argv:
        for x in bad:
            print("qt-ui.po:", x)
        for x in odd:
            print("teach scripts/words.py about", x)
        print(f"{len(all_)} texts, {len(show)} not translated, {len(bad)} mistakes in the file, {len(odd)} unknown places")
        sys.exit(bool(show or bad or odd))
