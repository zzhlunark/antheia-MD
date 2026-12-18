#!/usr/bin/env python3
"""Add the project's NOTICE and shipped asset licenses to cargo-about output."""

import html
import pathlib
import sys


root = pathlib.Path(__file__).resolve().parents[1]
source = pathlib.Path(sys.argv[1])
destination = pathlib.Path(sys.argv[2])
base = source.read_text(encoding="utf-8")
sections = [
    ("Project NOTICE", root / "NOTICE"),
    ("Winc NOTICE", root / "vendor/WINC-NOTICE"),
    ("CPUI NOTICE", root / "vendor/cpui/NOTICE"),
    ("Winc · Apache License 2.0", root / "vendor/WINC-LICENSE"),
    ("CPUI · Apache License 2.0", root / "vendor/cpui/LICENSE"),
    ("Lucide icons · ISC License", root / "crates/antheia-app/assets/icons/LICENSE"),
    (
        "Great Vibes wordmark · SIL Open Font License 1.1",
        root / "crates/antheia-app/assets/wordmark-GreatVibes-OFL.txt",
    ),
    ("gemoji names · MIT License", root / "scripts/about/licenses/GEMOJI-MIT.txt"),
]

extra = ["<h2>Non-crate materials · 项目与资源声明</h2>"]
for title, path in sections:
    text = path.read_text(encoding="utf-8")
    if path.name == "WINC-NOTICE":
        # Antheia ships Winc's rendering crates. Its terminal binaries belong to Winc.
        text = text.split("\nThird-party components\n", 1)[0]
    text = text.rstrip() + "\n"
    extra.append(f"<h3>{html.escape(title)}</h3>")
    extra.append(f"<pre>{html.escape(text)}</pre>")

closing_body = "</body>"
if base.count(closing_body) != 1:
    raise SystemExit("cargo-about template must contain exactly one </body>")
completed = base.replace(closing_body, "\n".join(extra) + "\n" + closing_body)
normalized = "\n".join(line.rstrip(" \t") for line in completed.splitlines()) + "\n"
destination.write_bytes(normalized.encode("utf-8"))
