"""Command-line entry point: `pixelflow convert --width N SRC DST`."""

import argparse

from .pipeline import decode_image, resize_frame


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="pixelflow")
    sub = parser.add_subparsers(dest="command", required=True)
    convert = sub.add_parser("convert", help="process a folder of images")
    convert.add_argument("--width", type=int, default=512)
    convert.add_argument("--method", choices=["bilinear", "lanczos"], default="bilinear")
    convert.add_argument("src")
    convert.add_argument("dst")
    return parser


def main(argv=None) -> int:
    args = build_parser().parse_args(argv)
    if args.command == "convert":
        width, height, frame = decode_image(args.src)
        resize_frame(frame, width, height, args.width, args.method)
    return 0
