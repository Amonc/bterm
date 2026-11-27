"""Command line for the font generator.

    bterm-fontgen build   [--source anek|noto|PATH] [--limit N] ...
    bterm-fontgen page    render the before/after test page
"""

from __future__ import annotations

import argparse
import json
import sys
from dataclasses import replace
from pathlib import Path

from .fit import Design

HERE = Path(__file__).resolve().parent.parent
ROOT = HERE.parent
VERSION = "0.1.0"

SOURCES = {
    "anek": {
        "path": HERE / "sources/anek/AnekBangla-VF.ttf",
        "notice": "Anek Bangla, Copyright 2021 The Anek Project Authors (https://github.com/EkType/Anek), SIL OFL 1.1",
        "regular": 430.0,
        "bold": 700.0,
        "design": {},
    },
    "noto": {
        "path": HERE / "sources/noto/NotoSansBengali-VF.ttf",
        "notice": "Noto Sans Bengali, Copyright 2022 The Noto Project Authors (https://github.com/notofonts/bengali), SIL OFL 1.1",
        "regular": 430.0,
        "bold": 700.0,
        "design": {},
    },
}


def _design(args, spec) -> Design:
    d = Design(wght=spec["regular"], **spec["design"])
    over = {}
    for name in ("cell", "scale", "stretch_max", "asc_safe", "desc_safe", "wdth_min", "wdth_max", "baseline_shift"):
        v = getattr(args, name, None)
        if v is not None:
            over[name] = type(getattr(d, name))(v) if getattr(d, name) is not None else float(v)
    if getattr(args, "wght", None) is not None:
        over["wght"] = float(args.wght)
    return replace(d, **over)


def cmd_build(args) -> int:
    from . import build

    spec = SOURCES.get(args.source)
    if spec is None:
        spec = {"path": Path(args.source), "notice": args.notice or Path(args.source).name, "regular": 400.0,
                "bold": 700.0, "design": {}}
    design = _design(args, spec)
    fonts_dir = Path(args.fonts_dir)
    map_dir = Path(args.map_dir)
    report = build.run(
        source_path=spec["path"],
        source_notice=spec["notice"],
        design=design,
        bold_wght=float(args.bold_wght) if args.bold_wght else spec["bold"],
        data_dir=HERE / "data",
        fonts_dir=fonts_dir,
        map_dir=map_dir,
        family=args.family,
        version=VERSION,
        limit=args.limit,
        styles=tuple(args.styles.split(",")),
        file_stem=args.stem,
        use_lock=not args.no_lock,
    )
    (fonts_dir / "build-report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


def cmd_page(args) -> int:
    from . import testpage

    testpage.write(Path(args.out), fonts_dir=Path(args.fonts_dir), map_json=Path(args.map_dir) / "bterm-map.json",
                   family=args.family, stem=args.stem)
    print(f"wrote {args.out}", file=sys.stderr)
    return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="bterm-fontgen", description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    def common(p):
        p.add_argument("--fonts-dir", default=str(ROOT / "fonts"))
        p.add_argument("--map-dir", default=str(ROOT / "crates/bterm-core/data"))
        p.add_argument("--family", default="Bangla Terminal Mono")
        p.add_argument("--stem", default=None, help="output file stem (default: family without spaces)")

    b = sub.add_parser("build", help="generate the fonts and the cluster map")
    common(b)
    b.add_argument("--source", default="anek", help="anek, noto, or a path to any OFL Bangla font")
    b.add_argument("--notice", default=None, help="copyright notice of a custom source font")
    b.add_argument("--styles", default="Regular,Bold")
    b.add_argument("--limit", type=int, default=None, help="only the first N clusters (quick experiments)")
    b.add_argument("--no-lock", action="store_true", help="ignore/skip data/codepoints.tsv (experiments only)")
    b.add_argument("--cell", type=int, default=None, help="cell advance per 1000 em (600 fits most mono fonts)")
    b.add_argument("--scale", type=float, default=None)
    b.add_argument("--wght", type=float, default=None)
    b.add_argument("--bold-wght", type=float, default=None)
    b.add_argument("--stretch-max", dest="stretch_max", type=float, default=None)
    b.add_argument("--asc-safe", dest="asc_safe", type=float, default=None)
    b.add_argument("--desc-safe", dest="desc_safe", type=float, default=None)
    b.add_argument("--wdth-min", dest="wdth_min", type=float, default=None)
    b.add_argument("--wdth-max", dest="wdth_max", type=float, default=None)
    b.add_argument("--baseline-shift", dest="baseline_shift", type=float, default=None)
    b.set_defaults(fn=cmd_build)

    p = sub.add_parser("page", help="write the before/after HTML test page")
    common(p)
    p.add_argument("--out", default=str(ROOT / "docs/test-page/index.html"))
    p.set_defaults(fn=cmd_page)

    args = ap.parse_args(argv)
    return args.fn(args)


if __name__ == "__main__":
    raise SystemExit(main())
